//! The `corelane init` command.

use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::Path;

use corelane_core::config::STARTER;

/// Creates a configuration to start from at `path`, and the folders above
/// it if they are missing. A file that is there already is left as it is.
pub(crate) fn create(path: &Path) -> Result<(), String> {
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
    file.write_all(STARTER.as_bytes()).map_err(cannot)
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
mod tests {
    use std::path::PathBuf;

    use corelane_core::config::Config;

    use super::*;

    /// A folder of its own for one test, removed when the test ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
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

        create(&path).unwrap();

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

        let error = create(&path).unwrap_err();

        assert!(error.contains("is there already"), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "schema = 1\n");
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
