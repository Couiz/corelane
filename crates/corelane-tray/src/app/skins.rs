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

use super::{App, Kind, MOST_LINES, Shared, unelevated};
use crate::model::{self, SkinMenu};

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

    /// The name of the skin in use.
    pub(super) fn id(&self) -> String {
        self.choice.borrow().id().to_owned()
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
        let wanted = match &*self.choice.borrow() {
            Choice::Own(name) if seen => Some(name.clone()),
            _ => None,
        };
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

    /// What there is to choose from.
    pub(super) fn menu(&self) -> SkinMenu {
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
        let choice = self.choice.borrow();
        let all = BuiltIn::ALL.map(Choice::BuiltIn).into_iter();
        let mut all = all.chain(own.iter().cloned().map(Choice::Own));
        let names = BuiltIn::ALL.map(|skin| skin.name().to_owned());
        SkinMenu {
            chosen: all.position(|skin| skin == *choice),
            names: names.into_iter().chain(own.iter().cloned()).collect(),
        }
    }

    /// The skin at a place in the last menu.
    fn at(&self, at: usize) -> Option<Choice> {
        if let Some(skin) = BuiltIn::ALL.get(at) {
            return Some(Choice::BuiltIn(*skin));
        }
        let name = at.checked_sub(BuiltIn::ALL.len())?;
        Some(Choice::Own(self.names.borrow().get(name)?.clone()))
    }

    fn put_on(&self, choice: Choice, look: &Look) {
        self.choice.replace(choice);
        self.look.set(*look);
        self.flaw.replace(None);
    }

    /// Takes in what a thread has read about the skin in use. Returns what is
    /// wrong with it, for the log.
    fn take(&self, read: Read) -> Option<String> {
        if self.own().as_ref() != Some(&read.name) {
            return None;
        }
        let why = match read.look {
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
fn folder() -> Result<PathBuf, (Kind, String)> {
    paths::skins_folder().map_err(|code| {
        let why = format!("Windows would not say where your skins are (error {code:#010x}).");
        (Kind::Warning, why)
    })
}

/// Has `corelane skin` do something in the person's folder, without
/// administrator rights.
fn ask(arguments: &[&str], what: &str) -> Result<(), (Kind, String)> {
    let mut all = vec![OsStr::new("skin")];
    all.extend(arguments.iter().map(OsStr::new));
    let why = match unelevated::corelane(&all) {
        Ok(true) => return Ok(()),
        Ok(false) => "corelane.exe could not do it".to_owned(),
        Err(error) => error.to_string(),
    };
    let again = arguments.first().unwrap_or(&"--help");
    let text =
        format!("{what}: {why}.\n\nIt can be done in a terminal instead:\n\ncorelane skin {again}");
    Err((Kind::Warning, text))
}

fn opened(result: Result<(), unelevated::OpenError>, path: &Path) -> Option<(Kind, String)> {
    let error = result.err()?;
    let text = format!(
        "It could not be opened: {error}.\n\nIt is {}",
        path.display()
    );
    Some((Kind::Warning, text))
}

/// Makes a skin that looks like the one in use and opens it in the person's
/// editor. Returns its name, if it was made, and what to tell the person, if
/// anything. This waits for a program: it is not for the window's thread.
pub(super) fn make(from: &str) -> (Option<String>, Option<(Kind, String)>) {
    let made = folder().and_then(|folder| {
        let taken = files::list(&folder).unwrap_or_default();
        let name = files::free_name(&taken);
        ask(
            &["new", &name, "--from", from],
            "A new skin could not be made",
        )?;
        Ok((files::path(&folder, &name), name))
    });
    match made {
        Ok((path, name)) => (Some(name), opened(unelevated::open(&path), &path)),
        Err(told) => (None, Some(told)),
    }
}

/// Opens the folder of the skins, which is made if it is not there. Returns
/// what to tell the person, if anything. Not for the window's thread either.
pub(super) fn open_folder() -> Option<(Kind, String)> {
    let folder = match folder() {
        Ok(folder) => folder,
        Err(told) => return Some(told),
    };
    if !folder.is_dir()
        && let Err(told) = ask(&["folder"], "The folder of the skins could not be made")
    {
        return Some(told);
    }
    opened(unelevated::open(&folder), &folder)
}

impl App {
    /// Puts on the skin at a place in the menu, and remembers it. One of the
    /// person's own is read first.
    pub(super) fn wear(&self, at: usize) {
        match self.skins.at(at) {
            Some(Choice::BuiltIn(skin)) => {
                self.put_on(Choice::BuiltIn(skin), skin.look());
                self.show();
            }
            Some(Choice::Own(name)) => self.wear_own(name),
            None => {}
        }
    }

    /// Puts on a skin of the person's own once it is read.
    pub(super) fn wear_own(&self, name: String) {
        if !self.skins.read(name, Why::Chosen, &self.shared) {
            self.tell(
                Kind::Warning,
                "The skin could not be read. Try again in a moment.",
            );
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
                    let name = read.name;
                    let flaw = self.skins.take(Read { name, look, why });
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
    use super::*;

    /// A folder for a test, removed when the test is over.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let id = std::process::id();
            let folder = std::env::temp_dir().join(format!("corelane-tray-{name}-{id}"));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn skins(&self) -> Skins {
            Skins::remembered(&self.0, Some(self.0.clone()))
        }

        fn put(&self, name: &str, text: &str) {
            fs::write(files::path(&self.0, name), text).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_choice_is_kept_and_anything_else_is_the_default() {
        let folder = Folder::new("choice");
        let skins = folder.skins();
        assert_eq!(skins.id(), "corelane");
        for (choice, look) in [
            (Choice::BuiltIn(BuiltIn::Classic), BuiltIn::Classic),
            // It has to be read first.
            (Choice::Own("Ember".into()), BuiltIn::Corelane),
        ] {
            skins.put_on(choice.clone(), look.look());
            skins.remember(&folder.0).unwrap();
            let again = folder.skins();
            assert_eq!(*again.choice.borrow(), choice);
            assert_eq!(again.look(), *look.look());
        }
        for other in ["", "..\\other", "a/b", &"x".repeat(1000)] {
            fs::write(folder.0.join(CHOICE), other).unwrap();
            assert_eq!(folder.skins().id(), "corelane");
        }
    }

    #[test]
    fn the_menu_has_the_skins_of_corelane_and_those_in_the_folder() {
        let folder = Folder::new("menu");
        let skins = folder.skins();
        folder.put("Moss", "");
        folder.put("Ember", "");
        let menu = skins.menu();
        assert_eq!(menu.names, ["corelane", "Classic", "Ember", "Moss"]);
        assert_eq!(menu.chosen, Some(0));
        assert_eq!(skins.at(1), Some(Choice::BuiltIn(BuiltIn::Classic)));
        assert_eq!(skins.at(3), Some(Choice::Own("Moss".into())));
        assert_eq!(skins.at(4), None);
        skins.put_on(Choice::Own("Moss".into()), &Look::default());
        assert_eq!(skins.menu().chosen, Some(3));
        fs::remove_file(files::path(&folder.0, "Moss")).unwrap();
        assert_eq!(skins.menu().chosen, None);
    }

    #[test]
    fn a_mistake_keeps_the_last_look_and_is_said() {
        let folder = Folder::new("mistake");
        let skins = folder.skins();
        let read = |name: &str, look| Read {
            name: name.into(),
            look,
            why: Why::Watched,
        };
        let classic = *BuiltIn::Classic.look();
        skins.put_on(Choice::Own("Ember".into()), &classic);
        let wrong = || Err(vec!["Ember, line 1: no".into(), "Ember, line 2: no".into()]);
        assert_eq!(
            skins.take(read("Ember", wrong())).as_deref(),
            Some("Ember, line 1: no (and 1 more)")
        );
        assert!(skins.flaw().is_some());
        assert_eq!(skins.look(), classic);
        // What was read about another skin comes too late.
        assert_eq!(skins.take(read("Moss", Ok(Look::default()))), None);
        assert_eq!(skins.look(), classic);
        let corelane = *BuiltIn::Corelane.look();
        assert_eq!(skins.take(read("Ember", Ok(corelane))), None);
        assert_eq!((skins.look(), skins.flaw()), (corelane, None));
        // Another skin has no part in the mistake.
        skins.take(read("Ember", wrong()));
        skins.put_on(Choice::default(), &corelane);
        assert_eq!(skins.flaw(), None);
    }

    #[test]
    fn a_file_is_read_again_when_it_changes_until_nobody_wants_to_know() {
        let folder = Folder::new("changes");
        folder.put("Ember", "base = \"classic\"");
        let (stay, gone) = channel();
        let (found, looks) = channel();
        let at = folder.0.clone();
        let thread = thread::spawn(move || {
            changes(&at, "Ember", &gone, |look| found.send(look).unwrap());
        });
        let next = || looks.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(next(), Ok(*BuiltIn::Classic.look()));
        folder.put("Ember", "# as it was, and something wrong\nx = 1");
        assert!(next().unwrap_err()[0].contains("there is no `x`"));
        folder.put("Ember", "");
        assert_eq!(next(), Ok(*BuiltIn::Corelane.look()));
        drop(stay);
        thread.join().unwrap();
        assert!(looks.try_recv().is_err());
    }
}
