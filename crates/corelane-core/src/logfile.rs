//! The log: what corelane did, kept for someone to read afterwards.
//!
//! One file, written line after line. When it has grown as large as it may
//! get, it is set aside as the previous log, in place of the one that was
//! there, and a new one is begun: the two together never hold more than
//! twice the limit, and never less than the most recent of what happened.
//!
//! The log belongs in the data directory, like everything corelane writes
//! with administrator rights. It names the programs a person runs, so it
//! is nobody else's to read; and a file that an elevated process writes to
//! must not be in a place where others can put a link in its way.

use std::fs::{self, File};
use std::io::{self, Read as _, Write};
use std::path::{Path, PathBuf};

/// Name of the log inside its directory.
const CURRENT: &str = "log.txt";
/// Name the log gets when a new one is begun.
const PREVIOUS: &str = "log.old.txt";

/// Largest size of a log file in bytes, give or take a line.
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// The log of one directory, open for writing at its end.
#[derive(Debug)]
pub struct LogFile {
    dir: PathBuf,
    file: File,
    /// How large the file is.
    size: u64,
    limit: u64,
    /// Whether the last thing written ended a line. A new file is only
    /// begun between lines.
    between_lines: bool,
}

impl LogFile {
    /// Opens the log kept in `dir`, which must exist, to add to it.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be opened.
    pub fn open(dir: &Path) -> io::Result<Self> {
        Self::with_limit(dir, MAX_LOG_BYTES)
    }

    fn with_limit(dir: &Path, limit: u64) -> io::Result<Self> {
        let file = Self::current(dir)?;
        let size = file.metadata()?.len();
        Ok(Self {
            dir: dir.to_owned(),
            file,
            size,
            limit,
            // A file that was cut off in the middle of a line is rare, and
            // then a line that is split over two files is the lesser evil.
            between_lines: true,
        })
    }

    fn current(dir: &Path) -> io::Result<File> {
        File::options()
            .create(true)
            .append(true)
            .open(dir.join(CURRENT))
    }

    /// Sets the log aside as the previous one and begins a new one.
    fn begin_anew(&mut self) -> io::Result<()> {
        self.file.flush()?;
        fs::rename(self.dir.join(CURRENT), self.dir.join(PREVIOUS))?;
        self.file = Self::current(&self.dir)?;
        self.size = 0;
        Ok(())
    }
}

impl Write for LogFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let more = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if self.between_lines && self.size > 0 && self.size.saturating_add(more) > self.limit {
            self.begin_anew()?;
        }
        let written = self.file.write(bytes)?;
        self.size = self
            .size
            .saturating_add(u64::try_from(written).unwrap_or(u64::MAX));
        if let Some(last) = bytes.get(..written).and_then(<[u8]>::last) {
            self.between_lines = *last == b'\n';
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// The last `count` lines of the log kept in `dir`, oldest first. Fewer if
/// the log does not hold as many, none if there is no log.
///
/// # Errors
///
/// Returns an error when a log file is there and cannot be read.
pub fn tail(dir: &Path, count: usize) -> io::Result<Vec<String>> {
    let mut lines = Vec::new();
    // The current log first; the one before it only if that is not enough.
    for name in [CURRENT, PREVIOUS] {
        if lines.len() >= count {
            break;
        }
        let text = match File::open(dir.join(name)) {
            Ok(file) => {
                let mut bytes = Vec::new();
                // No log is much larger than the limit; one that is has
                // been tampered with, and is not read in full.
                file.take(MAX_LOG_BYTES.saturating_mul(4))
                    .read_to_end(&mut bytes)?;
                String::from_utf8_lossy(&bytes).into_owned()
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let missing = count - lines.len();
        let mut older: Vec<String> = text
            .lines()
            .rev()
            .take(missing)
            .map(str::to_owned)
            .collect();
        older.reverse();
        older.append(&mut lines);
        lines = older;
    }
    Ok(lines)
}

/// The date and time of day on this machine's clock, as a log line begins
/// with it: `2026-11-17 14:03:22`.
#[cfg(windows)]
#[must_use]
pub fn stamp() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;

    let mut now = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    // SAFETY: `now` is valid for a write.
    unsafe { GetLocalTime(&raw mut now) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn read(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(name)).unwrap()
    }

    #[test]
    fn lines_are_added_to_what_is_there() {
        let dir = TempDir::new("log-append");
        let mut log = LogFile::open(dir.path()).unwrap();
        writeln!(log, "one").unwrap();
        drop(log);

        let mut log = LogFile::open(dir.path()).unwrap();
        writeln!(log, "two").unwrap();
        log.flush().unwrap();

        assert_eq!(read(dir.path(), CURRENT), "one\ntwo\n");
        assert!(!dir.path().join(PREVIOUS).exists());
    }

    #[test]
    fn a_full_log_is_set_aside_and_a_new_one_begun() {
        let dir = TempDir::new("log-rotate");
        let mut log = LogFile::with_limit(dir.path(), 20).unwrap();
        writeln!(log, "first line").unwrap();
        writeln!(log, "second").unwrap();
        // Would take it past the limit.
        writeln!(log, "third line").unwrap();

        assert_eq!(read(dir.path(), PREVIOUS), "first line\nsecond\n");
        assert_eq!(read(dir.path(), CURRENT), "third line\n");

        // The next full log takes the place of the one set aside before.
        writeln!(log, "fourth line").unwrap();
        assert_eq!(read(dir.path(), PREVIOUS), "third line\n");
        assert_eq!(read(dir.path(), CURRENT), "fourth line\n");
    }

    #[test]
    fn a_new_log_is_begun_between_lines_only() {
        let dir = TempDir::new("log-whole-lines");
        let mut log = LogFile::with_limit(dir.path(), 10).unwrap();
        // One line that arrives in pieces, as formatted output does, and
        // is longer than a log may be.
        log.write_all(b"a line ").unwrap();
        log.write_all(b"in three ").unwrap();
        log.write_all(b"pieces\n").unwrap();
        assert_eq!(read(dir.path(), CURRENT), "a line in three pieces\n");

        log.write_all(b"next\n").unwrap();
        assert_eq!(read(dir.path(), PREVIOUS), "a line in three pieces\n");
        assert_eq!(read(dir.path(), CURRENT), "next\n");
    }

    #[test]
    fn a_log_that_is_reopened_knows_how_large_it_is() {
        let dir = TempDir::new("log-reopen");
        let mut log = LogFile::with_limit(dir.path(), 12).unwrap();
        writeln!(log, "12345678").unwrap();
        drop(log);

        let mut log = LogFile::with_limit(dir.path(), 12).unwrap();
        writeln!(log, "abcdefgh").unwrap();

        assert_eq!(read(dir.path(), PREVIOUS), "12345678\n");
        assert_eq!(read(dir.path(), CURRENT), "abcdefgh\n");
    }

    #[test]
    fn the_end_of_the_log_spans_both_files() {
        let dir = TempDir::new("log-tail");
        assert_eq!(tail(dir.path(), 5).unwrap(), Vec::<String>::new());

        fs::write(dir.path().join(PREVIOUS), "a\nb\nc\n").unwrap();
        fs::write(dir.path().join(CURRENT), "d\ne\n").unwrap();

        assert_eq!(tail(dir.path(), 1).unwrap(), ["e"]);
        assert_eq!(tail(dir.path(), 2).unwrap(), ["d", "e"]);
        assert_eq!(tail(dir.path(), 4).unwrap(), ["b", "c", "d", "e"]);
        assert_eq!(tail(dir.path(), 9).unwrap(), ["a", "b", "c", "d", "e"]);
        assert_eq!(tail(dir.path(), 0).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_directory_that_is_not_there_is_an_error_for_writing_only() {
        let dir = TempDir::new("log-missing");
        let missing = dir.path().join("none");
        assert!(LogFile::open(&missing).is_err());
        assert_eq!(tail(&missing, 3).unwrap(), Vec::<String>::new());
    }

    #[cfg(windows)]
    #[test]
    fn a_stamp_is_a_date_and_a_time_of_day() {
        let stamp = stamp();
        let shape: String = stamp
            .chars()
            .map(|c| if c.is_ascii_digit() { '0' } else { c })
            .collect();
        assert_eq!(shape, "0000-00-00 00:00:00", "{stamp}");
        assert!(stamp.starts_with("20"), "{stamp}");
    }
}
