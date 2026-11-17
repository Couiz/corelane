//! Reading a configuration from a file.
//!
//! The file may be anybody's. corelane reads it with administrator rights,
//! from a place its owner controls, and what is at that place when it is
//! opened need not be what was there a moment ago, nor a file at all. So
//! nothing is concluded from looking at the path beforehand: the file is
//! opened in a way that gives nothing away, and what was opened is looked
//! at before a byte is read.

use std::fmt;
use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;

use super::MAX_CONFIG_BYTES;

/// Why a configuration could not be read from a file.
#[derive(Debug)]
pub enum ReadError {
    /// There is no such file.
    NotFound,
    /// What is there is not an ordinary file: a pipe or a device, which
    /// could keep a reader waiting for ever or feed it without end.
    NotAFile,
    /// It is larger than a configuration may be.
    TooLarge,
    /// It is not UTF-8 text.
    NotText,
    /// It could not be opened or read.
    Io(io::Error),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("there is no such file"),
            Self::NotAFile => f.write_str("it is not an ordinary file"),
            Self::TooLarge => write!(f, "it is larger than {} KiB", MAX_CONFIG_BYTES / 1024),
            Self::NotText => f.write_str("it is not UTF-8 text; save it as UTF-8"),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ReadError {}

/// Reads the text of a configuration file, giving up once it is larger
/// than any configuration may be.
///
/// # Errors
///
/// Returns a [`ReadError`] when there is no such file, when what is there
/// is not an ordinary file, when it is too large or not text, or when it
/// cannot be read.
pub fn read(path: &Path) -> Result<String, ReadError> {
    let file = open(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => ReadError::NotFound,
        _ => ReadError::Io(error),
    })?;
    if !is_ordinary(&file) {
        return Err(ReadError::NotAFile);
    }
    let limit = u64::try_from(MAX_CONFIG_BYTES).unwrap_or(u64::MAX);
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(ReadError::Io)?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(ReadError::TooLarge);
    }
    String::from_utf8(bytes).map_err(|_| ReadError::NotText)
}

/// Opens a file that may turn out to be something else.
///
/// If the path leads to a named pipe, whoever serves the pipe learns who
/// opened it and nothing more. Without that limit Windows would let them
/// act in the name of this process, administrator rights and all.
#[cfg(windows)]
fn open(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt as _;

    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;

    File::options()
        .read(true)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(path)
}

#[cfg(not(windows))]
fn open(path: &Path) -> io::Result<File> {
    File::open(path)
}

/// Whether what was opened is a file on a disk, going by the handle and
/// not by the path, which may lead somewhere else by now.
#[cfg(windows)]
fn is_ordinary(file: &File) -> bool {
    use std::os::windows::io::AsRawHandle as _;

    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_DISK, GetFileType};

    // SAFETY: the handle is open for as long as `file` is borrowed.
    unsafe { GetFileType(file.as_raw_handle()) == FILE_TYPE_DISK }
}

#[cfg(not(windows))]
fn is_ordinary(file: &File) -> bool {
    file.metadata().is_ok_and(|metadata| metadata.is_file())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn the_text_of_a_file_is_read() {
        let dir = TempDir::new("config-read");
        let file = dir.path().join("config.toml");
        fs::write(&file, "schema = 1\n").unwrap();
        assert_eq!(read(&file).unwrap(), "schema = 1\n");
    }

    #[test]
    fn what_cannot_be_a_configuration_is_refused() {
        let dir = TempDir::new("config-refused");
        assert!(matches!(
            read(&dir.path().join("missing.toml")),
            Err(ReadError::NotFound)
        ));

        let binary = dir.path().join("binary.toml");
        fs::write(&binary, [0xFF, 0xFE, 0x00]).unwrap();
        assert!(matches!(read(&binary), Err(ReadError::NotText)));

        // One byte more than a configuration may have, and exactly as many.
        let large = dir.path().join("large.toml");
        fs::write(&large, "#".repeat(MAX_CONFIG_BYTES + 1)).unwrap();
        assert!(matches!(read(&large), Err(ReadError::TooLarge)));
        fs::write(&large, "#".repeat(MAX_CONFIG_BYTES)).unwrap();
        assert_eq!(read(&large).unwrap().len(), MAX_CONFIG_BYTES);

        // A folder is no file either.
        assert!(read(dir.path()).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn a_device_is_not_read() {
        // It would read as an empty file, which is a valid configuration.
        assert!(matches!(read(Path::new("NUL")), Err(ReadError::NotAFile)));
    }

    #[cfg(windows)]
    #[test]
    fn a_pipe_is_refused_without_being_read() {
        use std::os::windows::ffi::OsStrExt as _;
        use std::os::windows::io::{FromRawHandle as _, OwnedHandle};
        use std::ptr::null;

        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows_sys::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE};

        let name = format!(r"\\.\pipe\corelane-test-{}-config", std::process::id());
        let wide: Vec<u16> = std::ffi::OsStr::new(&name)
            .encode_wide()
            .chain([0])
            .collect();
        // SAFETY: the name is terminated, and no security attributes are
        // given.
        let pipe = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE,
                1,
                0,
                0,
                0,
                null(),
            )
        };
        assert_ne!(pipe, INVALID_HANDLE_VALUE);
        // SAFETY: the handle was just created and is owned by nothing else.
        let _pipe = unsafe { OwnedHandle::from_raw_handle(pipe) };

        // Nothing is ever written to the pipe: reading from it would wait
        // for ever.
        assert!(matches!(read(Path::new(&name)), Err(ReadError::NotAFile)));
    }

    #[test]
    fn errors_say_what_is_wrong() {
        assert_eq!(ReadError::NotFound.to_string(), "there is no such file");
        assert_eq!(
            ReadError::TooLarge.to_string(),
            "it is larger than 1024 KiB"
        );
        assert_eq!(
            ReadError::NotText.to_string(),
            "it is not UTF-8 text; save it as UTF-8"
        );
    }
}
