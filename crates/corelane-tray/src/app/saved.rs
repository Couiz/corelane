//! Notices that the configuration was saved, so that nobody has to say so.
//!
//! The file may be on another machine, so a thread looks at it. It asks
//! when the file was written and how large it is, and reads nothing. That is
//! compared with the version that was read last, whoever asked for that. The
//! window's thread then has it read as if somebody had asked.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use corelane_core::config::{self, ReadError, Stamp};

use super::{App, By, Errand, Shared, config_file};
use crate::model::Status;

/// How often the file is looked at.
const EVERY: Duration = Duration::from_secs(2);
/// How long a file that changed has to stay as it is, for the editor to
/// finish.
pub(super) const SETTLE: Duration = Duration::from_millis(200);
/// After how many looks without an answer that is told. One or two may fall
/// into a moment in which a server or the computer wakes up.
const SILENT: u32 = 3;

/// Which version of the configuration was read last, or was told of and is
/// about to be read.
#[derive(Default)]
pub(super) struct Version(Mutex<Last>);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Last {
    /// Nobody has read it yet. Whoever does reads what is there by then.
    #[default]
    Unread,
    /// This one, or nothing if there was no file.
    Read(Option<Stamp>),
}

impl Version {
    fn last(&self) -> std::sync::MutexGuard<'_, Last> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes that this version is about to be read.
    pub(super) fn is(&self, version: Option<Stamp>) {
        *self.last() = Last::Read(version);
    }

    /// The version read last, if there was one.
    pub(super) fn stamp(&self) -> Option<Stamp> {
        match *self.last() {
            Last::Unread => None,
            Last::Read(last) => last,
        }
    }

    /// Whether this is another version than that. A file that is gone is no
    /// news: some editors put a new file in the place of the old one.
    fn is_old_to(&self, now: Stamp) -> bool {
        match *self.last() {
            Last::Unread => false,
            Last::Read(last) => last != Some(now),
        }
    }
}

/// Which version there is, nothing if there is no file, or why nobody knows.
type Look = Result<Option<Stamp>, String>;

fn look() -> Look {
    at(&config_file()?)
}

fn at(path: &Path) -> Look {
    match config::stamp(path) {
        Ok(stamp) => Ok(Some(stamp)),
        Err(ReadError::NotFound) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

/// What the thread that follows the file tells.
#[derive(Debug, PartialEq, Eq)]
enum News {
    /// There is a version to read.
    Saved,
    /// The file could not be looked at for a while.
    Trouble(String),
}

/// Tells each time the file was saved, or when somebody asked to be told
/// `again`, until whoever wants to know is gone.
fn run(
    look: impl Fn() -> Look,
    version: &Version,
    [every, settle]: [Duration; 2],
    gone: &Receiver<()>,
    again: impl Fn() -> bool,
    tell: impl Fn(News),
) {
    let mut silent = 0;
    while gone.recv_timeout(every) == Err(RecvTimeoutError::Timeout) {
        let asked = again();
        let saved = look().and_then(|now| {
            if !now.is_some_and(|stamp| version.is_old_to(stamp)) {
                return Ok(false);
            }
            // Not one that is still being written.
            thread::sleep(settle);
            let same = look()? == now;
            if same {
                version.is(now);
            }
            Ok(same)
        });
        match &saved {
            Ok(_) => silent = 0,
            Err(why) => {
                silent += 1;
                if silent == SILENT {
                    tell(News::Trouble(why.clone()));
                }
            }
        }
        if asked || saved == Ok(true) {
            tell(News::Saved);
        }
    }
}

/// Follows the configuration until what this returns is let go of.
pub(super) fn follow(shared: &Arc<Shared>) -> Option<Sender<()>> {
    let (stay, gone) = channel();
    let owner = Arc::clone(shared);
    let thread = thread::Builder::new().name("corelane-saved".to_owned());
    let started = thread.spawn(move || {
        let again = || owner.again.swap(false, Ordering::AcqRel);
        let times = [EVERY, SETTLE];
        run(
            look,
            &owner.version,
            times,
            &gone,
            again,
            |news| match news {
                News::Saved => {
                    owner.saved.store(true, Ordering::Release);
                    owner.wake();
                }
                News::Trouble(why) => owner.trouble(&format!(
                    "whether the configuration was saved cannot be told: {why}"
                )),
            },
        );
    });
    if let Err(error) = started {
        shared.trouble(&format!(
            "a saved configuration will not be noticed: {error}"
        ));
        return None;
    }
    Some(stay)
}

impl App {
    /// Has a configuration that was saved read, unless a thread is away for
    /// something else. Once that is back, this is asked again.
    pub(super) fn read_saved(&self) {
        if self.away.get() || !self.shared.saved.swap(false, Ordering::AcqRel) {
            return;
        }
        self.send(match self.shared.status() {
            // What was wrong with it may be put right now.
            Status::Stopped(_) => Errand::Start(By::Save),
            Status::Starting | Status::Running | Status::Paused => Errand::Reload(By::Save),
        });
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::AtomicBool;

    use corelane_test_support::TempDir;

    use super::*;

    /// Follows something while a test runs, which is given what is told.
    fn following(
        look: impl Fn() -> Look + Send,
        version: &Version,
        again: &AtomicBool,
        test: impl FnOnce(&Receiver<News>),
    ) {
        let (stay, gone) = channel();
        let (tell, told) = channel();
        thread::scope(|scope| {
            scope.spawn(move || {
                let times = [Duration::from_millis(5); 2];
                let again = || again.swap(false, Ordering::AcqRel);
                run(look, version, times, &gone, again, |news| {
                    let _ = tell.send(news);
                });
            });
            test(&told);
            drop(stay);
            // It ends when nobody wants to know.
            while told.recv().is_ok() {}
        });
    }

    const SOON: Duration = Duration::from_millis(100);
    const LATE: Duration = Duration::from_secs(10);

    #[test]
    fn a_saved_file_is_noticed_until_nobody_wants_to_know() {
        let folder = TempDir::new("saved");
        let path = folder.path().join("config.toml");
        fs::write(&path, "one").unwrap();
        let (version, again) = (Version::default(), AtomicBool::new(false));
        following(
            || at(&path),
            &version,
            &again,
            |told| {
                let nothing = || {
                    assert_eq!(told.recv_timeout(SOON), Err(RecvTimeoutError::Timeout));
                };
                let saved = || assert_eq!(told.recv_timeout(LATE), Ok(News::Saved));
                // Whoever reads it first reads this one.
                nothing();
                let first = at(&path).unwrap();
                version.is(first);
                nothing();
                fs::write(&path, "another").unwrap();
                saved();
                // As an editor does that writes a new file first.
                let new = folder.path().join("new");
                fs::write(&new, "yet another").unwrap();
                fs::rename(&new, &path).unwrap();
                saved();
                nothing();
                // Somebody had one read that is not there any more.
                version.is(first);
                saved();
                // Nobody could take it then.
                again.store(true, Ordering::Release);
                saved();
                nothing();
            },
        );
    }

    #[test]
    fn one_that_was_saved_while_the_first_was_read_is_not_lost() {
        let folder = TempDir::new("saved-meanwhile");
        let path = folder.path().join("config.toml");
        let (version, again) = (Version::default(), AtomicBool::new(false));
        // There was none when it was to be read.
        version.is(at(&path).unwrap());
        fs::write(&path, "the first").unwrap();
        following(
            || at(&path),
            &version,
            &again,
            |told| assert_eq!(told.recv_timeout(LATE), Ok(News::Saved)),
        );
    }

    #[test]
    fn a_file_that_is_still_being_written_is_no_news() {
        let looks = Mutex::new(0);
        let growing = || {
            let mut looks = looks.lock().unwrap();
            *looks += 1;
            Ok(Some(Stamp {
                written: std::time::SystemTime::UNIX_EPOCH,
                size: (*looks).min(20),
            }))
        };
        let (version, again) = (Version::default(), AtomicBool::new(false));
        version.is(None);
        following(growing, &version, &again, |told| {
            assert_eq!(told.recv_timeout(LATE), Ok(News::Saved));
            assert!(*looks.lock().unwrap() > 20);
            assert_eq!(told.recv_timeout(SOON), Err(RecvTimeoutError::Timeout));
        });
    }

    #[test]
    fn a_file_that_cannot_be_looked_at_is_told_once_until_it_can() {
        let away = AtomicBool::new(true);
        let look = || {
            if away.load(Ordering::Acquire) {
                Err("away".to_owned())
            } else {
                Ok(None)
            }
        };
        let (version, again) = (Version::default(), AtomicBool::new(false));
        following(look, &version, &again, |told| {
            for _ in 0..2 {
                let news = told.recv_timeout(LATE);
                assert_eq!(news, Ok(News::Trouble("away".to_owned())));
                assert_eq!(told.recv_timeout(SOON), Err(RecvTimeoutError::Timeout));
                away.store(false, Ordering::Release);
                assert_eq!(told.recv_timeout(SOON), Err(RecvTimeoutError::Timeout));
                away.store(true, Ordering::Release);
            }
        });
    }
}
