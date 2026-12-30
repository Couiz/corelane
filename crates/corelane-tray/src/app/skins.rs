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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::thread;
use std::time::{Duration, Instant};

use corelane_core::config;
use corelane_core::paths;
use corelane_core::skin::files::{self, Choice};
use corelane_core::skin::{BuiltIn, Letters, Look, MAX_PROBLEMS};
use corelane_core::text;

use super::{App, By, Kind, MOST_LINES, Shared, open, unelevated};
use crate::model;

/// Name of the file in the data directory.
const CHOICE: &str = "skin";
/// Name of the file that is there while the smaller letters are wanted.
const SMALL: &str = "small-letters";
/// How long the menu waits for the folder to be listed. After that it shows
/// what was there the last time.
const LISTING: Duration = Duration::from_millis(200);
/// How often the file of the skin in use is looked at while the core map is
/// open.
const WATCH_EVERY: Duration = Duration::from_secs(1);
/// How long to wait before each further try to read the skin to start with,
/// in seconds.
const TRIES: [u64; 5] = [2, 5, 15, 30, 60];
/// How long a file that changed is left alone, for the editor to finish.
const SETTLE: Duration = Duration::from_millis(100);
/// Most threads that may be away for skins. One is the rule. More means that
/// the folder is somewhere that does not answer.
const MOST_AWAY: usize = 4;

/// Says where the skins of the person's own are. Windows may look for the
/// folder on another machine, so this is not for the window's thread.
type Folder = Arc<dyn Fn() -> Result<PathBuf, String> + Send + Sync>;

/// Why a skin was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Why {
    /// It is the one to start with, or the configuration was read again too.
    Again,
    /// It was chosen, and is put on if it can be used and nothing else was
    /// chosen since. This is which choice it was.
    Chosen(u64),
    /// The map is open, and the file may have changed. This is which watch it
    /// was.
    Watched(u64),
}

/// A skin that was read, or what is wrong with it.
struct Read {
    name: String,
    look: Result<Look, Vec<String>>,
    why: Why,
    /// Which reading this was, counted from when each began.
    at: u64,
}

/// What is left to do about a skin that was read.
#[derive(Debug, PartialEq, Eq)]
enum Left {
    /// No more than to show what is so now.
    Nothing,
    /// It was put on, and is the one to remember.
    Remember,
    /// It was chosen and cannot be used. These lines say why.
    Refuse(Vec<String>),
    /// The skin in use can no longer be used. This says why.
    Log(String),
}

/// What a thread needs to read skins and to leave what it found.
#[derive(Clone)]
struct Reader {
    folder: Folder,
    /// How many readings have begun.
    begun: Arc<AtomicU64>,
    found: Sender<Read>,
}

impl Reader {
    /// Reads a skin, which may take its time. Returns which reading it was.
    fn read(&self, name: &str) -> (u64, Result<Look, Vec<String>>) {
        let at = self.begin();
        (at, parsed(name, self.text(name)))
    }

    /// Counts a reading. This comes before the file is opened, so that
    /// whatever was found by a later one is not older than what this finds.
    fn begin(&self) -> u64 {
        self.begun.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn text(&self, name: &str) -> Result<String, String> {
        files::read_text(&(self.folder)()?, name)
    }

    /// Leaves what was found for the window's thread.
    fn leave(&self, name: &str, (at, look): (u64, Result<Look, Vec<String>>), why: Why) {
        let name = name.to_owned();
        // If nobody waits for it any more, there is nobody to tell.
        let _ = self.found.send(Read {
            name,
            look,
            why,
            at,
        });
    }
}

/// The skin in use.
pub(super) struct Skins {
    reader: Reader,
    found: Receiver<Read>,
    choice: RefCell<Choice>,
    look: Cell<Look>,
    /// Whether the larger letters are wanted, where a skin has two sizes.
    large: Cell<bool>,
    /// How many times a skin was chosen. What was chosen before the last
    /// time may still be on its way, and comes too late.
    chosen: Cell<u64>,
    /// Which reading the look comes from, if it was read from a file.
    taken: Cell<u64>,
    /// What is wrong with the file of the skin in use. The last look that
    /// was fine stays until that is put right.
    flaw: RefCell<Option<String>>,
    /// What the folder held when it was last listed.
    names: RefCell<Vec<String>>,
    /// A listing that took longer than the menu waited.
    listing: RefCell<Option<Receiver<Vec<String>>>>,
    /// The skin whose file is watched. The thread ends when this goes.
    watched: RefCell<Option<(String, Sender<()>)>>,
    /// How many watches there were. What an earlier one finds comes too late.
    watches: Cell<u64>,
    /// When no thread could be had to watch a file.
    unwatched: Cell<Option<Instant>>,
    /// Every thread that is away holds one of these.
    away: Arc<()>,
}

impl Skins {
    /// The skin that was chosen last, or corelane's own. One of the person's
    /// own looks like the latter until it is read.
    pub(super) fn remembered(data: &Path) -> Self {
        Self::kept_in(data, Arc::new(folder))
    }

    fn kept_in(data: &Path, folder: Folder) -> Self {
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
        let (sender, found) = channel();
        Self {
            reader: Reader {
                folder,
                begun: Arc::default(),
                found: sender,
            },
            found,
            choice: RefCell::new(choice),
            look: Cell::new(*look.look()),
            large: Cell::new(!data.join(SMALL).exists()),
            chosen: Cell::new(0),
            taken: Cell::new(0),
            flaw: RefCell::default(),
            names: RefCell::default(),
            listing: RefCell::default(),
            watched: RefCell::default(),
            watches: Cell::new(0),
            unwatched: Cell::new(None),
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

    /// Whether the larger letters are wanted.
    pub(super) fn large(&self) -> bool {
        self.large.get()
    }

    /// The same, or nothing if the letters of the skin have only one size.
    pub(super) fn size(&self) -> Option<bool> {
        (self.look.get().style.letters == Letters::Visitor).then(|| self.large())
    }

    /// Changes to the other size, and remembers it.
    fn resize(&self, data: &Path) -> io::Result<()> {
        let large = !self.large.get();
        self.large.set(large);
        let file = data.join(SMALL);
        if !large {
            return fs::write(file, "");
        }
        match fs::remove_file(file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// What is wrong with the skin in use, for the core map.
    pub(super) fn flaw(&self) -> Option<String> {
        self.flaw.borrow().clone()
    }

    /// The skin in use.
    pub(super) fn choice(&self) -> Choice {
        self.choice.borrow().clone()
    }

    /// How many times a skin was chosen so far. As long as this is the same,
    /// nobody has asked for another one.
    pub(super) fn chosen(&self) -> u64 {
        self.chosen.get()
    }

    /// Takes in that a skin was chosen, and returns which choice that is.
    fn choose(&self) -> u64 {
        let chosen = self.chosen.get().wrapping_add(1);
        self.chosen.set(chosen);
        chosen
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
    /// Returns whether a thread could be had for that.
    fn read(&self, name: String, why: Why, shared: &Arc<Shared>) -> bool {
        let (reader, shared) = (self.reader.clone(), Arc::clone(shared));
        self.send(move || {
            reader.leave(&name, reader.read(&name), why);
            shared.wake();
        })
    }

    /// Reads the skin to start with, if it is one of the person's own. At
    /// sign-in the folder may not be there yet, so this tries again for a
    /// while, and only tells of the first time that did not work.
    pub(super) fn read_first(&self, shared: &Arc<Shared>) {
        let Some(name) = self.own() else {
            return;
        };
        let (reader, shared) = (self.reader.clone(), Arc::clone(shared));
        self.send(move || {
            let tries = TRIES.map(Duration::from_secs);
            first(&reader, &name, &tries, |found| {
                reader.leave(&name, found, Why::Again);
                shared.wake();
            });
        });
    }

    /// Reads the skin in use again, if it is one of the person's own.
    /// Returns whether that could be done.
    pub(super) fn read_again(&self, shared: &Arc<Shared>) -> bool {
        self.own()
            .is_none_or(|name| self.read(name, Why::Again, shared))
    }

    /// Sees to it that the file of the skin in use is watched while the core
    /// map can be seen, and only then. This is asked for every frame.
    pub(super) fn watch(&self, seen: bool, wake: impl Fn() + Send + 'static) {
        let choice = self.choice.borrow();
        let wanted = match &*choice {
            Choice::Own(name) if seen => Some(name),
            _ => None,
        };
        let mut watched = self.watched.borrow_mut();
        if watched.as_ref().map(|(name, _)| name) == wanted {
            return;
        }
        *watched = None;
        let watch = self.watches.get().wrapping_add(1);
        self.watches.set(watch);
        let recent = |at: Instant| at.elapsed() < WATCH_EVERY;
        let Some(name) = wanted.filter(|_| !self.unwatched.get().is_some_and(recent)) else {
            return;
        };
        let (stay, gone) = channel();
        let (reader, of) = (self.reader.clone(), name.clone());
        let sent = self.send(move || {
            changes(&reader, &of, &gone, |read| {
                reader.leave(&of, read, Why::Watched(watch));
                wake();
            });
        });
        if sent {
            *watched = Some((name.clone(), stay));
        }
        // Not with the next frame again: the threads that are away wait for
        // a disk, and are not back that soon.
        self.unwatched.set((!sent).then(Instant::now));
    }

    /// All skins there are to choose from, in the order of the menu.
    pub(super) fn all(&self) -> Vec<Choice> {
        // One that is back by now shows what was there when the menu was opened
        // the last time. That is no more than something to fall back on.
        let late = self.listing.take().filter(|listing| {
            let found = listing.try_recv();
            let waiting = matches!(found, Err(TryRecvError::Empty));
            if let Ok(names) = found {
                *self.names.borrow_mut() = names;
            }
            waiting
        });
        let late = late.or_else(|| {
            let folder = Arc::clone(&self.reader.folder);
            let (found, listing) = channel();
            let sent = self.send(move || {
                let names = folder().and_then(|folder| {
                    files::list_for_menu(&folder).map_err(|error| error.to_string())
                });
                // A folder that cannot be listed has nothing to choose from.
                let _ = found.send(names.unwrap_or_default());
            });
            sent.then_some(listing)
        });
        if let Some(listing) = late {
            match listing.recv_timeout(LISTING) {
                Ok(names) => *self.names.borrow_mut() = names,
                Err(RecvTimeoutError::Timeout) => *self.listing.borrow_mut() = Some(listing),
                Err(RecvTimeoutError::Disconnected) => {}
            }
        }
        // The list may be older than the choice, or not reach that far.
        let mut own = self.names.borrow().clone();
        if let Some(in_use) = self.own() {
            files::add(&mut own, in_use);
        }
        let own = own.into_iter().map(Choice::Own);
        let built_in = BuiltIn::ALL.map(Choice::BuiltIn);
        built_in.into_iter().chain(own).collect()
    }

    fn put_on(&self, choice: Choice, look: &Look) {
        self.choice.replace(choice);
        self.look.set(*look);
        self.flaw.replace(None);
    }

    /// Takes in what a thread has read, unless it comes too late: something
    /// else was chosen since, or a later reading of the skin in use is back
    /// already.
    fn take(&self, read: Read) -> Left {
        let Read {
            name,
            look,
            why,
            at,
        } = read;
        let in_use = self.own().as_ref() == Some(&name);
        let wanted = match why {
            Why::Chosen(which) => which == self.chosen.get(),
            Why::Again => in_use,
            Why::Watched(watch) => in_use && watch == self.watches.get(),
        };
        if !wanted || in_use && at < self.taken.get() {
            return Left::Nothing;
        }
        let lines = match (look, why) {
            (Ok(look), _) => {
                self.taken.set(at);
                if !matches!(why, Why::Watched(_)) {
                    // Whoever watches the file may last have found it bad,
                    // and would not say so again if it is once more. The
                    // next watch begins afresh.
                    self.watched.replace(None);
                }
                self.put_on(Choice::Own(name), &look);
                return match why {
                    Why::Chosen(_) => Left::Remember,
                    Why::Again | Why::Watched(_) => Left::Nothing,
                };
            }
            (Err(lines), Why::Chosen(_)) => return Left::Refuse(lines),
            (Err(lines), Why::Again | Why::Watched(_)) => lines,
        };
        self.taken.set(at);
        let more = lines.len().saturating_sub(1);
        let mut flaw = lines.into_iter().next().unwrap_or_default();
        if more >= MAX_PROBLEMS {
            flaw.push_str(" (and many more)");
        } else if more > 0 {
            flaw = format!("{flaw} (and {more} more)");
        }
        self.flaw.replace(Some(flaw.clone()));
        // Not while somebody is at work on it, who sees it on the map and
        // would fill the log.
        if why == Why::Again {
            // Whoever watches the file may have read it without trouble, and
            // would wait for it to change. The next watch begins with a
            // reading, and tries again until that works.
            self.watched.replace(None);
            Left::Log(flaw)
        } else {
            Left::Nothing
        }
    }
}

/// The look a text stands for, or what is wrong with it or kept it from being
/// read.
fn parsed(name: &str, text: Result<String, String>) -> Result<Look, Vec<String>> {
    files::parse(name, &text.map_err(|why| vec![why])?)
}

/// Reads a skin until that works, with these times in between. Tells what
/// came of it the first time, and when it worked.
fn first(
    reader: &Reader,
    name: &str,
    tries: &[Duration],
    mut tell: impl FnMut((u64, Result<Look, Vec<String>>)),
) {
    let mut found = reader.read(name);
    let worked = found.1.is_ok();
    tell(found);
    if worked {
        return;
    }
    for wait in tries {
        thread::sleep(*wait);
        found = reader.read(name);
        if found.1.is_ok() {
            tell(found);
            return;
        }
    }
}

/// Reads a skin now and whenever its file has changed, until whoever wants to
/// know is gone.
fn changes(
    reader: &Reader,
    name: &str,
    gone: &Receiver<()>,
    mut tell: impl FnMut((u64, Result<Look, Vec<String>>)),
) {
    let waits = |time| gone.recv_timeout(time) == Err(RecvTimeoutError::Timeout);
    let mut last = None;
    loop {
        // Looked at before the file is read: if it changes in between, that
        // is found the next time.
        let folder = (reader.folder)().ok();
        let now = folder.and_then(|folder| config::stamp(&files::path(&folder, name)).ok());
        // That may have taken long enough for nobody to want it any more.
        if gone.try_recv() == Err(TryRecvError::Disconnected) {
            return;
        }
        let changed = last
            .as_ref()
            .is_none_or(|(then, _, _): &(_, bool, _)| *then != now);
        // What kept it from being read may have passed without a trace on the
        // file: an editor had it to itself for a moment, or a server was away.
        // What is wrong in the text stays until the file changes.
        if changed || last.as_ref().is_some_and(|(_, was_read, _)| !was_read) {
            if changed && last.is_some() && !waits(SETTLE) {
                return;
            }
            let at = reader.begin();
            let text = reader.text(name);
            let was_read = text.is_ok();
            let look = parsed(name, text);
            if changed || last.is_none_or(|(.., before)| before != look) {
                tell((at, look.clone()));
            }
            last = Some((now, was_read, look));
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
        // As it can with a folder on a server. Whether it was done after all
        // shows in the folder. A file that is there by now may be somebody
        // else's, so none is taken for the one that was asked for.
        Err(error) if error.is_late() => {
            return Err(format!(
                "{what}: corelane.exe takes too long. It may still be done in a moment. Look \
                 in the menu under Skin."
            ));
        }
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
        // What is wrong with the one to copy is said here, where it is known.
        if let Some(from) = Choice::from_id(from) {
            files::copy_of(&folder, &from)
                .map_err(|why| format!("A new skin could not be made from this one:\n\n{why}"))?;
        }
        let name = files::free_name(&folder);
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
        let which = self.skins.choose();
        match skin {
            Choice::BuiltIn(built_in) => {
                self.skins.put_on(skin, built_in.look());
                self.remember_skin();
                self.show();
            }
            Choice::Own(name) => {
                if !self.skins.read(name, Why::Chosen(which), &self.shared) {
                    self.skin_unread(By::Menu);
                }
            }
        }
    }

    /// Changes between the larger and the smaller letters.
    pub(super) fn resize_letters(&self) {
        if let Err(error) = self.skins.resize(self.shared.data.path()) {
            self.shared.trouble(&format!(
                "the size of the letters could not be kept: {error}"
            ));
        }
        self.show();
    }

    /// Reads the skin in use again, or says that it could not be done.
    pub(super) fn reload_skin(&self, by: By) {
        if !self.skins.read_again(&self.shared) {
            self.skin_unread(by);
        }
    }

    fn skin_unread(&self, by: By) {
        self.complain(by, "The skin could not be read. Try again in a moment.");
    }

    /// Has the file of the skin in use watched while the core map can be
    /// seen. Behind a game nobody edits a skin.
    pub(super) fn watch_skin(&self) {
        let seen = self.flyout.is_open() && !self.flyout.is_over_game();
        let shared = Arc::clone(&self.shared);
        self.skins.watch(seen, move || shared.wake());
    }

    fn remember_skin(&self) {
        if let Err(error) = self.skins.remember(self.shared.data.path()) {
            self.shared
                .trouble(&format!("the choice of a skin could not be kept: {error}"));
        }
    }

    /// Takes the skins that threads have read.
    pub(super) fn skins_back(&self) {
        while let Ok(read) = self.skins.found.try_recv() {
            match self.skins.take(read) {
                Left::Nothing => {}
                Left::Remember => self.remember_skin(),
                Left::Refuse(why) => {
                    let why = why.join("\n");
                    let first = why.lines().next().unwrap_or_default();
                    self.shared
                        .record(&format!("the skin cannot be used: {first}"), true);
                    self.shared
                        .say(&format!("the skin that was chosen cannot be used:\n{why}"));
                    let why = model::brief(&why, MOST_LINES);
                    let text = format!(
                        "This skin cannot be used, and the one in use stays in use.\n\n{why}"
                    );
                    self.tell(Kind::Warning, &text);
                }
                Left::Log(flaw) => self
                    .shared
                    .trouble(&format!("the skin cannot be used: {flaw}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use corelane_test_support::TempDir;

    use super::*;

    fn kept(folder: &TempDir) -> Skins {
        Skins::kept_in(folder.path(), at(folder))
    }

    fn at(folder: &TempDir) -> Folder {
        let path = folder.path().to_owned();
        Arc::new(move || Ok(path.clone()))
    }

    /// Something that was read, the `at`th time.
    fn read(name: &str, at: u64, why: Why, look: Result<Look, Vec<String>>) -> Read {
        let name = name.to_owned();
        Read {
            name,
            look,
            why,
            at,
        }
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
    fn the_size_of_the_letters_is_kept_for_every_skin_that_has_two() {
        let folder = TempDir::new("skin-letters");
        let skins = kept(&folder);
        for large in [true, false, true] {
            assert_eq!(skins.size(), Some(large));
            assert_eq!(kept(&folder).size(), Some(large));
            let classic = Choice::BuiltIn(BuiltIn::Classic);
            skins.put_on(classic, BuiltIn::Classic.look());
            assert_eq!((skins.size(), skins.large()), (None, large));
            skins.put_on(Choice::default(), BuiltIn::Corelane.look());
            skins.resize(folder.path()).unwrap();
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
        // The one in use has its place there, whatever was listed.
        skins.put_on(own("Coal"), BuiltIn::Corelane.look());
        assert_eq!(skins.all()[2..], [own("Coal"), own("Ember")]);
        // A list that came late is from before, and there is a new one.
        let (late, listing) = channel();
        late.send(vec!["Moss".into()]).unwrap();
        skins.listing.replace(Some(listing));
        assert_eq!(skins.all()[2..], [own("Coal"), own("Ember")]);
    }

    #[test]
    fn the_skin_to_start_with_is_tried_again_until_it_is_there() {
        let folder = TempDir::new("skin-first");
        let reader = kept(&folder).reader;
        let mut told = Vec::new();
        let tries = [Duration::ZERO; 3];
        first(&reader, "Ember", &tries, |(at, look)| {
            told.push((at, look.is_ok()));
            put(&folder, "Ember", "");
        });
        assert_eq!(told, [(1, false), (2, true)]);
        told.clear();
        first(&reader, "Ember", &tries, |(at, look)| {
            told.push((at, look.is_ok()));
        });
        assert_eq!(told, [(3, true)]);
        // One that stays away is told of once.
        told.clear();
        first(&reader, "Moss", &tries, |(at, look)| {
            told.push((at, look.is_ok()));
        });
        assert_eq!(told, [(4, false)]);
    }

    #[test]
    fn a_mistake_keeps_the_last_look_and_is_said() {
        let folder = TempDir::new("skin-mistake");
        let skins = kept(&folder);
        let classic = *BuiltIn::Classic.look();
        skins.put_on(Choice::Own("Ember".into()), &classic);
        let wrong = || Err(vec!["Ember, line 1: no".into(), "Ember, line 2: no".into()]);
        let said = "Ember, line 1: no (and 1 more)";
        assert_eq!(
            skins.take(read("Ember", 1, Why::Again, wrong())),
            Left::Log(said.into())
        );
        assert_eq!(skins.flaw().as_deref(), Some(said));
        assert_eq!(skins.look(), classic);
        // Whoever is at work on it sees it on the map.
        let seen = read("Ember", 2, Why::Watched(0), wrong());
        assert_eq!(skins.take(seen), Left::Nothing);
        assert!(skins.flaw().is_some());
        // What was read about another skin has no part in this.
        let corelane = *BuiltIn::Corelane.look();
        skins.take(read("Moss", 3, Why::Again, Ok(corelane)));
        assert_eq!(skins.look(), classic);
        skins.take(read("Ember", 4, Why::Watched(0), Ok(corelane)));
        assert_eq!((skins.look(), skins.flaw()), (corelane, None));
        // Another skin has no part in the mistake.
        skins.take(read("Ember", 5, Why::Watched(0), wrong()));
        skins.put_on(Choice::default(), &corelane);
        assert_eq!(skins.flaw(), None);
        let many = Err(vec!["no".into(); MAX_PROBLEMS + 1]);
        skins.put_on(Choice::Own("Ember".into()), &classic);
        skins.take(read("Ember", 6, Why::Watched(0), many));
        assert_eq!(skins.flaw().unwrap(), "no (and many more)");
    }

    #[test]
    fn what_was_asked_for_last_stays() {
        let folder = TempDir::new("skin-late");
        let skins = kept(&folder);
        let [corelane, classic] = [BuiltIn::Corelane, BuiltIn::Classic].map(|b| *b.look());
        let own = |name: &str| Choice::Own(name.into());
        // Ember takes its time, and Classic is chosen meanwhile.
        let ember = Why::Chosen(skins.choose());
        skins.choose();
        skins.put_on(Choice::BuiltIn(BuiltIn::Classic), &classic);
        for look in [Ok(corelane), Err(vec!["no".into()])] {
            assert_eq!(skins.take(read("Ember", 1, ember, look)), Left::Nothing);
            assert_eq!(skins.choice(), Choice::BuiltIn(BuiltIn::Classic));
            assert_eq!((skins.look(), skins.flaw()), (classic, None));
        }
        // One that cannot be used changes nothing, and one that can is put on.
        let moss = Why::Chosen(skins.choose());
        let why = vec!["Moss, line 1: no".to_owned()];
        assert_eq!(
            skins.take(read("Moss", 2, moss, Err(why.clone()))),
            Left::Refuse(why)
        );
        assert_eq!(skins.choice(), Choice::BuiltIn(BuiltIn::Classic));
        let moss = Why::Chosen(skins.choose());
        let found = read("Moss", 4, moss, Ok(corelane));
        assert_eq!(skins.take(found), Left::Remember);
        assert_eq!((skins.choice(), skins.look()), (own("Moss"), corelane));
        // Of two readings of one skin, the later one holds.
        for why in [Why::Again, Why::Watched(0), moss] {
            for look in [Ok(classic), Err(vec!["no".into()])] {
                assert_eq!(skins.take(read("Moss", 3, why, look)), Left::Nothing);
                assert_eq!((skins.look(), skins.flaw()), (corelane, None));
            }
        }
        skins.take(read("Moss", 5, Why::Watched(0), Ok(classic)));
        assert_eq!(skins.look(), classic);
    }

    /// Reads what threads leave until the skin is as wanted.
    fn until(skins: &Skins, fine: bool) {
        for _ in 0..200 {
            skins.watch(true, || {});
            if let Ok(read) = skins.found.recv_timeout(Duration::from_millis(50)) {
                skins.take(read);
            }
            if skins.flaw().is_none() == fine {
                return;
            }
        }
        panic!("{:?}", skins.flaw());
    }

    #[test]
    fn a_watch_goes_on_after_trouble_that_it_did_not_see() {
        let folder = TempDir::new("skin-trouble");
        let skins = kept(&folder);
        put(&folder, "Ember", "base = \"classic\"");
        skins.put_on(Choice::Own("Ember".into()), BuiltIn::Corelane.look());
        skins.watch(true, || {});
        let found = skins.found.recv_timeout(Duration::from_secs(20)).unwrap();
        skins.take(found);
        assert_eq!(skins.look(), *BuiltIn::Classic.look());
        // Reload finds the folder away for a moment. The file does not change.
        let away = Err(vec!["away".to_owned()]);
        skins.take(read("Ember", 1000, Why::Again, away));
        assert!(skins.flaw().is_some());
        skins.reader.begun.store(1000, Ordering::Relaxed);
        until(&skins, true);
        skins.watch(false, || {});
    }

    #[test]
    fn the_same_trouble_is_said_again_after_a_reload_that_worked() {
        let folder = TempDir::new("skin-again");
        let skins = kept(&folder);
        let there = "base = \"classic\"";
        put(&folder, "Ember", there);
        skins.put_on(Choice::Own("Ember".into()), BuiltIn::Corelane.look());
        fs::remove_file(files::path(&at(&folder)().unwrap(), "Ember")).unwrap();
        until(&skins, false);
        // It is back, a reload reads it, and it is gone before the watch
        // looks once more.
        let fine = Ok(*BuiltIn::Classic.look());
        let begun = skins.reader.begun.fetch_add(1, Ordering::Relaxed) + 1;
        skins.take(read("Ember", begun, Why::Again, fine));
        assert_eq!(skins.flaw(), None);
        until(&skins, false);
        skins.watch(false, || {});
    }

    #[test]
    fn a_watch_that_ended_has_no_say() {
        let folder = TempDir::new("skin-retired");
        let skins = kept(&folder);
        put(&folder, "Ember", "");
        skins.put_on(Choice::Own("Ember".into()), BuiltIn::Corelane.look());
        skins.watch(true, || {});
        let old = Why::Watched(skins.watches.get());
        skins.watch(false, || {});
        skins.watch(true, || {});
        let wrong = Err(vec!["no".to_owned()]);
        skins.take(read("Ember", 1000, old, wrong));
        assert_eq!(skins.flaw(), None);
        // Nor does it read once more when the folder answers at last.
        let (stay, gone) = channel();
        let (answer, waiting) = channel::<()>();
        let waiting = std::sync::Mutex::new(waiting);
        let there = at(&folder);
        let reader = Reader {
            folder: Arc::new(move || {
                let _ = waiting.lock().unwrap().recv();
                there()
            }),
            ..kept(&folder).reader
        };
        let begun = Arc::clone(&reader.begun);
        let thread = thread::spawn(move || changes(&reader, "Ember", &gone, |_| panic!()));
        drop(stay);
        drop(answer);
        thread.join().unwrap();
        assert_eq!(begun.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_file_is_watched_as_soon_as_a_thread_can_be_had() {
        let folder = TempDir::new("skin-threads");
        let skins = kept(&folder);
        put(&folder, "Ember", "base = \"classic\"");
        skins.put_on(Choice::Own("Ember".into()), BuiltIn::Corelane.look());
        let (free, held) = channel::<()>();
        let held = Arc::new(std::sync::Mutex::new(held));
        for _ in 0..MOST_AWAY {
            let held = Arc::clone(&held);
            assert!(skins.send(move || {
                let _ = held.lock().unwrap().recv();
            }));
        }
        assert!(!skins.send(|| {}));
        skins.watch(true, || {});
        assert!(skins.watched.borrow().is_none());
        // Not tried again at once.
        let tried = skins.unwatched.get();
        assert!(tried.is_some());
        skins.watch(true, || {});
        assert_eq!(skins.unwatched.get(), tried);
        drop(free);
        let found = (0..200).find_map(|_| {
            skins.watch(true, || {});
            skins.found.recv_timeout(Duration::from_millis(100)).ok()
        });
        assert_eq!(found.unwrap().look, Ok(*BuiltIn::Classic.look()));
        assert!(skins.watched.borrow().is_some());
        assert_eq!(skins.unwatched.get(), None);
        skins.watch(false, || {});
        assert!(skins.watched.borrow().is_none());
    }

    #[test]
    fn a_file_is_read_again_when_it_changes_until_nobody_wants_to_know() {
        let folder = TempDir::new("skin-changes");
        put(&folder, "Ember", "base = \"classic\"");
        let (stay, gone) = channel();
        let (found, looks) = channel();
        let reader = kept(&folder).reader;
        // The folder is away for a while, and the file stays what it was.
        let away = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (is_away, there) = (Arc::clone(&away), at(&folder));
        let folder_of = move || {
            if is_away.load(Ordering::SeqCst) {
                return Err("away".to_owned());
            }
            there()
        };
        let reader = Reader {
            folder: Arc::new(folder_of),
            ..reader
        };
        let thread = thread::spawn(move || {
            changes(&reader, "Ember", &gone, |read| found.send(read).unwrap());
        });
        let mut before = 0;
        let mut next = || {
            let (at, look) = looks.recv_timeout(Duration::from_secs(20)).unwrap();
            assert!(at > before);
            before = at;
            look
        };
        assert_eq!(next(), Ok(*BuiltIn::Classic.look()));
        put(&folder, "Ember", "# as it was, and something wrong\nx = 1");
        assert!(next().unwrap_err()[0].contains("there is no `x`"));
        put(&folder, "Ember", "");
        assert_eq!(next(), Ok(*BuiltIn::Corelane.look()));
        away.store(true, Ordering::SeqCst);
        assert_eq!(next(), Err(vec!["away".to_owned()]));
        away.store(false, Ordering::SeqCst);
        assert_eq!(next(), Ok(*BuiltIn::Corelane.look()));
        drop(stay);
        thread.join().unwrap();
        assert!(looks.try_recv().is_err());
    }

    /// Nothing about the file shows that it can be read again.
    #[test]
    fn a_file_that_could_not_be_read_is_tried_again() {
        use std::os::windows::fs::OpenOptionsExt as _;

        let folder = TempDir::new("skin-locked");
        put(&folder, "Ember", "base = \"classic\"");
        let path = files::path(folder.path(), "Ember");
        let alone = File::options().read(true).share_mode(0).open(path).unwrap();
        let (stay, gone) = channel();
        let (found, looks) = channel();
        let reader = kept(&folder).reader;
        let thread = thread::spawn(move || {
            changes(&reader, "Ember", &gone, |read| found.send(read.1).unwrap());
        });
        let next = || looks.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(next().is_err());
        // Said once, however often it is tried.
        thread::sleep(WATCH_EVERY * 2);
        assert!(looks.try_recv().is_err());
        drop(alone);
        assert_eq!(next(), Ok(*BuiltIn::Classic.look()));
        drop(stay);
        thread.join().unwrap();
    }
}
