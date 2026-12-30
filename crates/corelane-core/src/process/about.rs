//! What a program calls itself: the description in its file, which Task
//! Manager shows as its name.
//!
//! Only the file is read, not a process that runs it. The text is whatever
//! its maker wrote there, so it is cleaned before it is shown.

use std::ptr::null_mut;

use windows_sys::Win32::Storage::FileSystem::{
    FILE_VER_GET_LOCALISED, GetDriveTypeW, GetFileVersionInfoExW, GetFileVersionInfoSizeExW,
    VerQueryValueW,
};
use windows_sys::Win32::System::WindowsProgramming::DRIVE_FIXED;

use crate::text;

/// More than any program has to say about itself, in bytes.
const MOST: u32 = 1 << 20;
/// The longest description that is kept whole, in characters.
const LONGEST: usize = 60;
/// Where to look in a file that does not say which languages it has: English
/// in Unicode and in the code page of western Windows.
const USUAL: [[u16; 2]; 2] = [[0x0409, 0x04b0], [0x0409, 0x04e4]];

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Whether a path is on a drive of this computer. Anything else may keep
/// whoever reads it waiting.
fn is_near(path: &str) -> bool {
    let Some(root) = path.get(..3).filter(|root| root.ends_with(":\\")) else {
        return false;
    };
    let root = wide(root);
    // SAFETY: the text ends with a zero and outlives the call.
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED }
}

/// The version information of a file, as Windows hands it out.
struct Block(Vec<u32>);

impl Block {
    fn read(path: &str) -> Option<Self> {
        let path = wide(path);
        let mut unused = 0;
        // SAFETY: the path ends with a zero, and the number is writable.
        let size = unsafe {
            GetFileVersionInfoSizeExW(FILE_VER_GET_LOCALISED, path.as_ptr(), &raw mut unused)
        };
        if size == 0 || size > MOST {
            return None;
        }
        let mut block = vec![0_u32; usize::try_from(size).ok()?.div_ceil(4)];
        // SAFETY: the path ends with a zero, and the block has room for at
        // least as many bytes as are said to be there.
        let read = unsafe {
            GetFileVersionInfoExW(
                FILE_VER_GET_LOCALISED,
                path.as_ptr(),
                0,
                size,
                block.as_mut_ptr().cast(),
            )
        };
        (read != 0).then_some(Self(block))
    }

    /// The value of this name, of which Windows says that it has so many
    /// units: bytes, or characters if it is a text. They are read as far as
    /// they are in the block, `width` bytes to a unit.
    fn value(&self, name: &str, width: usize) -> Option<Vec<u16>> {
        let name = wide(name);
        let (mut at, mut units) = (null_mut(), 0);
        // SAFETY: the block was filled by Windows, the name ends with a zero,
        // and both results are writable.
        let found = unsafe {
            VerQueryValueW(
                self.0.as_ptr().cast(),
                name.as_ptr(),
                &raw mut at,
                &raw mut units,
            )
        };
        if found == 0 {
            return None;
        }
        let from = at.addr().checked_sub(self.0.as_ptr().addr())?;
        let halves = usize::try_from(units).ok()?.checked_mul(width)? / 2;
        let half = |at: usize| {
            let word = self.0.get(at / 4)?.to_ne_bytes();
            let (halves, _) = word.as_chunks::<2>();
            halves.get(at % 4 / 2).map(|half| u16::from_ne_bytes(*half))
        };
        (0..halves)
            .map(|i| half(from.checked_add(2 * i)?))
            .collect()
    }

    fn description(&self) -> Option<String> {
        let said = self.value(r"\VarFileInfo\Translation", 1);
        let said = said.unwrap_or_default();
        let (said, _) = said.as_chunks::<2>();
        said.iter().chain(&USUAL).find_map(|[language, page]| {
            let name = format!(r"\StringFileInfo\{language:04x}{page:04x}\FileDescription");
            let value = self.value(&name, 2)?;
            let end = value.iter().position(|unit| *unit == 0);
            tidy(&String::from_utf16_lossy(
                value.get(..end.unwrap_or(value.len()))?,
            ))
        })
    }
}

/// A description as one line that is not too long, unless there is none.
fn tidy(raw: &str) -> Option<String> {
    let words: Vec<_> = raw.split_whitespace().collect();
    let plain = text::plain(&words.join(" "));
    if plain.chars().count() > LONGEST {
        return Some(plain.chars().take(LONGEST - 1).chain(['…']).collect());
    }
    (!plain.is_empty()).then_some(plain)
}

/// What the program in this file calls itself, in the language of Windows if
/// it knows that one. Nothing if it does not say, or if the file is not on a
/// drive of this computer.
#[must_use]
pub fn description(path: &str) -> Option<String> {
    if !is_near(path) {
        return None;
    }
    Block::read(path)?.description()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_of_windows_says_what_it_is() {
        let folder = std::env::var("SystemRoot").unwrap();
        let said = description(&format!(r"{folder}\System32\cmd.exe")).unwrap();
        // In whatever language this Windows has.
        assert!(said.chars().count() > 3, "{said}");
    }

    #[test]
    fn a_file_without_a_description_has_none() {
        // The programs the tests are in do not describe themselves.
        let own = std::env::current_exe().unwrap();
        assert_eq!(description(own.to_str().unwrap()), None);
        assert_eq!(description(r"C:\there is no such file.exe"), None);
        for elsewhere in [
            r"\\server\share\a.exe",
            r"\\?\C:\a.exe",
            "a.exe",
            "",
            "é:\\a",
        ] {
            assert_eq!(description(elsewhere), None);
        }
    }

    #[test]
    fn a_description_becomes_one_short_line() {
        assert_eq!(tidy("  Some\r\n\tprogram "), Some("Some program".into()));
        assert_eq!(tidy(" \n"), None);
        assert_eq!(tidy("a\u{202e}b"), Some("a\u{fffd}b".into()));
        let long = tidy(&"é".repeat(61)).unwrap();
        assert_eq!((long.chars().count(), long.ends_with('…')), (60, true));
    }
}
