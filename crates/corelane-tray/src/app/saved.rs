//! Notices that the configuration was saved, so that nobody has to say so.
//!
//! The file may be on another machine, so a thread looks at it. It asks
//! when the file was written and how large it is, and opens nothing. The
//! window's thread then has it read as if somebody had asked.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, SystemTime};

use super::{App, By, Errand, Shared, config_file};
use crate::model::Status;

/// How often the file is looked at.
const EVERY: Duration = Duration::from_secs(2);
/// How long a file that changed has to stay as it is, for the editor to
/// finish.
const SETTLE: Duration = Duration::from_millis(200);

/// What tells whether a file changed: when it was written, and its size.
type Stamp = (SystemTime, u64);

pub(super) fn stamp(path: &Path) -> Option<Stamp> {
    let about = fs::metadata(path).ok()?;
    Some((about.modified().ok()?, about.len()))
}

/// Follows a file from one look to the next.
struct Follower {
    /// As it was when it was last told of.
    last: Option<Stamp>,
}

impl Follower {
    /// Whether the file is another one than the last time and has stopped
    /// changing. `settled` looks once more after a moment. One that is gone is
    /// no news: some editors put a new file in the place of the old one.
    fn look(&mut self, now: Option<Stamp>, settled: impl FnOnce() -> Option<Stamp>) -> bool {
        if now.is_none() || now == self.last || settled() != now {
            return false;
        }
        self.last = now;
        true
    }
}

/// Tells each time the file was saved, or when somebody asked to be told
/// `again`, until whoever wants to know is gone.
fn run(
    path: &Path,
    [every, settle]: [Duration; 2],
    gone: &Receiver<()>,
    again: impl Fn() -> bool,
    tell: impl Fn(),
) {
    let last = stamp(path);
    let mut follower = Follower { last };
    while gone.recv_timeout(every) == Err(RecvTimeoutError::Timeout) {
        let settled = || {
            thread::sleep(settle);
            stamp(path)
        };
        let asked = again();
        if follower.look(stamp(path), settled) || asked {
            tell();
        }
    }
}

/// Follows the configuration until what this returns is let go of.
pub(super) fn follow(shared: &Arc<Shared>) -> Option<Sender<()>> {
    let (stay, gone) = channel();
    let owner = Arc::clone(shared);
    let thread = thread::Builder::new().name("corelane-saved".to_owned());
    let started = thread.spawn(move || {
        // Without its folder there is no configuration, which whoever reads
        // it says.
        if let Ok(path) = config_file() {
            let again = || owner.again.swap(false, Ordering::AcqRel);
            run(&path, [EVERY, SETTLE], &gone, again, || {
                owner.saved.store(true, Ordering::Release);
                owner.wake();
            });
        }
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
    use std::sync::atomic::AtomicBool;

    use corelane_test_support::TempDir;

    use super::*;

    #[test]
    fn a_saved_file_is_noticed_until_nobody_wants_to_know() {
        let folder = TempDir::new("saved");
        let path = folder.path().join("config.toml");
        fs::write(&path, "one").unwrap();
        let (stay, gone) = channel();
        let (tell, told) = channel();
        let again = Arc::new(AtomicBool::new(false));
        let (of, asked) = (path.clone(), Arc::clone(&again));
        let thread = thread::spawn(move || {
            let times = [Duration::from_millis(5); 2];
            let again = || asked.swap(false, Ordering::AcqRel);
            run(&of, times, &gone, again, || tell.send(()).unwrap());
        });
        let soon = Duration::from_millis(100);
        assert_eq!(told.recv_timeout(soon), Err(RecvTimeoutError::Timeout));
        let late = Duration::from_secs(10);
        fs::write(&path, "another").unwrap();
        assert_eq!(told.recv_timeout(late), Ok(()));
        // As an editor does that writes a new file first.
        let new = folder.path().join("new");
        fs::write(&new, "yet another").unwrap();
        fs::rename(&new, &path).unwrap();
        assert_eq!(told.recv_timeout(late), Ok(()));
        // Nobody could take it then.
        again.store(true, Ordering::Release);
        assert_eq!(told.recv_timeout(late), Ok(()));
        drop(stay);
        thread.join().unwrap();
        assert_eq!(told.recv(), Err(std::sync::mpsc::RecvError));
    }

    #[test]
    fn a_file_is_told_of_once_it_has_changed_and_stays_that_way() {
        let at = |second, size| {
            let time = SystemTime::UNIX_EPOCH + Duration::from_secs(second);
            Some((time, size))
        };
        let mut follower = Follower { last: at(1, 10) };
        let never = || -> Option<Stamp> { panic!("nothing changed") };
        assert!(!follower.look(at(1, 10), never));
        // Still being written, and then done.
        assert!(!follower.look(at(2, 5), || at(2, 9)));
        assert!(follower.look(at(2, 9), || at(2, 9)));
        assert!(!follower.look(at(2, 9), never));
        // Gone while an editor puts the new one in its place.
        assert!(!follower.look(None, never));
        assert!(!follower.look(at(2, 9), never));
        assert!(follower.look(at(3, 9), || at(3, 9)));
        // The first configuration there is.
        let mut follower = Follower { last: None };
        assert!(follower.look(at(1, 1), || at(1, 1)));
    }
}
