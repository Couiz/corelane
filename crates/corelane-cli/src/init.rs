//! The `corelane init` command.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::Path;

/// Why `command` must not write from this process, if it must not.
/// `elevated_from_limited` is whether the process was elevated, or why
/// that could not be told.
///
/// The file goes into a folder of the account's own, which any program of
/// the account can put a link in the way of. A process that was elevated
/// has rights those programs do not have, and would write wherever such a
/// link leads. That is the only case there is to refuse. Where every
/// program of the account has administrator rights, as with User Account
/// Control switched off or under the built-in Administrator account,
/// whatever could put a link there could write to where it leads as well,
/// and there is no ordinary terminal to send anyone to.
pub(crate) fn refusal(command: &str, elevated_from_limited: io::Result<bool>) -> Option<String> {
    match elevated_from_limited {
        Ok(false) => None,
        Ok(true) => Some(format!(
            "{command} writes to your own settings and must not run from a terminal that was \
             elevated; use an ordinary one"
        )),
        // Not known is no leave to write.
        Err(error) => Some(format!(
            "{command} writes to your own settings and must not run from a terminal that was \
             elevated, and whether this one was could not be told: {error}"
        )),
    }
}

/// Creates a file with this text at `path`, and the folders above it if
/// they are missing. A file that is there already is left as it is,
/// and one that cannot be written whole is not left behind.
pub(crate) fn create(path: &Path, text: &str) -> Result<(), String> {
    create_with(path, |file| file.write_all(text.as_bytes()))
}

/// Creates a file at `path` as [`create`] does, with what goes into it
/// left to `write`.
fn create_with(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> Result<(), String> {
    let cannot = |error: io::Error| format!("cannot create {}: {error}", path.display());
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(cannot)?;
    }
    let mut file = match File::create_new(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(format!(
                "{} is there already; edit it, or delete it to start over",
                path.display()
            ));
        }
        Err(error) => return Err(cannot(error)),
    };
    let Err(error) = write(&mut file) else {
        return Ok(());
    };
    // The file is this call's own: it was not there before. Empty or cut
    // short, it would be a configuration or a skin to everything that looks
    // for one, and "there already" to the next attempt. It is the
    // account's own file in the account's own folder, so going by its path
    // once more takes nothing from anyone. A folder that was made for it
    // stays: it is where the file goes next time.
    drop(file);
    let mut message = cannot(error);
    if let Err(left) = fs::remove_file(path) {
        let _ = write!(
            message,
            "; what was written of it could not be removed either ({left}): delete it before \
             trying again"
        );
    }
    Err(message)
}

/// What is said once the file is there.
pub(crate) fn created(path: &Path) -> String {
    format!(
        "Created {}\n\
         Nothing in it is active yet. Edit it, then check it with: corelane validate\n",
        path.display()
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;

    use corelane_core::config::{Config, STARTER};

    use super::*;

    /// A folder of its own for one test, removed when the test ends.
    pub(crate) struct Folder(pub(crate) PathBuf);

    impl Folder {
        pub(crate) fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "corelane-cli-test-{}-init-{name}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_configuration_to_start_from_is_valid_and_does_nothing() {
        let folder = Folder::new("starter");
        // In a folder that is not there yet either.
        let path = folder.0.join("corelane").join("config.toml");

        create(&path, STARTER).unwrap();

        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text, STARTER);
        let config = Config::parse(&text).unwrap();
        assert_eq!(config.rules(), []);
        assert!(config.background().is_none());
    }

    #[test]
    fn every_rule_in_it_is_valid_once_switched_on() {
        // What a person gets who removes the "# " in front of every line
        // that belongs to a rule.
        let mut switched_on = String::new();
        for line in STARTER.lines() {
            let rule = line
                .strip_prefix("# ")
                .filter(|rest| rest.starts_with('[') || rest.contains(" = "));
            switched_on.push_str(rule.unwrap_or(line));
            switched_on.push('\n');
        }

        let config = Config::parse(&switched_on).unwrap();
        assert_eq!(config.rules().len(), 4);
        assert!(config.background().is_some());
    }

    #[test]
    fn a_configuration_that_is_there_is_not_touched() {
        let folder = Folder::new("existing");
        let path = folder.0.join("config.toml");
        fs::write(&path, "schema = 1\n").unwrap();

        let error = create(&path, STARTER).unwrap_err();

        assert!(error.contains("is there already"), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "schema = 1\n");
    }

    #[test]
    fn a_file_that_could_not_be_written_whole_is_not_left_behind() {
        let folder = Folder::new("cut-short");
        let path = folder.0.join("corelane").join("config.toml");

        // The disk fills up with a part of the file written.
        let error = create_with(&path, |file| {
            file.write_all(b"schema = ")?;
            Err(io::Error::from(io::ErrorKind::StorageFull))
        })
        .unwrap_err();

        assert!(
            error.starts_with(&format!("cannot create {}: ", path.display())),
            "{error}"
        );
        assert!(!error.contains("could not be removed"), "{error}");
        assert!(!path.exists());
        // So the next attempt is not told that a configuration is there
        // already, and creates it whole.
        create(&path, STARTER).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), STARTER);
    }

    #[cfg(windows)]
    #[test]
    fn a_part_of_a_file_that_cannot_be_removed_is_said_to_be_there() {
        use std::os::windows::fs::OpenOptionsExt as _;

        /// Others may read and write the file while it is held, and not
        /// delete it.
        const SHARE_READ_AND_WRITE: u32 = 0x1 | 0x2;

        let folder = Folder::new("held");
        let path = folder.0.join("config.toml");
        let mut holder = None;

        let error = create_with(&path, |_| {
            holder = Some(
                File::options()
                    .read(true)
                    .share_mode(SHARE_READ_AND_WRITE)
                    .open(&path)?,
            );
            Err(io::Error::from(io::ErrorKind::StorageFull))
        })
        .unwrap_err();

        assert!(
            error.contains("; what was written of it could not be removed either ("),
            "{error}"
        );
        assert!(error.ends_with("delete it before trying again"), "{error}");
        assert!(path.exists());
        drop(holder);
    }

    #[test]
    fn only_a_terminal_that_was_elevated_is_refused() {
        // A process with no more rights than the rest of its account:
        // without administrator rights, or with them where every program
        // of the account has them.
        assert_eq!(refusal("init", Ok(false)), None);
        assert_eq!(
            refusal("init", Ok(true)).unwrap(),
            "init writes to your own settings and must not run from a terminal that was \
             elevated; use an ordinary one"
        );
        // Not known is not taken for a "no".
        let untold = refusal(
            "init",
            Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        )
        .unwrap();
        assert!(
            untold.contains("whether this one was could not be told: "),
            "{untold}"
        );
    }

    #[test]
    fn what_is_said_names_the_file_and_the_next_step() {
        let said = created(Path::new(
            r"C:\Users\me\AppData\Roaming\corelane\config.toml",
        ));
        assert!(
            said.starts_with("Created C:\\Users\\me\\AppData\\Roaming\\corelane\\config.toml\n")
        );
        assert!(said.ends_with("corelane validate\n"));
    }
}
