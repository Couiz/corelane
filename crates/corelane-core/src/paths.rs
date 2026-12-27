//! Where things are on this machine.
//!
//! Folders are asked of Windows rather than read from the environment,
//! which is handed down by whoever started the process and says what they
//! like. That does not keep the environment out of every answer. Windows
//! has some folders on record with a variable in the path, and fills the
//! variable in from the environment of whoever asks:
//!
//! - The folder for a person's settings, where the configuration is looked
//!   for, follows `USERPROFILE`. The configuration is not trusted wherever
//!   it is found: see [`crate::config`].
//! - The folder for program data follows `SystemDrive`. corelane's data
//!   directory, which what it does with administrator rights rests on, is
//!   therefore not found here: see [`crate::datadir`].
//! - The folder for programs, which corelane is installed in, followed
//!   none of `SystemDrive`, `ProgramFiles` and `ProgramW6432` when that
//!   was tried on Windows 11.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt as _;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::slice;

use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{FOLDERID_RoamingAppData, SHGetKnownFolderPath};
use windows_sys::core::GUID;

/// Folder and file name of a person's configuration, under the folder
/// Windows keeps for the settings of their programs.
const CONFIG: [&str; 2] = ["corelane", "config.toml"];

/// The folder of a person's skins, beside their configuration.
const SKINS: &str = "skins";

/// The folder Windows keeps for a purpose, for the account this process
/// runs as. The error is the code Windows gave.
///
/// Whether the environment has a say in the answer depends on the folder:
/// see the top of this file before going by one for anything that is
/// trusted.
pub(crate) fn known_folder(id: &GUID) -> Result<PathBuf, u32> {
    /// Memory that `CoTaskMemFree` gives back.
    struct Returned(*mut u16);

    impl Drop for Returned {
        fn drop(&mut self) {
            // SAFETY: the pointer is the one `SHGetKnownFolderPath` set,
            // which is to be released this way whether or not it succeeded;
            // releasing a null pointer does nothing.
            unsafe { CoTaskMemFree(self.0.cast()) };
        }
    }

    let mut folder = Returned(null_mut());
    // SAFETY: the identifier outlives the call, and the last argument is
    // where the function leaves a pointer to text it allocated.
    let result = unsafe { SHGetKnownFolderPath(id, 0, null_mut(), &raw mut folder.0) };
    if result < 0 || folder.0.is_null() {
        return Err(result.cast_unsigned());
    }
    let mut length = 0;
    // SAFETY: on success the pointer is to UTF-16 text that ends with a
    // terminator, and nothing past the terminator is read.
    while unsafe { folder.0.wrapping_add(length).read() } != 0 {
        length += 1;
    }
    // SAFETY: the text is `length` units long, as counted above, and stays
    // allocated until `folder` is dropped.
    let text = unsafe { slice::from_raw_parts(folder.0, length) };
    Ok(PathBuf::from(OsString::from_wide(text)))
}

/// Where the configuration of the account this process runs as is kept
/// when no file is named: `corelane\config.toml` among the settings that
/// follow the account from machine to machine.
///
/// A person edits this file without administrator rights, which is the
/// point of keeping it here, and why what it says is never trusted: see
/// [`crate::config`]. corelane itself does not write to it from a process
/// that was elevated, see [`crate::config::elevated_from_limited`],
/// because the folder is one its owner can put a link in the way of.
///
/// # Errors
///
/// Returns the code Windows gave when it will not say where those settings
/// are.
pub fn config_file() -> Result<PathBuf, u32> {
    let folder = known_folder(&FOLDERID_RoamingAppData)?;
    Ok(CONFIG.iter().fold(folder, |path, part| path.join(part)))
}

/// Where the skins of the account this process runs as are kept: the folder
/// `skins` beside the configuration. What [`config_file`] says about writing
/// there goes for it as well.
///
/// # Errors
///
/// Returns the code Windows gave when it will not say where those settings
/// are.
pub fn skins_folder() -> Result<PathBuf, u32> {
    Ok(config_file()?.with_file_name(SKINS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_configuration_is_kept_with_the_settings_of_the_account() {
        let file = config_file().unwrap();
        assert!(file.is_absolute(), "{}", file.display());
        assert!(
            file.ends_with(r"corelane\config.toml"),
            "{}",
            file.display()
        );
        // The folder above corelane's own is there on every account.
        let settings = file.parent().and_then(|folder| folder.parent()).unwrap();
        assert!(settings.is_dir(), "{}", settings.display());
        let skins = skins_folder().unwrap();
        assert!(skins.ends_with(r"corelane\skins"), "{}", skins.display());
    }

    #[test]
    fn a_folder_windows_does_not_know_is_an_error() {
        let unknown = GUID::from_u128(0x1234_5678_9abc_def0_1234_5678_9abc_def0);
        assert!(known_folder(&unknown).is_err());
    }
}
