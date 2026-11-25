//! The log: what corelane did, kept for someone to read afterwards.
//!
//! One file, written line after line. When a line would take it past the
//! size it may have, the file is set aside as the previous log, in place of
//! the one that was there, and a new one is begun. A file is therefore at
//! most a line larger than the limit, the two together hold at most twice
//! that, and the most recent of what happened is always there.
//!
//! The log belongs in the data directory, like everything corelane writes
//! with administrator rights, and whoever opens it must keep that
//! directory in hand for as long as the log is written. It names the
//! programs a person runs, so it is nobody else's to read; and a file that
//! an elevated process writes to must not be in a place where others can
//! put a link in its way.
//!
//! Losing a line of the log is no reason to stop what the log is about. A
//! log that cannot be set aside is written to all the same, past its
//! limit, and setting it aside is tried again with every line.
//!
//! The file can be deleted or given another name while it is written to:
//! it is opened so that an administrator can clear it away. What is
//! written then goes to a file that is no longer the log of the
//! directory, and nobody finds it there. So when the log is full and is
//! not where it was, it counts as set aside already and a new one is
//! begun: the bounds hold for a log that was taken away too.

use std::fs::{self, File, TryLockError};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Name of the log inside its directory.
const CURRENT: &str = "log.txt";
/// Name the log gets when a new one is begun.
const PREVIOUS: &str = "log.old.txt";
/// Held open and locked for as long as a [`LogFile`] lives.
const LOCK: &str = "log.lock";

/// Largest size of a log file in bytes, give or take a line.
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// How much of the end of a log file [`tail`] looks at.
const TAIL_BYTES: u64 = MAX_LOG_BYTES;

/// Where the log kept in `dir` is, for telling someone who wants to read
/// all of it.
#[must_use]
pub fn path_in(dir: &Path) -> PathBuf {
    dir.join(CURRENT)
}

/// The log of one directory, open for writing at its end. There is one
/// writer to a directory at a time.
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
    /// Whether the log was set aside and no new one could be begun yet.
    /// `file` is then the one that was set aside.
    set_aside: bool,
    /// Keeps other writers out. Released when this is dropped.
    _lock: File,
}

impl LogFile {
    /// Opens the log kept in `dir`, which must exist, to add to it.
    ///
    /// # Errors
    ///
    /// Returns an error of the kind [`io::ErrorKind::ResourceBusy`] when
    /// the log of that directory is being written by someone else, and
    /// another error when the file cannot be opened.
    pub fn open(dir: &Path) -> io::Result<Self> {
        Self::with_limit(dir, MAX_LOG_BYTES)
    }

    fn with_limit(dir: &Path, limit: u64) -> io::Result<Self> {
        // Two writers would each count for themselves, and set aside under
        // the other what the other is still writing to.
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(LOCK))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "the log is being written by another corelane",
                ));
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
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
            set_aside: false,
            _lock: lock,
        })
    }

    fn current(dir: &Path) -> io::Result<File> {
        File::options()
            .create(true)
            .append(true)
            .open(dir.join(CURRENT))
    }

    /// Sets the log aside as the previous one and begins a new one, as far
    /// as that goes. Whatever comes of it, there is a file to write to.
    fn begin_anew(&mut self) {
        if !self.set_aside {
            let _ = self.file.flush();
            match fs::rename(self.dir.join(CURRENT), self.dir.join(PREVIOUS)) {
                Ok(()) => {}
                // Someone took the log away while it was written to. It
                // is out of the way, which is all that setting it aside
                // is for, and trying again would never find it.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                // Still the current log; written to past its limit.
                Err(_) => return,
            }
            self.set_aside = true;
        }
        // If no new file can be had, the one that was set aside is written
        // to in the meantime, so that nothing is lost.
        if let Ok(file) = Self::current(&self.dir) {
            self.size = file.metadata().map_or(0, |metadata| metadata.len());
            self.file = file;
            self.set_aside = false;
        }
    }
}

impl Write for LogFile {
    /// Writes as far as the end of the first line in `bytes`, so that a
    /// new file can be begun before the next. Callers that have more go
    /// on, as `write_all` does.
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let line = bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(bytes, |end| &bytes[..=end]);
        if self.between_lines {
            let more = u64::try_from(line.len()).unwrap_or(u64::MAX);
            let full = self.size > 0 && self.size.saturating_add(more) > self.limit;
            if full || self.set_aside {
                self.begin_anew();
            }
        }
        let written = self.file.write(line)?;
        self.size = self
            .size
            .saturating_add(u64::try_from(written).unwrap_or(u64::MAX));
        if let Some(last) = line.get(..written).and_then(<[u8]>::last) {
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
/// Only the end of each file is looked at, so a log that has grown past
/// all bounds costs no more to read than one that has not.
///
/// # Errors
///
/// Returns an error when a log file is there and cannot be read.
pub fn tail(dir: &Path, count: usize) -> io::Result<Vec<String>> {
    tail_with(
        |name| match File::open(dir.join(name)) {
            Ok(file) => Ok(Some(file)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        },
        count,
    )
}

/// As [`tail`], for someone who has their own way of opening the files of
/// the directory the log is kept in: `open` is given the name of a file
/// there and opens it for reading, or says that there is no such file.
///
/// # Errors
///
/// Returns an error when a log file is there and cannot be read.
pub fn tail_with(
    mut open: impl FnMut(&str) -> io::Result<Option<File>>,
    count: usize,
) -> io::Result<Vec<String>> {
    let mut lines = Vec::new();
    // The current log first; the one before it only if that is not enough.
    for name in [CURRENT, PREVIOUS] {
        if lines.len() >= count {
            break;
        }
        let Some(file) = open(name)? else {
            continue;
        };
        let text = end_of(file)?;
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

/// The whole lines among the last [`TAIL_BYTES`] of a file.
fn end_of(mut file: File) -> io::Result<String> {
    let length = file.metadata()?.len();
    let from = length.saturating_sub(TAIL_BYTES);
    // One byte more than is looked at, the one in front of it: if that
    // ends a line, what follows starts with a whole one.
    file.seek(SeekFrom::Start(from.saturating_sub(1)))?;
    let mut bytes = Vec::new();
    file.take(TAIL_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    // Unless it starts where the file does, what was read begins with the
    // end of a line, be it only the byte that ends it, which is left out.
    let whole = if from == 0 {
        &*text
    } else {
        text.split_once('\n').map_or("", |(_, rest)| rest)
    };
    Ok(whole.to_owned())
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
        // It is where it is said to be.
        assert_eq!(fs::read_to_string(path_in(dir.path())).unwrap(), "one\n");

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
    fn lines_that_arrive_together_are_still_told_apart() {
        let dir = TempDir::new("log-many-lines");
        let mut log = LogFile::with_limit(dir.path(), 12).unwrap();
        // Several lines in one go, the last one unfinished: a new file is
        // begun where a line ends, not only where a write does.
        log.write_all(b"one\ntwo\nthree\nfour\nfi").unwrap();
        log.write_all(b"ve\nsix\n").unwrap();

        assert_eq!(read(dir.path(), PREVIOUS), "three\nfour\n");
        assert_eq!(read(dir.path(), CURRENT), "five\nsix\n");
        // No file is more than a line larger than it may be.
        for name in [CURRENT, PREVIOUS] {
            assert!(read(dir.path(), name).len() <= 12);
        }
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
    fn there_is_one_writer_to_a_directory() {
        let dir = TempDir::new("log-one-writer");
        let first = LogFile::open(dir.path()).unwrap();

        let second = LogFile::open(dir.path()).unwrap_err();
        assert_eq!(second.kind(), io::ErrorKind::ResourceBusy);

        // Once the first is gone, the next may write.
        drop(first);
        let mut next = LogFile::open(dir.path()).unwrap();
        writeln!(next, "mine").unwrap();
    }

    #[test]
    fn a_log_that_cannot_be_set_aside_is_written_to_all_the_same() {
        let dir = TempDir::new("log-no-rename");
        let mut log = LogFile::with_limit(dir.path(), 10).unwrap();
        writeln!(log, "first line").unwrap();
        // A folder where the previous log belongs: nothing can be renamed
        // onto it.
        fs::create_dir(dir.path().join(PREVIOUS)).unwrap();
        fs::write(dir.path().join(PREVIOUS).join("in the way"), "").unwrap();

        writeln!(log, "second line").unwrap();
        writeln!(log, "third line").unwrap();
        assert_eq!(
            read(dir.path(), CURRENT),
            "first line\nsecond line\nthird line\n"
        );

        // Once it can be, it is.
        fs::remove_dir_all(dir.path().join(PREVIOUS)).unwrap();
        writeln!(log, "fourth line").unwrap();
        assert_eq!(
            read(dir.path(), PREVIOUS),
            "first line\nsecond line\nthird line\n"
        );
        assert_eq!(read(dir.path(), CURRENT), "fourth line\n");
    }

    #[test]
    fn a_log_that_was_set_aside_gets_its_successor_when_one_can_be_had() {
        let dir = TempDir::new("log-no-successor");
        let mut log = LogFile::with_limit(dir.path(), 10).unwrap();
        writeln!(log, "first line").unwrap();
        // What a failure between the two steps leaves: the log set aside,
        // and something where the new one belongs.
        fs::rename(dir.path().join(CURRENT), dir.path().join(PREVIOUS)).unwrap();
        fs::create_dir(dir.path().join(CURRENT)).unwrap();
        log.set_aside = true;

        // Nothing is lost meanwhile: it goes to the log that was set aside.
        writeln!(log, "second line").unwrap();
        assert_eq!(read(dir.path(), PREVIOUS), "first line\nsecond line\n");

        // And the new log is begun as soon as it can be, without setting
        // anything aside a second time.
        fs::remove_dir(dir.path().join(CURRENT)).unwrap();
        writeln!(log, "third line").unwrap();
        assert_eq!(read(dir.path(), PREVIOUS), "first line\nsecond line\n");
        assert_eq!(read(dir.path(), CURRENT), "third line\n");
    }

    #[test]
    fn a_log_that_was_deleted_while_open_gets_a_successor() {
        let dir = TempDir::new("log-deleted");
        let mut log = LogFile::with_limit(dir.path(), 20).unwrap();
        writeln!(log, "first line").unwrap();
        // Someone clears the log away while it is written to.
        fs::remove_file(dir.path().join(CURRENT)).unwrap();

        // Until it is full, lines go where the log was.
        writeln!(log, "second").unwrap();
        assert!(!dir.path().join(CURRENT).exists());

        // Then a new log is begun, though there was none to set aside,
        // and it is kept to its size from then on like any other.
        writeln!(log, "third line").unwrap();
        assert_eq!(read(dir.path(), CURRENT), "third line\n");
        assert!(!dir.path().join(PREVIOUS).exists());
        writeln!(log, "fourth line").unwrap();
        assert_eq!(read(dir.path(), PREVIOUS), "third line\n");
        assert_eq!(read(dir.path(), CURRENT), "fourth line\n");
    }

    #[test]
    fn a_log_that_was_given_another_name_while_open_gets_a_successor() {
        let dir = TempDir::new("log-renamed");
        let mut log = LogFile::with_limit(dir.path(), 20).unwrap();
        writeln!(log, "first line").unwrap();
        let elsewhere = dir.path().join("kept by someone.txt");
        fs::rename(dir.path().join(CURRENT), &elsewhere).unwrap();

        writeln!(log, "second").unwrap();
        writeln!(log, "third line").unwrap();
        writeln!(log, "fourth line").unwrap();

        // What was written before the log was full went with the file;
        // nothing goes there after that.
        assert_eq!(
            fs::read_to_string(&elsewhere).unwrap(),
            "first line\nsecond\n"
        );
        assert_eq!(read(dir.path(), PREVIOUS), "third line\n");
        assert_eq!(read(dir.path(), CURRENT), "fourth line\n");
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

        // With another way of opening the files: one that finds only the
        // current log, and one that cannot open what is there.
        let current = |name: &str| match name {
            CURRENT => File::open(dir.path().join(name)).map(Some),
            _ => Ok(None),
        };
        assert_eq!(tail_with(current, 9).unwrap(), ["d", "e"]);
        let denied = |_: &str| Err(io::Error::from(io::ErrorKind::PermissionDenied));
        assert!(tail_with(denied, 9).is_err());
        assert_eq!(tail_with(denied, 0).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn the_end_of_a_log_that_grew_past_all_bounds_is_still_its_end() {
        let dir = TempDir::new("log-tail-large");
        // Far more than is looked at, in lines that do not divide it
        // evenly, and then the line that matters.
        let filler = "0123456789abcdef\n";
        let many = usize::try_from(TAIL_BYTES).unwrap() * 3 / filler.len();
        let mut text = filler.repeat(many);
        text.push_str("LATEST\n");
        fs::write(dir.path().join(CURRENT), text).unwrap();

        assert_eq!(tail(dir.path(), 1).unwrap(), ["LATEST"]);
        // Every line that is given is a whole one.
        let lines = tail(dir.path(), usize::MAX).unwrap();
        assert!(lines.len() > 1000);
        assert_eq!(lines.last().map(String::as_str), Some("LATEST"));
        assert!(
            lines[..lines.len() - 1]
                .iter()
                .all(|line| line == "0123456789abcdef")
        );
    }

    #[test]
    fn a_line_that_starts_exactly_where_the_look_does_is_a_whole_line() {
        let dir = TempDir::new("log-tail-boundary");
        let bound = usize::try_from(TAIL_BYTES).unwrap();
        // The last line and the byte that ends it are exactly as much as
        // is looked at, and the byte in front of them ends a line.
        let last = "x".repeat(bound - 1);
        fs::write(dir.path().join(CURRENT), format!("old\n{last}\n")).unwrap();
        assert_eq!(tail(dir.path(), 1).unwrap(), std::slice::from_ref(&last));
        assert_eq!(tail(dir.path(), 2).unwrap(), [last]);

        // One byte longer, it starts before the look does and is left out.
        let longer = "x".repeat(bound);
        fs::write(dir.path().join(CURRENT), format!("old\n{longer}\n")).unwrap();
        assert_eq!(tail(dir.path(), 1).unwrap(), Vec::<String>::new());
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
