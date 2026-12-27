//! Which skin is in use, and where it comes from.
//!
//! The choice is a name in the data directory, where nobody without
//! administrator rights can write. The configuration would be the wrong
//! place: it is in a folder where a program of the person could put a link
//! in the way of what the tray writes with those rights. For the same
//! reason a new skin is written by `corelane skin new`, which is started
//! without them.
//!
//! The skins of a person's own are files of theirs, which may be on another
//! machine, so they are listed and read on threads. None of those stays:
//! one reads and ends. Only while the core map is open with such a skin does
//! a thread look once a second whether the file changed.

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, SystemTime};

use corelane_core::paths;
use corelane_core::skin::files::{self, Choice};
use corelane_core::skin::{BuiltIn, Look};
use corelane_core::text;

use super::{App, Kind, MOST_LINES, Shared, open, unelevated};
use crate::model;

/// Name of the file in the data directory.
const CHOICE: &str = "skin";
/// How long the menu waits for the folder to be listed. After that it shows
/// what was there the last time.
const LISTING: Duration = Duration::from_millis(200);
/// How often the file of the skin in use is looked at while the core map is
/// open.
const WATCH_EVERY: Duration = Duration::from_secs(1);
/// How long a file that changed is left alone, for the editor to finish.
const SETTLE: Duration = Duration::from_millis(100);
/// Most threads that may be away for skins. One is the rule. More means that
/// the folder is somewhere that does not answer.
const MOST_AWAY: usize = 4;

/// Why a skin was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Why {
    /// It is the one to start with, or the configuration was read again too.
    Again,
    /// It was chosen from the menu, and is put on if it can be used.
    Chosen,
    /// The map is open, and the file may have changed.
    Watched,
}

/// A skin that was read, or what is wrong with it.
struct Read {
    name: String,
    look: Result<Look, Vec<String>>,
    why: Why,
}

/// The skin in use.
pub(super) struct Skins {
    /// The folder of the person's own, if Windows says where it is.
    folder: Option<PathBuf>,
    choice: RefCell<Choice>,
    look: Cell<Look>,
    /// What is wrong with the file of the skin in use. The last look that
    /// was fine stays until that is put right.
    flaw: RefCell<Option<String>>,
    /// What the folder held when it was last listed.
    names: RefCell<Vec<String>>,
    /// A listing that took longer than the menu waited.
    listing: RefCell<Option<Receiver<Vec<String>>>>,
    /// The skin whose file is watched. The thread ends when this goes.
    watched: RefCell<Option<(String, Sender<()>)>>,
    found: (Sender<Read>, Receiver<Read>),
    /// Every thread that is away holds one of these.
    away: Arc<()>,
}

impl Skins {
    /// The skin that was chosen last, or corelane's own. One of the person's
    /// own looks like the latter until it is read.
    pub(super) fn remembered(data: &Path, folder: Option<PathBuf>) -> Self {
        let mut text = String::new();
        let read = File::open(data.join(CHOICE)).and_then(|file| {
            // It is a name. Whatever is longer is something else.
            file.take(256).read_to_string(&mut text)
        });
        let choice = read.ok().and_then(|_| Choice::from_id(text.trim()));
        let choice = choice.unwrap_or_default();
        let look = match choice {
            Choice::BuiltIn(skin) => skin,
            Choice::Own(_) => BuiltIn::default(),
        };
        Self {
            folder,
            choice: RefCell::new(choice),
            look: Cell::new(*look.look()),
            flaw: RefCell::default(),
            names: RefCell::default(),
            listing: RefCell::default(),
            watched: RefCell::default(),
            found: channel(),
            away: Arc::default(),
        }
    }

    fn remember(&self, data: &Path) -> io::Result<()> {
        fs::write(data.join(CHOICE), self.choice.borrow().id())
    }

    /// What the icon and the core map look like.
    pub(super) fn look(&self) -> Look {
        self.look.get()
    }

    /// What is wrong with the skin in use, for the core map.
    pub(super) fn flaw(&self) -> Option<String> {
        self.flaw.borrow().clone()
    }

    /// The skin in use.
    pub(super) fn choice(&self) -> Choice {
        self.choice.borrow().clone()
    }

    /// The name of the skin in use if it is one of the person's own.
    fn own(&self) -> Option<String> {
        match &*self.choice.borrow() {
            Choice::Own(name) => Some(name.clone()),
            Choice::BuiltIn(_) => None,
        }
    }

    /// Starts a thread for something that may take its time. Returns whether
    /// it did.
    fn send(&self, job: impl FnOnce() + Send + 'static) -> bool {
        // One is held here.
        if Arc::strong_count(&self.away) > MOST_AWAY {
            return false;
        }
        let held = Arc::clone(&self.away);
        let thread = thread::Builder::new().name("corelane-skin".to_owned());
        let started = thread.spawn(move || {
            job();
            drop(held);
        });
        started.is_ok()
    }

    /// Reads a skin of the person's own. [`App::skins_back`] takes it.
    fn read(&self, name: String, why: Why, shared: &Arc<Shared>) -> bool {
        let Some(folder) = self.folder.clone() else {
            return false;
        };
        let (found, shared) = (self.found.0.clone(), Arc::clone(shared));
        self.send(move || {
            let look = files::read(&folder, &name);
            let _ = found.send(Read { name, look, why });
            shared.wake();
        })
    }

    /// Reads the skin in use again, if it is one of the person's own.
    pub(super) fn read_again(&self, shared: &Arc<Shared>) {
        if let Some(name) = self.own() {
            self.read(name, Why::Again, shared);
        }
    }

    /// Sees to it that the file of the skin in use is watched while the core
    /// map can be seen, and only then. This is asked for every frame.
    pub(super) fn watch(&self, seen: bool, shared: &Arc<Shared>) {
        let wanted = self.own().filter(|_| seen);
        let mut watched = self.watched.borrow_mut();
        if watched.as_ref().map(|(name, _)| name) == wanted.as_ref() {
            return;
        }
        *watched = None;
        let (Some(name), Some(folder)) = (wanted, self.folder.clone()) else {
            return;
        };
        let (stay, gone) = channel();
        // Also when no thread could be started: another try with every frame
        // would help nobody.
        *watched = Some((name.clone(), stay));
        let (found, shared) = (self.found.0.clone(), Arc::clone(shared));
        self.send(move || {
            changes(&folder, &name, &gone, |look| {
                let name = name.clone();
                let why = Why::Watched;
                let _ = found.send(Read { name, look, why });
                shared.wake();
            });
        });
    }

    /// All skins there are to choose from, in the order of the menu.
    pub(super) fn all(&self) -> Vec<Choice> {
        let late = self.listing.take().or_else(|| {
            let folder = self.folder.clone()?;
            let (found, listing) = channel();
            self.send(move || {
                // A folder that cannot be listed has nothing to choose from.
                let _ = found.send(files::list(&folder).unwrap_or_default());
            });
            Some(listing)
        });
        if let Some(listing) = late {
            match listing.recv_timeout(LISTING) {
                Ok(names) => *self.names.borrow_mut() = names,
                Err(RecvTimeoutError::Timeout) => *self.listing.borrow_mut() = Some(listing),
                Err(RecvTimeoutError::Disconnected) => {}
            }
        }
        let own = self.names.borrow();
        let own = own.iter().cloned().map(Choice::Own);
        let built_in = BuiltIn::ALL.map(Choice::BuiltIn);
        built_in.into_iter().chain(own).collect()
    }

    fn put_on(&self, choice: Choice, look: &Look) {
        self.choice.replace(choice);
        self.look.set(*look);
        self.flaw.replace(None);
    }

    /// Takes in what a thread has read about the skin in use. Returns what is
    /// wrong with it, for the log.
    fn take(&self, name: &str, look: Result<Look, Vec<String>>) -> Option<String> {
        if self.own().as_deref() != Some(name) {
            return None;
        }
        let why = match look {
            Ok(look) => {
                self.look.set(look);
                self.flaw.replace(None);
                return None;
            }
            Err(why) => why,
        };
        let more = why.len().saturating_sub(1);
        let mut flaw = why.into_iter().next().unwrap_or_default();
        if more > 0 {
            flaw = format!("{flaw} (and {more} more)");
        }
        self.flaw.replace(Some(flaw.clone()));
        Some(flaw)
    }
}

/// What tells whether a file changed: when it was written, and its size.
fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let about = fs::metadata(path).ok()?;
    Some((about.modified().ok()?, about.len()))
}

/// Reads a skin now and whenever its file has changed, until whoever wants to
/// know is gone.
fn changes(
    folder: &Path,
    name: &str,
    gone: &Receiver<()>,
    mut tell: impl FnMut(Result<Look, Vec<String>>),
) {
    let path = files::path(folder, name);
    let waits = |time| gone.recv_timeout(time) == Err(RecvTimeoutError::Timeout);
    let mut last = None;
    loop {
        // Looked at before the file is read: if it changes in between, that
        // is found the next time.
        let now = stamp(&path);
        if last != Some(now) {
            if last.is_some() && !waits(SETTLE) {
                return;
            }
            tell(files::read(folder, name));
            last = Some(now);
        }
        if !waits(WATCH_EVERY) {
            return;
        }
    }
}

/// Where the skins of the person's own are, or what to say if nobody knows.
fn folder() -> Result<PathBuf, String> {
    paths::skins_folder().map_err(text::no_settings_folder)
}

/// Has `corelane skin` do something in the person's folder, without
/// administrator rights, or says why it was not done.
fn ask(command: &str, arguments: &[&str], what: &str) -> Result<(), String> {
    let mut all = vec!["skin", command];
    all.extend(arguments);
    let all: Vec<_> = all.into_iter().map(OsStr::new).collect();
    let why = match unelevated::corelane(&all) {
        Ok(true) => return Ok(()),
        Ok(false) => "corelane.exe could not do it".to_owned(),
        Err(error) => error.to_string(),
    };
    Err(format!(
        "{what}: {why}.\n\nIt can be done in a terminal instead:\n\ncorelane skin {command}"
    ))
}

/// Makes a skin that looks like the one of this name and opens it in the
/// person's editor. Returns what it is called, if it was made, and whether
/// all went well or what to tell the person. This waits for a program: it is
/// not for the window's thread.
pub(super) fn make(from: &str) -> (Option<String>, Result<(), String>) {
    let made = folder().and_then(|folder| {
        let name = files::free_name(&files::list(&folder).unwrap_or_default());
        ask(
            "new",
            &[&name, "--from", from],
            "A new skin could not be made",
        )?;
        Ok((files::path(&folder, &name), name))
    });
    match made {
        Ok((path, name)) => (Some(name), open("The new skin", &path)),
        Err(why) => (None, Err(why)),
    }
}

/// Opens the folder of the skins, which is made if it is not there, or says
/// why not. Not for the window's thread either.
pub(super) fn open_folder() -> Result<(), String> {
    let folder = folder()?;
    if !folder.is_dir() {
        ask("folder", &[], "The folder of the skins could not be made")?;
    }
    open("The folder of the skins", &folder)
}

impl App {
    /// Puts on a skin and remembers it. One of the person's own is read
    /// first, and put on once that is done.
    pub(super) fn wear(&self, skin: Choice) {
        match skin {
            Choice::BuiltIn(built_in) => {
                self.put_on(skin, built_in.look());
                self.show();
            }
            Choice::Own(name) => {
                if !self.skins.read(name, Why::Chosen, &self.shared) {
                    self.tell(
                        Kind::Warning,
                        "The skin could not be read. Try again in a moment.",
                    );
                }
            }
        }
    }

    fn put_on(&self, choice: Choice, look: &Look) {
        self.skins.put_on(choice, look);
        if let Err(error) = self.skins.remember(self.shared.data.path()) {
            self.shared
                .say(&format!("the choice of a skin could not be kept: {error}"));
        }
    }

    /// Takes the skins that threads have read.
    pub(super) fn skins_back(&self) {
        while let Ok(read) = self.skins.found.1.try_recv() {
            match (read.why, read.look) {
                (Why::Chosen, Ok(look)) => self.put_on(Choice::Own(read.name), &look),
                (Why::Chosen, Err(why)) => {
                    let why = model::brief(&why.join("\n"), MOST_LINES);
                    let text = format!(
                        "This skin cannot be used, and the one in use stays in use.\n\n{why}"
                    );
                    self.tell(Kind::Warning, &text);
                }
                (why, look) => {
                    let flaw = self.skins.take(&read.name, look);
                    // Not while somebody is at work on it, who sees it on the
                    // map and would fill the log.
                    if let Some(flaw) = flaw.filter(|_| why == Why::Again) {
                        self.shared.say(&format!("the skin cannot be used: {flaw}"));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use corelane_test_support::TempDir;

    use super::*;

    fn kept(folder: &TempDir) -> Skins {
        Skins::remembered(folder.path(), Some(folder.path().into()))
    }

    fn put(folder: &TempDir, name: &str, text: &str) {
        fs::write(files::path(folder.path(), name), text).unwrap();
    }

    #[test]
    fn a_choice_is_kept_and_anything_else_is_the_default() {
        let folder = TempDir::new("skin-choice");
        let skins = kept(&folder);
        assert_eq!(skins.choice().id(), "corelane");
        for (choice, look) in [
            (Choice::BuiltIn(BuiltIn::Classic), BuiltIn::Classic),
            // It has to be read first.
            (Choice::Own("Ember".into()), BuiltIn::Corelane),
        ] {
            skins.put_on(choice.clone(), look.look());
            skins.remember(folder.path()).unwrap();
            let again = kept(&folder);
            assert_eq!(again.choice(), choice);
            assert_eq!(again.look(), *look.look());
        }
        for other in ["", "..\\other", "a/b", &"x".repeat(1000)] {
            fs::write(folder.path().join(CHOICE), other).unwrap();
            assert_eq!(kept(&folder).choice().id(), "corelane");
        }
    }

    #[test]
    fn the_menu_has_the_skins_of_corelane_and_those_in_the_folder() {
        let folder = TempDir::new("skin-menu");
        let skins = kept(&folder);
        put(&folder, "Moss", "");
        put(&folder, "Ember", "");
        let own = |name: &str| Choice::Own(name.into());
        let [corelane, classic] = BuiltIn::ALL.map(Choice::BuiltIn);
        assert_eq!(skins.all(), [corelane, classic, own("Ember"), own("Moss")]);
        fs::remove_file(files::path(folder.path(), "Moss")).unwrap();
        assert_eq!(skins.all().len(), 3);
    }

    #[test]
    fn a_mistake_keeps_the_last_look_and_is_said() {
        let folder = TempDir::new("skin-mistake");
        let skins = kept(&folder);
        let classic = *BuiltIn::Classic.look();
        skins.put_on(Choice::Own("Ember".into()), &classic);
        let wrong = || Err(vec!["Ember, line 1: no".into(), "Ember, line 2: no".into()]);
        assert_eq!(
            skins.take("Ember", wrong()).as_deref(),
            Some("Ember, line 1: no (and 1 more)")
        );
        assert!(skins.flaw().is_some());
        assert_eq!(skins.look(), classic);
        // What was read about another skin comes too late.
        assert_eq!(skins.take("Moss", Ok(Look::default())), None);
        assert_eq!(skins.look(), classic);
        let corelane = *BuiltIn::Corelane.look();
        assert_eq!(skins.take("Ember", Ok(corelane)), None);
        assert_eq!((skins.look(), skins.flaw()), (corelane, None));
        // Another skin has no part in the mistake.
        skins.take("Ember", wrong());
        skins.put_on(Choice::default(), &corelane);
        assert_eq!(skins.flaw(), None);
    }

    #[test]
    fn a_file_is_read_again_when_it_changes_until_nobody_wants_to_know() {
        let folder = TempDir::new("skin-changes");
        put(&folder, "Ember", "base = \"classic\"");
        let (stay, gone) = channel();
        let (found, looks) = channel();
        let at = folder.path().to_owned();
        let thread = thread::spawn(move || {
            changes(&at, "Ember", &gone, |look| found.send(look).unwrap());
        });
        let next = || looks.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(next(), Ok(*BuiltIn::Classic.look()));
        put(&folder, "Ember", "# as it was, and something wrong\nx = 1");
        assert!(next().unwrap_err()[0].contains("there is no `x`"));
        put(&folder, "Ember", "");
        assert_eq!(next(), Ok(*BuiltIn::Corelane.look()));
        drop(stay);
        thread.join().unwrap();
        assert!(looks.try_recv().is_err());
    }
}
