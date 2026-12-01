//! Which files make up a release of corelane, and who says so.
//!
//! A release is a few files and a manifest: a short text that names the
//! version and, for every file, its size and its SHA-256.
//!
//! ```text
//! corelane-release 1
//! version 0.1.0
//! file corelane.exe 783872 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08
//! file corelane-tray.exe 633856 60303ae22b998861bce3b28f33eec1be758a213c86c93c076dbe9f558c11c752
//! ```
//!
//! The manifest is signed where the release is built, with a key that is
//! kept there and nowhere else. The other half of the key is [`KEYS`],
//! built into every corelane. The signatures are in a file of their own,
//! one to a line: an ECDSA signature on the curve P-256 over the SHA-256 of
//! the manifest, as 128 hexadecimal digits. More than one line lets a
//! release be signed with a new key as well as the old one when the key is
//! changed.
//!
//! Nothing of a manifest is looked at before a signature on it holds, and
//! the form is strict so that there is one way to read each: a line that
//! is not known is an error, not something to skip. A corelane that meets
//! a manifest it cannot read takes nothing from it.

use std::fmt;
#[cfg(windows)]
use std::io::{self, Read};

#[cfg(windows)]
mod folder;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use folder::{LookError, Looked, MAX_OTHERS_COUNTED, MAX_OTHERS_NAMED, Others, Standing, look};

/// The name of the manifest among the files of a release.
pub const MANIFEST_NAME: &str = "corelane.manifest";

/// The name of the file with the signatures on the manifest.
pub const SIGNATURES_NAME: &str = "corelane.manifest.sig";

/// The largest manifest that is read, in bytes.
pub const MAX_MANIFEST_BYTES: usize = 16 * 1024;

/// The largest file of signatures that is read, in bytes.
pub const MAX_SIGNATURES_BYTES: usize = MAX_SIGNATURES * (2 * SIGNATURE_BYTES + 1);

/// The most signatures a manifest may come with.
pub const MAX_SIGNATURES: usize = 4;

/// The most files a manifest may name.
pub const MAX_FILES: usize = 16;

/// The largest file a manifest may name, in bytes.
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// The longest name a file of a release may have, in characters.
pub const MAX_NAME_CHARS: usize = 64;

/// The first line of a manifest in the form this corelane reads.
const HEADER: &str = "corelane-release 1";

/// The start of the first line of a manifest in any form.
const HEADER_OF_ANY: &str = "corelane-release ";

/// How many bytes a signature is: two numbers of 32 bytes.
const SIGNATURE_BYTES: usize = 64;

/// The keys this corelane takes a release from.
pub const KEYS: &[PublicKey] = &[PublicKey::from_hex(
    "a8e9ecdd3e3c78769abd1ce0370128f5f1a86a2c27d30475981b92a6356b12dd\
     319f9c28aaf17d64189a6c3efcedb04e786bc6a5db7513dec47e5686b6d1df59",
)];

/// The public half of a key that releases are signed with: a point on the
/// curve P-256, as its two coordinates of 32 bytes each, most significant
/// byte first.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PublicKey([u8; 64]);

impl PublicKey {
    /// The key that is written as 128 lowercase hexadecimal digits.
    ///
    /// # Panics
    ///
    /// Panics if `hex` is anything else. For a key that is a constant,
    /// that stops the build.
    #[must_use]
    pub const fn from_hex(hex: &str) -> Self {
        match unhex(hex.as_bytes()) {
            Some(bytes) => Self(bytes),
            None => panic!("a key is 128 lowercase hexadecimal digits"),
        }
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({})", hex(&self.0))
    }
}

/// The bytes that `digits` spell, two lowercase hexadecimal digits to a
/// byte, if that is what they are.
const fn unhex<const N: usize>(digits: &[u8]) -> Option<[u8; N]> {
    const fn value(digit: u8) -> Option<u8> {
        match digit {
            b'0'..=b'9' => Some(digit - b'0'),
            b'a'..=b'f' => Some(digit - b'a' + 10),
            _ => None,
        }
    }

    if digits.len() != 2 * N {
        return None;
    }
    let mut bytes = [0; N];
    let mut at = 0;
    while at < N {
        let (Some(high), Some(low)) = (value(digits[2 * at]), value(digits[2 * at + 1])) else {
            return None;
        };
        bytes[at] = high << 4 | low;
        at += 1;
    }
    Some(bytes)
}

/// `bytes` as lowercase hexadecimal digits.
fn hex(bytes: &[u8]) -> String {
    use fmt::Write as _;

    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// A number written the one way a manifest writes it: digits, and no zero
/// in front of others.
const fn number(digits: &[u8]) -> Option<u64> {
    // Short enough that the number cannot overflow.
    if digits.is_empty() || digits.len() > 18 || (digits[0] == b'0' && digits.len() > 1) {
        return None;
    }
    let mut value: u64 = 0;
    let mut at = 0;
    while at < digits.len() {
        if !digits[at].is_ascii_digit() {
            return None;
        }
        value = value * 10 + (digits[at] - b'0') as u64;
        at += 1;
    }
    Some(value)
}

/// The version of a release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    /// The first number.
    pub major: u32,
    /// The second number.
    pub minor: u32,
    /// The third number.
    pub patch: u32,
}

impl Version {
    /// The version of this corelane.
    pub const THIS: Self = Self {
        major: Self::part(env!("CARGO_PKG_VERSION_MAJOR")),
        minor: Self::part(env!("CARGO_PKG_VERSION_MINOR")),
        patch: Self::part(env!("CARGO_PKG_VERSION_PATCH")),
    };

    /// One of the three numbers of this corelane's version.
    const fn part(digits: &str) -> u32 {
        match number(digits.as_bytes()) {
            #[expect(clippy::cast_possible_truncation, reason = "checked on this line")]
            Some(value) if value <= u32::MAX as u64 => value as u32,
            _ => panic!("the version of this package is not three numbers"),
        }
    }

    /// The version that is written as three numbers with dots between
    /// them, such as `1.4.0`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let mut next = || {
            let value = number(parts.next()?.as_bytes())?;
            u32::try_from(value).ok()
        };
        let version = Self {
            major: next()?,
            minor: next()?,
            patch: next()?,
        };
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// One file of a release, as its manifest has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The name of the file: letters, digits, `.`, `_` and `-`, beginning
    /// with a letter or a digit. Never a path, and never a name Windows
    /// keeps for a device.
    pub name: String,
    /// How many bytes the file has.
    pub size: u64,
    /// The SHA-256 of the file.
    pub sha256: [u8; 32],
}

/// How a file is not the one a manifest names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Differs {
    /// It has more or fewer bytes.
    Size,
    /// It has as many bytes, and they are others.
    Contents,
}

impl fmt::Display for Differs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Size => "it is not the size the release names",
            Self::Contents => "its contents are not what the release names",
        })
    }
}

impl Entry {
    /// Compares what `file` gives with what the manifest says of this
    /// file. No more is read than one byte past the size the manifest
    /// names.
    ///
    /// # Errors
    ///
    /// Returns the error of a read that failed, or of Windows when it
    /// could not work out the SHA-256.
    #[cfg(windows)]
    pub fn compare(&self, file: &mut impl Read) -> io::Result<Result<(), Differs>> {
        let failed = |status: i32| {
            io::Error::other(format!(
                "Windows could not work out a SHA-256 (status {status:#010x})"
            ))
        };

        let mut hasher = windows::Hasher::new().map_err(failed)?;
        let mut left = self.size;
        let mut buffer = vec![0; 64 * 1024];
        loop {
            // One byte more than is left tells a file that is longer.
            let most = usize::try_from(left.saturating_add(1)).unwrap_or(usize::MAX);
            let room = buffer.len().min(most);
            let read = match file.read(&mut buffer[..room]) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            let Some(rest) = left.checked_sub(read as u64) else {
                return Ok(Err(Differs::Size));
            };
            left = rest;
            hasher.update(&buffer[..read]).map_err(failed)?;
        }
        if left != 0 {
            return Ok(Err(Differs::Size));
        }
        Ok(if hasher.finish().map_err(failed)? == self.sha256 {
            Ok(())
        } else {
            Err(Differs::Contents)
        })
    }
}

/// What a release consists of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// The version of the release.
    pub version: Version,
    /// Its files, in the order the manifest names them. At least one, and
    /// no two with names that differ only in letter case.
    pub files: Vec<Entry>,
}

/// Why a text is not a manifest this corelane reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatError {
    /// It does not begin the way a manifest does.
    NotAManifest,
    /// It is a manifest in a form that this corelane does not know, which
    /// a later corelane may.
    OtherForm,
    /// The line with this number, counted from 1, is not what belongs
    /// there, or the text ends where a line should follow.
    Line(usize),
    /// The line with this number names a file that an earlier line named.
    Repeated(usize),
    /// It names more than [`MAX_FILES`] files.
    TooManyFiles,
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAManifest => f.write_str("it is not the manifest of a corelane release"),
            Self::OtherForm => f.write_str(
                "it is written in a form this corelane does not know; a later corelane may read it",
            ),
            Self::Line(line) => write!(f, "line {line} is not what belongs there"),
            Self::Repeated(line) => write!(f, "line {line} names a file a second time"),
            Self::TooManyFiles => write!(f, "it names more than {MAX_FILES} files"),
        }
    }
}

impl std::error::Error for FormatError {}

impl Manifest {
    /// Reads a manifest.
    ///
    /// This says nothing about where the text comes from: [`verified`]
    /// is what tells a release from something that looks like one.
    ///
    /// # Errors
    ///
    /// Returns a [`FormatError`] for a text that is not exactly a
    /// manifest.
    pub fn parse(text: &str) -> Result<Self, FormatError> {
        // Every line ends with a line feed, so the last piece is empty.
        let mut lines = text.split('\n');
        if lines.next_back() != Some("") {
            let unfinished = text.split('\n').count();
            return Err(if text.starts_with(HEADER_OF_ANY) {
                FormatError::Line(unfinished)
            } else {
                FormatError::NotAManifest
            });
        }
        match lines.next() {
            Some(HEADER) => {}
            Some(other) if other.starts_with(HEADER_OF_ANY) => return Err(FormatError::OtherForm),
            _ => return Err(FormatError::NotAManifest),
        }
        let version = lines
            .next()
            .and_then(|line| line.strip_prefix("version "))
            .and_then(Version::parse)
            .ok_or(FormatError::Line(2))?;

        let mut files: Vec<Entry> = Vec::new();
        for (line, number) in lines.zip(3..) {
            let entry = entry(line).ok_or(FormatError::Line(number))?;
            if files
                .iter()
                .any(|earlier| earlier.name.eq_ignore_ascii_case(&entry.name))
            {
                return Err(FormatError::Repeated(number));
            }
            if files.len() == MAX_FILES {
                return Err(FormatError::TooManyFiles);
            }
            files.push(entry);
        }
        if files.is_empty() {
            // The line after the version is where the first file belongs.
            return Err(FormatError::Line(3));
        }
        Ok(Self { version, files })
    }

    /// The file called `name`, if the release has one. Letter case is not
    /// told apart, as Windows does not tell it apart in the names of
    /// files.
    #[must_use]
    pub fn file(&self, name: &str) -> Option<&Entry> {
        self.files
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
    }
}

/// The file a line of a manifest names: `file`, its name, its size and
/// its SHA-256, with one space between them.
fn entry(line: &str) -> Option<Entry> {
    let mut parts = line.strip_prefix("file ")?.split(' ');
    let name = parts.next()?;
    let size = number(parts.next()?.as_bytes())?;
    let sha256 = unhex(parts.next()?.as_bytes())?;
    let complete = parts.next().is_none() && is_name(name) && size <= MAX_FILE_BYTES;
    complete.then(|| Entry {
        name: name.to_owned(),
        size,
        sha256,
    })
}

/// Whether `name` can be the name of a file of a release. What it may
/// consist of leaves no way to name a folder, a drive or a stream, and it
/// is not one of the names Windows keeps for devices, with or without
/// something after a dot: a file cannot be relied on to have one.
fn is_name(name: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-');
    let bytes = name.as_bytes();
    // Taken apart as bytes: the name need not be the letters it must be.
    let stem = bytes.split(|byte| *byte == b'.').next().unwrap_or(bytes);
    let device = [&b"con"[..], b"prn", b"aux", b"nul"]
        .iter()
        .any(|device| stem.eq_ignore_ascii_case(device))
        || matches!(stem, [port @ .., digit]
            if digit.is_ascii_digit()
                && (port.eq_ignore_ascii_case(b"com") || port.eq_ignore_ascii_case(b"lpt")));
    bytes.len() <= MAX_NAME_CHARS
        && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes.last().is_some_and(|last| *last != b'.')
        && bytes.iter().copied().all(plain)
        && !device
}

/// The signatures a file of signatures holds: one to a line, at least one
/// and at most [`MAX_SIGNATURES`].
fn signatures(text: &[u8]) -> Option<Vec<[u8; SIGNATURE_BYTES]>> {
    // Before any of it is read: more than this is more than there may be.
    if text.len() > MAX_SIGNATURES_BYTES {
        return None;
    }
    let mut lines = text.split(|byte| *byte == b'\n');
    if lines.next_back() != Some(&[][..]) {
        return None;
    }
    let found: Vec<_> = lines.map(unhex).collect::<Option<_>>()?;
    (1..=MAX_SIGNATURES).contains(&found.len()).then_some(found)
}

/// Why something is not taken for a release of corelane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The manifest has more than [`MAX_MANIFEST_BYTES`] bytes.
    TooLarge,
    /// What should be the signatures on the manifest is not that.
    NoSignatures,
    /// None of the signatures is one that a key of this corelane made on
    /// this manifest.
    NotSigned,
    /// The manifest is signed, and this corelane cannot read it.
    Unreadable(FormatError),
    /// Windows could not check a signature; this is the status it gave.
    Windows(i32),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(
                f,
                "the manifest is larger than {} KiB",
                MAX_MANIFEST_BYTES / 1024
            ),
            Self::NoSignatures => {
                f.write_str("what came with the manifest is not signatures on it")
            }
            Self::NotSigned => f.write_str(
                "the manifest is not signed with a key this corelane takes a release from",
            ),
            Self::Unreadable(error) => write!(f, "the manifest is signed, but {error}"),
            Self::Windows(status) => {
                write!(
                    f,
                    "Windows could not check the signature (status {status:#010x})"
                )
            }
        }
    }
}

impl std::error::Error for Refused {}

/// Reads the manifest of a release, if one of `keys` signed it.
///
/// `manifest` and `signatures` are the two files as they are, byte for
/// byte. Give [`KEYS`] for `keys` to take what the makers of corelane
/// signed and nothing else.
///
/// # Errors
///
/// Returns why the manifest is not taken. Nothing of it is looked at
/// unless a signature on it holds.
#[cfg(windows)]
pub fn verified(
    manifest: &[u8],
    signatures: &[u8],
    keys: &[PublicKey],
) -> Result<Manifest, Refused> {
    if manifest.len() > MAX_MANIFEST_BYTES {
        return Err(Refused::TooLarge);
    }
    let signatures = self::signatures(signatures).ok_or(Refused::NoSignatures)?;
    let digest = windows::sha256(manifest).map_err(Refused::Windows)?;
    let mut signed = false;
    'keys: for key in keys {
        for signature in &signatures {
            if windows::holds(key, &digest, signature).map_err(Refused::Windows)? {
                signed = true;
                break 'keys;
            }
        }
    }
    if !signed {
        return Err(Refused::NotSigned);
    }
    let text =
        str::from_utf8(manifest).map_err(|_| Refused::Unreadable(FormatError::NotAManifest))?;
    Manifest::parse(text).map_err(Refused::Unreadable)
}

#[cfg(test)]
mod tests;
