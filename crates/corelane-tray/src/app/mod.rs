//! corelane in the notification area.
//!
//! One thread owns a window that is never shown, the icon and its menu;
//! another serves, as `corelane run` does. The serving thread says what it
//! does in the log and what state it is in to the first thread, and never
//! waits for either.
//!
//! The window's thread is the one that hears a request to leave, from the
//! menu or from Windows when the person signs out, and leaving is what
//! puts everything back. So it never waits for anything that may not come:
//! the configuration and the skins are in the person's folders, which may be
//! on another machine, and are read on threads of their own that hand back
//! what they found.
//!
//! The process runs with administrator rights on a desktop where programs
//! without them run too, so what it takes from that desktop is kept small.
//! Windows keeps most messages of those programs from this window. Of the
//! messages the window acts on, two get through, which the notification
//! area needs: the icon's own message, which the taskbar sends, and the
//! news that a taskbar was made. Neither is trusted with anything. The
//! first can open the map or the menu. Neither accepts a command through
//! that message. The second has the icon
//! put in place again, once in a while however often it comes. And nothing
//! a person opens from here runs with corelane's rights.
//!
//! Nor does corelane's own work depend on a message getting through. Any
//! of those programs can fill the window's queue, and then nothing more
//! can be posted to it. What the other threads have for the window is
//! therefore kept where the window's thread finds it by itself, and a
//! message only wakes it: see [`Shared::wake`].

#[cfg(feature = "demo")]
#[cfg_attr(test, allow(dead_code, unused_imports))]
mod demo;
mod flyout;
mod front;
mod meter;
#[cfg(not(all(feature = "demo", not(test))))]
mod outside;
mod saved;
mod skins;

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{self, Read as _, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use corelane_core::config::{self, Beside, Config, Hotkey, Hotkeys, Modifiers, ReadError, Stamp};
use corelane_core::engine;
use corelane_core::logfile::{self, LogFile};
use corelane_core::output::Lines;
use corelane_core::skin::files::Choice;
use corelane_core::text;
use corelane_core::topology::Topology;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NINF_KEY, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreateIconFromResourceEx, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW,
    FindWindowW, GWLP_USERDATA, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, HICON, HMENU,
    IDI_APPLICATION, IsWindow, KillTimer, LR_DEFAULTCOLOR, LoadIconW, MB_ICONERROR,
    MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MESSAGEBOX_STYLE,
    MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, MSGFLT_ALLOW, MessageBoxW,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SM_CXSMICON,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenuEx, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_ENDSESSION, WM_HOTKEY,
    WM_NULL, WM_QUERYENDSESSION, WM_TIMER, WNDCLASSEXW,
};

#[cfg(all(feature = "demo", not(test)))]
use self::demo as outside;
use self::outside::run::{self, Inbox, Recovered, Remote, RunError, Served};
use self::outside::{DataDir, install, paths, topology, unelevated};
use crate::BRAND;
use crate::logs::Logs;
use crate::model::{
    self, Action, Board, Chosen, Entry, Notice, Parting, Press, Registrar, Status, Step, Throttle,
};
use crate::spectrum::Spectrum;
use crate::wide::{field, wide};
use crate::{icon, scene};

/// Name of the window's class. Another program with administrator rights
/// can find the window by it and close it, which is how this one is asked
/// to leave: `corelane install` and `corelane uninstall` do.
const CLASS: &str = install::TRAY_WINDOW_CLASS;

/// What the notification area sends when something is done to the icon.
/// Windows lets it through from programs without administrator rights,
/// because the taskbar is one; so it may come from any of them. The most
/// a made-up one does is to open the menu.
const CALLBACK: u32 = WM_APP + 1;
/// What another thread sends when it has left something for the window's
/// thread: a status that changed, or what an errand found. It carries
/// nothing, and only wakes the window's thread, which finds what was left
/// where it is kept.
const NEWS: u32 = WM_APP + 2;

/// The icon's number among the icons of the window.
const ICON: u32 = 1;
/// The timer that tries again to put the icon in place.
const RETRY: usize = 1;
/// How long it waits between two tries, in milliseconds.
const RETRY_EVERY: u32 = 2000;
/// The timer that moves the icon with the bars when it had just been moved.
const MOVE: usize = 2;
/// How long that timer waits, in milliseconds.
const MOVE_AFTER: u32 = 100;
/// How long it waits while the icon is covered, in milliseconds. That is
/// longer than samples are apart, which bring it up to date as well: this is
/// for when there are none.
const COVERED_AFTER: u32 = 6_000;
/// How far apart, at least, the times are at which the news that a taskbar
/// was made has the icon put in place again at once. Any program can send
/// that news, and each time costs several exchanges with the taskbar.
const REMAKE_APART: Duration = Duration::from_secs(2);

/// How far apart, at least, the icon is moved with the bars of the open core
/// map. Each change has Explorer draw the notification area again, which
/// costs far more than drawing the map does.
const ICON_APART: Duration = Duration::from_millis(100);

/// How long leaving waits for everything to be put back.
const LEAVING: Duration = Duration::from_secs(5);
/// How long it waits when Windows is shutting down or the person is
/// signing out. Windows gives a program a few seconds, and then ends it.
const ENDING: Duration = Duration::from_secs(3);
/// How long the last lines of the log are waited for.
const LAST_WORDS: Duration = Duration::from_secs(2);

/// How many lines of the log "Show recent activity" shows.
const RECENT: usize = 12;
/// How many lines of a longer text a message shows.
const MOST_LINES: usize = 12;

/// How something was asked for.
#[derive(Clone, Copy)]
enum By {
    /// From the menu: whoever asked is looking at corelane.
    Menu,
    /// With a hotkey: whoever asked is looking at something else, most
    /// likely a game, and a message put in front of it would be in the way.
    Key,
    /// By saving the configuration: whoever did is looking at an editor.
    Save,
}

/// What kind of news a message is.
#[derive(Clone, Copy)]
enum Kind {
    Information,
    Warning,
    Error,
}

/// Shows a message and waits until it is closed. It stays above other
/// windows: while it is open the icon does nothing, and a message that was
/// lost behind a window would leave the icon looking dead.
fn message(kind: Kind, text: &str) {
    let style: MESSAGEBOX_STYLE = match kind {
        Kind::Information => MB_ICONINFORMATION,
        Kind::Warning => MB_ICONWARNING,
        Kind::Error => MB_ICONERROR,
    };
    let text = wide(text);
    let title = wide(&model::name());
    // SAFETY: both texts end with a zero and outlive the call.
    unsafe {
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_SETFOREGROUND | MB_TOPMOST | style,
        )
    };
}

/// The log, together with the directory it is in.
///
/// The thread that writes the log may still be writing when everything
/// else has given up waiting for it. It keeps the directory in hand
/// itself, so that the log is never written to a directory that someone
/// could have put another in the place of: see [`corelane_core::logfile`].
struct HeldLog {
    log: LogFile,
    /// Let go of after the log is closed.
    _data: Arc<DataDir>,
}

impl Write for HeldLog {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.log.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.log.flush()
    }
}

/// What the threads share.
struct Shared {
    board: Mutex<Board>,
    bench: Mutex<meter::Bench>,
    bench_wake: Condvar,
    /// The log, until the last line was said.
    log: Mutex<Option<Lines>>,
    /// What the window LOGS of the core map tells.
    logs: Mutex<Logs>,
    /// Which version of the configuration was read last.
    version: saved::Version,
    /// Whether the configuration was saved and nobody has read it since.
    saved: AtomicBool,
    /// Whether that could not be done just now, and is to be told once more.
    again: AtomicBool,
    /// The window to wake when something changes; null before there is
    /// one, and after it stopped listening.
    window: AtomicPtr<core::ffi::c_void>,
    /// Whether another thread has left something that the window's thread
    /// has not looked at yet: see [`Shared::wake`].
    news: AtomicBool,
    data: Arc<DataDir>,
}

impl Shared {
    fn board(&self) -> std::sync::MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn status(&self) -> Status {
        self.board().status().clone()
    }

    /// Changes the status and tells the window, without waiting for it.
    fn set(&self, status: Status) {
        self.bench().enter(&status);
        self.board().set(status);
        self.poke();
        self.wake();
    }

    /// Has the window's thread look at what was left for it, a status or
    /// what an errand found, without waiting for it. Called after the
    /// thing is left, never before.
    ///
    /// That there is something to look at is noted here, where the
    /// window's thread finds it with [`App::look`], and the message does
    /// no more than wake that thread. So it does no harm when the message
    /// cannot be posted. That happens when the window's queue is full,
    /// which any program on the desktop can bring about with the messages
    /// the window lets through. A full queue has the window's thread at
    /// work, and it looks after every message it takes from the queue.
    /// Only while a menu or a message is open does Windows take them, and
    /// the look waits for the next of these messages that gets through,
    /// for the timer, or for the menu or message to be closed.
    fn wake(&self) {
        self.news.store(true, Ordering::Release);
        let window = self.window.load(Ordering::Relaxed);
        if !window.is_null() {
            // SAFETY: posting takes no pointers. If the window is gone,
            // the call fails and nothing is lost.
            unsafe { PostMessageW(window, NEWS, 0, 0) };
        }
    }

    /// Adds lines to the log, each with the time, without waiting for them
    /// to be written.
    fn say(&self, lines: &str) {
        let mut log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(log) = log.as_mut() {
            let stamp = logfile::stamp();
            for line in lines.lines() {
                log.say(format!("{stamp} {line}"));
            }
        }
    }

    fn logs(&self) -> std::sync::MutexGuard<'_, Logs> {
        self.logs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Has the window LOGS tell something, and not the log.
    fn record(&self, what: &str, trouble: bool) {
        self.logs().add(logfile::stamp(), what, trouble);
        self.wake();
    }

    /// Adds what went wrong to the log, and has the window LOGS tell it.
    fn trouble(&self, what: &str) {
        self.say(what);
        self.record(what, true);
    }

    /// Waits for the log to be written, but not for long. Nothing can be
    /// said after this. What is not written by then is written all the
    /// same, if the program lives long enough: the thread that writes
    /// keeps what it needs.
    fn finish(&self) {
        let log = self
            .log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(log) = log {
            let _ = log.finish(LAST_WORDS);
        }
    }
}

/// Reads the few words that were kept in this file. Whatever is longer is
/// something else.
fn kept(file: &Path) -> io::Result<String> {
    let mut text = String::new();
    File::open(file)?.take(256).read_to_string(&mut text)?;
    Ok(text)
}

/// The size of a structure, as Windows wants it told.
fn bytes<T>() -> u32 {
    u32::try_from(size_of::<T>()).unwrap_or_default()
}

/// Where a message puts the pointer, or something else on the screen.
fn pointer(places: LPARAM) -> (i32, i32) {
    let [a, b, c, d, ..] = places.to_le_bytes();
    let half = |bytes| i32::from(i16::from_le_bytes(bytes));
    (half([a, b]), half([c, d]))
}

/// Where the person's configuration is, or why that cannot be told.
fn config_file() -> Result<PathBuf, String> {
    paths::config_file().map_err(text::no_settings_folder)
}

/// Why there is nothing to serve with.
struct Unread {
    /// All there is to say.
    whole: String,
    /// The same on one line, without the path of the file.
    brief: String,
    /// Whether this may pass with nobody doing anything: an editor has the
    /// file to itself for a moment, or a server is away.
    passing: bool,
}

impl From<String> for Unread {
    fn from(why: String) -> Self {
        Self {
            brief: why.clone(),
            whole: why,
            passing: false,
        }
    }
}

impl Unread {
    /// Something that passes when whoever writes the file is done.
    fn passing(why: &str) -> Self {
        Self {
            passing: true,
            ..why.to_owned().into()
        }
    }
}

/// When a configuration is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Take {
    /// As it is: somebody asked for it.
    Now,
    /// Once whoever saved it is done.
    Done,
    /// This version as it is, after it was waited for long enough. Another
    /// one is waited for like the first.
    Late(Option<Stamp>),
}

/// Reads the person's configuration, or says why it cannot be used.
///
/// A file that was just saved has to be the same for a moment after it was
/// read, or what was read may be the half of it. Its editor may also not be
/// done while somebody has it open to write it, or while there is no rule in
/// it, with which corelane would let go of everything. It is only taken like
/// that when it stays like that: see [`Take`].
///
/// This reads a file from the person's folders, and takes as long as that
/// takes: it is not for the window's thread.
fn load(version: &saved::Version, take: Take) -> Result<Config, Unread> {
    let path = config_file().inspect_err(|_| version.is(None))?;
    load_from(&path, version, take)
}

fn load_from(path: &Path, version: &saved::Version, take: Take) -> Result<Config, Unread> {
    let now = config::stamp(path).ok();
    // Also if it cannot be read: it is not told of again until it changes.
    version.is(now);
    let writing = || Unread::passing("the file is still being written");
    let any = |stamp| take == Take::Now || take == Take::Late(stamp);
    let beside = if any(now) {
        Beside::Writers
    } else {
        Beside::Readers
    };
    let found = config::read_own_stamped(path, beside);
    let (text, stamp) = found.map_err(|error| unread(path, &error, take))?;
    version.is(Some(stamp));
    let last = any(Some(stamp));
    if beside == Beside::Writers && !last {
        // It is another one since the look before.
        return Err(writing());
    }
    if take != Take::Now {
        thread::sleep(saved::SETTLE);
        match config::stamp(path) {
            Ok(now) if now == stamp => {}
            Ok(_) => return Err(writing()),
            Err(error) => {
                // Once it is there again it is news, also if it is the same.
                version.is(None);
                return Err(unread(path, &error, take));
            }
        }
    }
    let config = Config::parse(&text).map_err(|problems| Unread {
        whole: text::problems(&path.display().to_string(), &problems),
        brief: text::first_problem(&problems),
        passing: false,
    })?;
    let bare = config.rules().is_empty() && config.background().is_none();
    if bare && !last {
        return Err(Unread::passing("the file has no rule"));
    }
    Ok(config)
}

/// Why a configuration could not be read.
fn unread(path: &Path, error: &ReadError, take: Take) -> Unread {
    if matches!(error, ReadError::NotFound) {
        return Unread {
            whole: format!(
                "there is no configuration yet. Run `corelane init` in a terminal that is not \
                 elevated. It will be {}",
                path.display()
            ),
            brief: "there is no configuration yet".to_owned(),
            passing: take != Take::Now,
        };
    }
    Unread {
        whole: text::unreadable(path, error),
        brief: error.to_string(),
        passing: matches!(error, ReadError::Io(_)),
    }
}

/// The same for whoever asked for it in this way. A file that was just saved
/// is tried a few times: nobody would ask for it again.
fn load_for(by: By, version: &saved::Version) -> Result<Config, Unread> {
    if matches!(by, By::Save) {
        let load = |take| load(version, take);
        patiently(Duration::from_secs(1), version, load)
    } else {
        load(version, Take::Now)
    }
}

/// How often one version of a file is tried.
const TRIES: u32 = 5;
/// How often a file is tried that is another one again and again.
const MOST_TRIES: u32 = 30;

/// Tries a file that was just saved, with this long in between, unless it
/// works or what is wrong will not pass by itself. `version` is the one tried
/// last: another one has as many tries as the first. If one has not had all of
/// them when it is enough, it is forgotten, so that it is still news.
fn patiently<T>(
    apart: Duration,
    version: &saved::Version,
    mut load: impl FnMut(Take) -> Result<T, Unread>,
) -> Result<T, Unread> {
    let (mut left, mut tried, mut seen) = (MOST_TRIES, 0, None);
    loop {
        left -= 1;
        let last = tried + 1 == TRIES;
        let found = load(if last { Take::Late(seen) } else { Take::Done });
        if !found.as_ref().is_err_and(|why| why.passing) {
            return found;
        }
        let now = version.stamp();
        if last && now == seen {
            return found;
        }
        if left == 0 {
            version.is(None);
            return found;
        }
        tried = if now == seen { tried + 1 } else { 1 };
        seen = now;
        thread::sleep(apart);
    }
}

/// What a thread is sent away to do, so that the window's thread does not
/// wait for it.
#[derive(Clone)]
enum Errand {
    /// Read the configuration and the processor, to start serving.
    Start(By),
    /// Read the configuration, to hand it to whoever serves.
    Reload(By),
    /// Open the configuration in the person's editor.
    Edit,
    /// Make a skin that looks like the one of this name, and open it there.
    NewSkin {
        from: String,
        /// How many times a skin was chosen before.
        chosen: u64,
    },
    /// Open the folder of the skins.
    SkinsFolder,
}

/// What came of an errand.
enum Back {
    Start(Result<(Config, Topology), Unread>, By),
    Reload(Result<Config, Unread>, By),
    /// Something was opened.
    Opened {
        /// The skin that was made for it, if one was, and how many times one
        /// was chosen before.
        made: Option<(String, u64)>,
        /// What to tell the person, if anything.
        told: Option<(Kind, String)>,
    },
}

/// What came of an errand, and whether that was about skins.
type Found = (bool, Back);

impl Errand {
    /// Whether this is about skins. Their folder may lead to somewhere that
    /// does not answer, which must not keep corelane from serving.
    fn is_for_skins(&self) -> bool {
        matches!(self, Self::NewSkin { .. } | Self::SkinsFolder)
    }

    fn run(self, shared: &Shared) -> Back {
        match self {
            Self::Start(by) => {
                let found = load_for(by, &shared.version).and_then(|config| {
                    let topology = topology::detect().map_err(|error| {
                        format!("could not read the processor topology: {error}")
                    })?;
                    Ok((config, topology))
                });
                if found.is_err() {
                    // Nothing will be served, and it is serving that puts
                    // back what a corelane that did not get to stop left
                    // changed.
                    recover(shared);
                }
                Back::Start(found, by)
            }
            Self::Reload(by) => Back::Reload(load_for(by, &shared.version), by),
            Self::Edit => Back::Opened {
                made: None,
                told: edit(),
            },
            Self::NewSkin { from, chosen } => {
                let (made, opened) = skins::make(&from);
                let told = opened.err().map(|why| (Kind::Warning, why));
                let made = made.map(|name| (name, chosen));
                Back::Opened { made, told }
            }
            Self::SkinsFolder => Back::Opened {
                made: None,
                told: skins::open_folder().err().map(|why| (Kind::Warning, why)),
            },
        }
    }
}

/// Puts back what a corelane that did not get to stop left changed, and
/// says in the log what came of it. Serving does that first of all; this
/// is for when there is nothing to serve with, which is no reason to leave
/// programs as that corelane left them.
///
/// This waits for the disk and for Windows: it is not for the window's
/// thread.
fn recover(shared: &Shared) {
    // Only for the words. Without it the programs are put back all the
    // same, and no more is said than that the record was gone through.
    let topology = topology::detect().ok();
    let mut unsaid = false;
    let recovered = run::recover(|report| {
        if let Some(topology) = &topology {
            if let Some(line) = text::report(&report, topology) {
                shared.say(&line);
            }
        } else {
            unsaid = true;
            // This much can be said without knowing the cores.
            if let run::Report::Notice(engine::Notice::Recovered(release)) = &report
                && let Err(error) = &release.outcome
            {
                shared.say(&format!(
                    "a setting of process {} could not be put back: {error}",
                    release.process.pid
                ));
            }
        }
        remain(&report, shared);
    });
    if unsaid {
        shared.say(
            "the record an earlier corelane left of its changes was gone through; the processor \
             could not be read, so what came of each is not said here",
        );
    }
    match recovered {
        // Another corelane has the record, and looks after it.
        Ok(Recovered::Done { left: 0 } | Recovered::InUse) => {}
        Ok(Recovered::Done { left }) => shared.trouble(&left_on_record(left)),
        Err(error) => shared.trouble(&format!(
            "error: what an earlier corelane may have left changed could not be seen to: {error}"
        )),
    }
}

/// Opens the configuration in the person's editor. Returns what to tell
/// the person when that cannot be done.
fn edit() -> Option<(Kind, String)> {
    let path = match config_file() {
        Ok(path) => path,
        Err(why) => return Some((Kind::Warning, format!("{why}."))),
    };
    // Windows Explorer opens a folder of its own choosing when it is given
    // a file that is not there.
    if matches!(config::read_own(&path), Err(ReadError::NotFound)) {
        return Some((
            Kind::Information,
            format!(
                "There is no configuration yet. Run `corelane init` in a terminal that is not \
                 elevated to create one. It will be {}",
                path.display()
            ),
        ));
    }
    let opened = open("The configuration", &path);
    opened.err().map(|why| (Kind::Warning, why))
}

/// Opens a file or a folder of the person's with a program of theirs, or says
/// that it could not be opened and where it is.
fn open(what: &str, path: &Path) -> Result<(), String> {
    unelevated::open(path).map_err(|error| {
        format!(
            "{what} could not be opened: {error}.\n\nIt is {}",
            path.display()
        )
    })
}

/// Has the window LOGS tell of settings that stay changed: those of an earlier
/// run nobody knows any more, and those that a program would not have back.
/// Which program that is stands in the log.
fn remain(report: &run::Report, shared: &Shared) {
    match report {
        run::Report::DamagedJournal(_) => shared.record(
            "the record of an earlier run could not be read; `corelane doctor` says more",
            true,
        ),
        run::Report::Notice(
            engine::Notice::Recovered(release) | engine::Notice::Released { release, .. },
        ) if release.outcome.is_err() => {
            shared.record(
                "settings of a program could not be put back; the log says which",
                true,
            );
        }
        _ => {}
    }
}

/// Serves until told to stop or until it cannot go on, and leaves the
/// status saying which. What went wrong, and how much could not be put
/// back, is said in the log and returned.
fn serve(config: Config, topology: &Topology, inbox: &Inbox, shared: &Shared) -> Served {
    let served = run::serve(config, inbox, |report| {
        if let Some(line) = text::report(&report, topology) {
            shared.say(&line);
        }
        if let Some(status) = model::after(&report) {
            shared.set(status);
        }
        remain(&report, shared);
        match report {
            run::Report::Roster(roster) => {
                shared.bench().enrol(roster);
                shared.poke();
                shared.wake();
            }
            run::Report::Reasserted(results) => {
                let failure = {
                    let mut bench = shared.bench();
                    // Discard any sample taken before this readback.
                    bench.overtake();
                    bench.view.answer(&results)
                };
                shared.bench_wake.notify_one();
                shared.wake();
                if let Some(why) = failure {
                    shared.trouble(&format!("Not confirmed: {why}"));
                }
            }
            run::Report::Ready { .. } => shared.record("corelane is running", false),
            run::Report::Reloaded => shared.record("the configuration was read again", false),
            _ => {}
        }
    });
    for error in &served.errors {
        shared.say(&format!("error: {error}"));
        shared.record(&error.to_string(), true);
    }
    let why = match served.errors.first() {
        None => {
            shared.say("corelane has stopped.");
            "it was told to stop".to_owned()
        }
        Some(error) => error.to_string(),
    };
    if served.left > 0 {
        shared.trouble(&left_on_record(served.left));
    }
    shared.set(Status::Stopped(why));
    served
}

/// What the log says when changes could not be put back.
fn left_on_record(changes: usize) -> String {
    format!(
        "settings that could not be put back and stay on record: {changes}. Start corelane \
         again, or run `corelane reset`, to try again."
    )
}

/// Windows, asked for hotkeys for a window.
struct Windows(HWND);

impl Registrar for Windows {
    fn release(&mut self, press: Press) {
        // SAFETY: the call takes no pointers. Giving back a hotkey that
        // was never had fails and does no harm.
        unsafe { UnregisterHotKey(self.0, press.id()) };
    }

    fn claim(&mut self, press: Press, hotkey: Hotkey) -> bool {
        // Holding the keys down is one press, not many.
        let modifiers = modifiers(hotkey) | MOD_NOREPEAT;
        let key = u32::from(hotkey.key.code());
        // SAFETY: the call takes no pointers.
        unsafe { RegisterHotKey(self.0, press.id(), modifiers, key) != 0 }
    }
}

/// The keys of a hotkey that are held, as Windows counts them.
fn modifiers(hotkey: Hotkey) -> u32 {
    [
        (Modifiers::CTRL, MOD_CONTROL),
        (Modifiers::ALT, MOD_ALT),
        (Modifiers::SHIFT, MOD_SHIFT),
        (Modifiers::WIN, MOD_WIN),
    ]
    .into_iter()
    .filter(|(modifier, _)| hotkey.modifiers.contains(*modifier))
    .fold(0, |held, (_, flag)| held | flag)
}

/// An icon for the notification area.
struct Icon {
    handle: HICON,
    /// Whether it was made here, and is to be destroyed here.
    made: bool,
}

impl Icon {
    /// If Windows cannot make the icon, use its application icon.
    fn new(pixels: &[[u8; 4]], width: u32) -> Self {
        let image = icon::resource(pixels, width);
        let size = i32::try_from(width).unwrap_or(16);
        let length = u32::try_from(image.len()).unwrap_or(0);
        // SAFETY: `image` is valid for `length` bytes, and is an icon
        // image in the format version 3, which the fourth argument says.
        let handle = unsafe {
            CreateIconFromResourceEx(
                image.as_ptr(),
                length,
                1,
                0x0003_0000,
                size,
                size,
                LR_DEFAULTCOLOR,
            )
        };
        if !handle.is_null() {
            return Self { handle, made: true };
        }
        // SAFETY: with no module, the name is that of an icon of Windows'
        // own.
        let handle = unsafe { LoadIconW(null_mut(), IDI_APPLICATION) };
        Self {
            handle,
            made: false,
        }
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        if self.made {
            // SAFETY: the icon was made in `new` and is destroyed once.
            unsafe { DestroyIcon(self.handle) };
        }
    }
}

/// Keep the handle alive until the shell has taken its replacement.
struct Shown {
    status: Status,
    pixels: Vec<[u8; 4]>,
    tip: String,
    icon: Icon,
}

/// Makes a menu of these entries. There is none if Windows will not make it.
fn popup(entries: &[Entry], keys: &Hotkeys) -> Option<HMENU> {
    // SAFETY: the call takes no arguments.
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return None;
    }
    let number = |chosen: Chosen| usize::try_from(chosen.id()).unwrap_or(0);
    for entry in entries {
        let mut inner = None;
        let (flags, id, label) = match entry {
            Entry::Title(title) => (MF_STRING | MF_GRAYED, 0, title.clone()),
            Entry::Separator => (MF_SEPARATOR, 0, String::new()),
            Entry::Item(action) => (
                MF_STRING,
                number(Chosen::Action(*action)),
                model::label(*action, keys),
            ),
            Entry::Choice {
                chosen,
                label,
                worn,
            } => {
                let mark = if *worn { MF_CHECKED } else { 0 };
                (MF_STRING | mark, number(*chosen), label.clone())
            }
            Entry::LargeLetters(large) => {
                let mark = match large {
                    None => MF_GRAYED,
                    Some(true) => MF_CHECKED,
                    Some(false) => 0,
                };
                let action = Action::LargeLetters;
                (
                    MF_STRING | mark,
                    number(Chosen::Action(action)),
                    action.label().to_owned(),
                )
            }
            Entry::More(label, entries) => {
                inner = popup(entries, keys);
                let Some(inner) = inner else {
                    continue;
                };
                (MF_POPUP, inner.expose_provenance(), (*label).to_owned())
            }
        };
        let label = wide(&label);
        // SAFETY: the menu was just made, and the label is text that ends
        // with a zero, which the menu copies. A menu in it belongs to it from
        // here on.
        let added = unsafe { AppendMenuW(menu, flags, id, label.as_ptr()) };
        if let Some(inner) = inner.filter(|_| added == 0) {
            // SAFETY: nobody took this menu, which was made here.
            unsafe { DestroyMenu(inner) };
        }
    }
    Some(menu)
}

/// Shows a menu at a place on the screen and returns what was chosen.
fn choose(window: HWND, entries: &[Entry], keys: &Hotkeys, x: i32, y: i32) -> Option<Chosen> {
    let menu = popup(entries, keys)?;
    // A menu only closes when something else is clicked if its window is
    // in front.
    // SAFETY: the call takes no pointers.
    unsafe { SetForegroundWindow(window) };
    // The choice is the return value: no message is sent for it, so none
    // can be made up by another program.
    // SAFETY: the menu and the window are valid for the call.
    let chosen = unsafe {
        TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            x,
            y,
            window,
            null(),
        )
    };
    // SAFETY: posting takes no pointers. Windows asks for a message after
    // a menu of this kind, or the next one may not close as it should.
    unsafe { PostMessageW(window, WM_NULL, 0, 0) };
    // SAFETY: the menu was made for this and is destroyed once, and those in
    // it with it.
    unsafe { DestroyMenu(menu) };
    u32::try_from(chosen).ok().and_then(Chosen::from_id)
}

/// What the window's thread keeps.
struct App {
    window: HWND,
    shared: Arc<Shared>,
    flyout: flyout::Flyout,
    skins: skins::Skins,
    /// The motion of the bars, for the icon and the core map alike.
    spectrum: RefCell<Spectrum>,
    icon_size: Cell<u32>,
    /// Keeps the icon from moving with every frame of the open core map.
    moves: Cell<Throttle>,
    meter: RefCell<Option<JoinHandle<()>>>,
    /// The message Windows sends to every window when the taskbar was
    /// made anew, and every icon with it is gone.
    taskbar_created: u32,
    /// The means to tell the serving thread what to do, while there is
    /// one.
    remote: RefCell<Option<Remote>>,
    /// The serving thread. It returns how serving ended: what went wrong,
    /// and how much could not be put back.
    serving: RefCell<Option<JoinHandle<Served>>>,
    /// Where a thread on an errand leaves what it found, and where that is
    /// picked up.
    errands: (Sender<Found>, Receiver<Found>),
    /// Whether a thread is away on an errand. One goes at a time, and one
    /// that does not come back is not followed by more.
    away: Cell<bool>,
    /// The same for errands about skins, which go by themselves.
    away_for_skins: Cell<bool>,
    /// Keeps the thread that follows the configuration.
    saves: RefCell<Option<Sender<()>>>,
    /// The hotkeys Windows has given this window. They are had while
    /// corelane serves and given back when it has stopped.
    bound: Cell<Hotkeys>,
    /// Whether the icon is in the notification area.
    placed: Cell<bool>,
    /// Keeps the news that a taskbar was made, which any program can
    /// send, from having the icon put in place again each time.
    remakes: Cell<Throttle>,
    /// The status the icon shows.
    shown: RefCell<Option<Shown>>,
    /// Whether a menu or a message is open. Another menu is not opened
    /// then: Windows shows one at a time.
    busy: Cell<bool>,
    /// Whether serving was stopped for good and the log is closed.
    over: Cell<bool>,
    /// How serving ended when it was stopped for good.
    parting: Cell<Parting>,
}

impl App {
    /// What Windows is told about the icon.
    fn notice(&self, handle: HICON, tip: &str) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: u32::try_from(size_of::<NOTIFYICONDATAW>()).unwrap_or(0),
            hWnd: self.window,
            uID: ICON,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: CALLBACK,
            hIcon: handle,
            szTip: field(tip),
            ..NOTIFYICONDATAW::default()
        }
    }

    /// Puts the icon in the notification area, or finds that it is there.
    /// Returns whether it is.
    fn place(notice: &mut NOTIFYICONDATAW) -> bool {
        // SAFETY: `notice` is valid for the call.
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &raw const *notice) } != 0;
        // An icon that is there already cannot be added, and can be
        // changed: that it was lost was a guess, from a change that
        // failed.
        // SAFETY: `notice` is valid for the call.
        if !added && unsafe { Shell_NotifyIconW(NIM_MODIFY, &raw const *notice) } == 0 {
            return false;
        }
        // Until this is agreed, the taskbar reports clicks in an older
        // way that the window does not act on: an icon that is there and
        // does nothing. So an icon is only in place once it is.
        notice.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        // SAFETY: `notice` is valid for the call.
        unsafe { Shell_NotifyIconW(NIM_SETVERSION, &raw const *notice) != 0 }
    }

    fn scene(&self) -> scene::Scene {
        let status = self.shared.status();
        let open = self.flyout.is_open();
        let (view, live) = {
            let mut bench = self.shared.bench();
            let bars = if open {
                meter::Bars::Moving
            } else {
                meter::Bars::Still
            };
            let asked = bench.seek(self.flyout.names_busiest());
            if bench.follow(bars) || asked {
                self.shared.bench_wake.notify_one();
            }
            (bench.view.clone(), bars == meter::Bars::Moving)
        };
        let now = Instant::now();
        let mut scene = scene::compose(&status, &view, now);
        scene.look = self.skins.look();
        scene.large = self.skins.large();
        scene.flaw = self.skins.flaw();
        self.tell_logs(&mut scene, open);
        self.watch_skin();
        scene.time(SystemTime::now());
        let mut spectrum = self.spectrum.borrow_mut();
        // The bars only move while the core map is open. The rest of the
        // time a game may be running, and the icon changes once a second.
        if live {
            scene.animate(&mut spectrum, view.pulse.as_ref(), now);
        } else {
            spectrum.rest();
        }
        scene
    }

    /// Puts what the window LOGS tells on the map, if that is open and has
    /// the window.
    fn tell_logs(&self, scene: &mut scene::Scene, open: bool) {
        let mut logs = self.shared.logs();
        if open && self.flyout.shows_logs() {
            logs.see();
            let now = logfile::stamp();
            let told = |entry: &crate::logs::Entry| {
                let when = entry.when(&now).to_owned();
                (when, entry.text.clone(), entry.trouble)
            };
            scene.logs = logs.entries().map(told).collect();
        }
        scene.unseen = logs.unseen();
    }

    /// Draws the next frame of the moving bars, if its time has come.
    fn frame(&self) {
        let now = Instant::now();
        if self.over.get() {
            return;
        }
        self.watch_skin();
        if !self.spectrum.borrow().due(now) {
            return;
        }
        if self.placed.get() && !self.flyout.is_over_game() && self.moves.get().due(now) {
            self.show();
        } else {
            // Behind a game, once a second will do for the icon. Putting a
            // lost icon back is left to its own timer.
            self.flyout.refresh(&self.scene());
        }
    }

    /// What to paint on the icon, or nothing if it can stay as it is for now.
    fn picture(&self, scene: &scene::Scene, tip: &str) -> Option<Vec<[u8; 4]>> {
        let mut shown = self.shown.borrow_mut();
        let shown = shown.as_mut().filter(|_| self.placed.get());
        // That corelane was stopped is never put off: it may be the last
        // thing there is to say.
        if shown.as_ref().is_some_and(|s| s.status == scene.status) {
            // Nobody sees the icon behind a game that fills the screen. It is
            // brought up to date after that.
            if self.icon_is_covered() {
                // SAFETY: the call takes no pointers.
                unsafe { SetTimer(self.window, MOVE, COVERED_AFTER, None) };
                return None;
            }
            let mut moves = self.moves.get();
            let due = moves.admit(Instant::now());
            self.moves.set(moves);
            if !due {
                // The next frame that is due draws it, if there are frames.
                if self.flyout.is_open() && !self.flyout.is_over_game() {
                    return None;
                }
                // SAFETY: the call takes no pointers.
                unsafe { SetTimer(self.window, MOVE, MOVE_AFTER, None) };
                return None;
            }
        }
        let pixels = icon::pixels(
            &icon::picture(scene),
            self.icon_size.get(),
            &scene.appearance.icon(&scene.look),
        );
        if let Some(shown) = shown.filter(|s| s.pixels == pixels && s.tip == tip) {
            shown.status = scene.status.clone();
            return None;
        }
        Some(pixels)
    }

    /// Hand over a changed icon before taking any waiting notification.
    fn show(&self) {
        let scene = self.scene();
        self.flyout.refresh(&scene);
        if !self.placed.get() {
            // SAFETY: the call takes no pointers.
            let metric = unsafe { GetSystemMetrics(SM_CXSMICON) };
            self.icon_size.set(
                u32::try_from(metric)
                    .ok()
                    .filter(|n| (1..=1024).contains(n))
                    .unwrap_or(16),
            );
        }
        let tip = scene::tooltip(&scene);
        if let Some(pixels) = self.picture(&scene, &tip) {
            let icon = Icon::new(&pixels, self.icon_size.get());
            let mut notice = self.notice(icon.handle, &tip);
            let ok = if self.placed.get() {
                // SAFETY: notice and its icon are alive throughout the call.
                unsafe { Shell_NotifyIconW(NIM_MODIFY, &raw const notice) != 0 }
            } else {
                Self::place(&mut notice)
            };
            if !ok {
                self.lost();
                return;
            }
            if !self.placed.replace(true) {
                // SAFETY: the call takes no pointers.
                unsafe { KillTimer(self.window, RETRY) };
            }
            let old = self.shown.replace(Some(Shown {
                status: scene.status,
                pixels,
                tip,
                icon,
            }));
            drop(old);
        }
        loop {
            let Some(step) = self.shared.board().step() else {
                return;
            };
            let Some(mut notice) = self
                .shown
                .borrow()
                .as_ref()
                .map(|s| self.notice(s.icon.handle, &s.tip))
            else {
                return;
            };
            // Any change without this flag has Windows stop showing the tip.
            notice.uFlags = NIF_INFO | NIF_SHOWTIP;
            match &step {
                // A notification with nothing in it takes back the one
                // that waits to be shown.
                Step::Withdraw => {}
                Step::Tell(news) => {
                    let (title, text) = match news {
                        Notice::Stopped(why) => (format!("{BRAND} is not running"), why),
                        Notice::Note(text) => (BRAND.to_owned(), text),
                    };
                    notice.szInfoTitle = field(&title);
                    notice.szInfo = field(text);
                    notice.dwInfoFlags = NIIF_WARNING;
                }
            }
            // SAFETY: the notification fields are valid for the call.
            if unsafe { Shell_NotifyIconW(NIM_MODIFY, &raw const notice) } == 0 {
                self.shared.board().failed(&step);
                self.lost();
                return;
            }
        }
    }

    /// The icon may no longer be in the notification area, and what it
    /// was to say may not have been said: see to both when that can be
    /// done.
    fn lost(&self) {
        self.placed.set(false);
        // What it showed is not what is there now.
        drop(self.shown.take());
        self.shared.board().unsent();
        // SAFETY: the call takes no pointers.
        unsafe { SetTimer(self.window, RETRY, RETRY_EVERY, None) };
    }

    fn remove_icon(&self) {
        if self.placed.replace(false) {
            let notice = self.notice(null_mut(), "");
            // SAFETY: `notice` is valid for the call.
            unsafe { Shell_NotifyIconW(NIM_DELETE, &raw const notice) };
        }
    }

    /// Shows a message, and keeps the menu from opening behind it.
    fn tell(&self, kind: Kind, text: &str) {
        let before = self.busy.replace(true);
        message(kind, text);
        self.busy.set(before);
    }

    /// Says that something asked for could not be done, where whoever
    /// asked will see it.
    fn complain(&self, by: By, text: &str) {
        match by {
            By::Menu => self.tell(Kind::Warning, text),
            By::Key => {
                self.shared.say(text);
                self.notify(text);
            }
            // This is about corelane not getting to it, not about the file.
            // Whoever follows the file tells of it again in a moment.
            By::Save => {
                self.shared.say(text);
                self.shared.again.store(true, Ordering::Release);
            }
        }
    }

    /// Shows a notification that is not about corelane having stopped. It
    /// goes the way that one goes, so that neither is taken for the other.
    fn notify(&self, text: &str) {
        self.shared.board().note(text.to_owned());
        self.show();
    }

    /// Opens the menu and does what is chosen from it.
    fn menu(&self, x: i32, y: i32) {
        if self.busy.replace(true) {
            return;
        }
        let status = self.shared.status();
        let skins = self.skins.all();
        let entries = model::menu(&status, &skins, &self.skins.choice(), self.skins.size());
        let chosen = choose(self.window, &entries, &self.bound.get(), x, y);
        self.busy.set(false);
        match chosen {
            Some(Chosen::Action(action)) => self.act(action, &status, By::Menu),
            Some(Chosen::Skin(at)) => {
                if let Some(skin) = skins.into_iter().nth(at) {
                    self.wear(skin);
                }
            }
            Some(Chosen::View(_)) | None => {}
        }
    }

    /// Does what a hotkey is for, if that is anything just now.
    fn pressed(&self, id: i32) {
        let status = self.shared.status();
        // Only a hotkey this window has: the message says no more than a
        // number, and anything can send a number.
        let action = Press::from_id(id)
            .filter(|press| press.key(&self.bound.get()).is_some())
            .and_then(|press| press.action(&status));
        if let Some(action) = action {
            self.act(action, &status, By::Key);
        }
    }

    fn act(&self, action: Action, status: &Status, by: By) {
        match action {
            Action::Pause => {
                self.ask(by, Remote::pause);
            }
            Action::Resume => {
                self.ask(by, Remote::resume);
            }
            // Not by what the menu was opened with: a saved configuration may
            // have started it since. Whoever serves then is not to be waited
            // for, because nobody has told it to stop.
            Action::Start if !matches!(self.shared.status(), Status::Stopped(_)) => {}
            Action::Start => self.send(Errand::Start(By::Menu)),
            Action::Reload => {
                self.send(Errand::Reload(by));
                self.reload_skin(by);
            }
            Action::Why => {
                if let Status::Stopped(why) = status {
                    let why = model::brief(why, MOST_LINES);
                    self.tell(Kind::Warning, &format!("corelane is not running: {why}"));
                }
            }
            Action::Edit => self.send(Errand::Edit),
            Action::LargeLetters => self.resize_letters(),
            Action::NewSkin => self.send(Errand::NewSkin {
                from: self.skins.choice().id().to_owned(),
                chosen: self.skins.chosen(),
            }),
            Action::SkinsFolder => self.send(Errand::SkinsFolder),
            Action::Activity => self.activity(),
            Action::Exit => self.leave(LEAVING),
        }
    }

    /// Asks the serving thread for something, and returns whether it took
    /// the request. That it was done shows in the icon and in the log;
    /// only that it could not be asked is said here.
    fn ask(&self, by: By, request: impl FnOnce(&Remote) -> bool) -> bool {
        let taken = self.remote.borrow().as_ref().is_some_and(request);
        if !taken {
            self.complain(
                by,
                "corelane could not take that just now. Try again in a moment.",
            );
        }
        taken
    }

    /// Looks at what the other threads have left since this was last
    /// done, if anything: what errands found is taken, and a status that
    /// changed is taken in. See [`Shared::wake`].
    fn look(&self) {
        if self.over.get() || !self.shared.news.swap(false, Ordering::AcqRel) {
            return;
        }
        self.back();
        self.skins_back();
        self.read_saved();
        self.changed();
    }

    /// Deals with the news that a taskbar was made.
    ///
    /// The first time, and again once [`REMAKE_APART`] has passed, the icon
    /// is put in place anew at once. In between it is taken for lost
    /// instead. That asks nothing of the taskbar: the timer puts the icon
    /// in place when it comes round, once for however many times the news
    /// came. Windows does not say it that often; a program that does gets
    /// little for it.
    fn taskbar_made(&self) {
        let mut remakes = self.remakes.get();
        let at_once = remakes.admit(Instant::now());
        self.remakes.set(remakes);
        if at_once {
            // Usually the icon went with the old taskbar. Windows also
            // says this when the taskbar only changed, and another
            // program may say it for no reason; then the icon is still
            // there and could not be put in place a second time.
            self.placed.set(true);
            self.remove_icon();
            // What the old taskbar was handed and did not show went
            // with it.
            self.shared.board().unsent();
            self.show();
        } else {
            self.lost();
        }
    }

    /// Takes in that the status changed: the hotkeys go back to Windows
    /// if nothing is served any more, and the icon shows what is so now.
    fn changed(&self) {
        let status = self.shared.status();
        let bound = model::held_in(&status, self.bound.get(), &mut Windows(self.window));
        self.bound.set(bound);
        self.show();
    }

    /// Asks Windows for the hotkeys a configuration names, in place of
    /// those it has given so far. One that another program has is left
    /// out, and said in the log.
    ///
    /// This is for a configuration that is about to be served or is being
    /// served: the hotkeys are had from the start of serving until
    /// [`App::changed`] finds that it stopped.
    fn bind(&self, asked: Hotkeys) {
        let (bound, refused) = model::rebind(&asked, &mut Windows(self.window));
        self.bound.set(bound);
        for hotkey in refused {
            self.shared.trouble(&format!(
                "the hotkey {hotkey} could not be had; another program may have it"
            ));
        }
    }

    fn away(&self, for_skins: bool) -> &Cell<bool> {
        if for_skins {
            &self.away_for_skins
        } else {
            &self.away
        }
    }

    /// Sends a thread on an errand. What it finds is left for
    /// [`App::back`], and the window's thread is woken to take it.
    fn send(&self, errand: Errand) {
        let by = match errand {
            Errand::Start(by) | Errand::Reload(by) => by,
            _ => By::Menu,
        };
        let for_skins = errand.is_for_skins();
        if self.away(for_skins).replace(true) {
            self.complain(
                by,
                "corelane is still at work on what you asked for before. Try again in a moment.",
            );
            return;
        }
        // Only now that the errand is under way: a start that was turned
        // down must leave the status as it was.
        let start = matches!(errand, Errand::Start(_));
        if start {
            self.shared.set(Status::Starting);
        }
        let found = self.errands.0.clone();
        let shared = Arc::clone(&self.shared);
        let sent = thread::Builder::new()
            .name("corelane-errand".to_owned())
            .spawn(move || {
                // If nobody waits for it any more, there is nobody to tell.
                let _ = found.send((for_skins, errand.run(&shared)));
                shared.wake();
            });
        if let Err(error) = sent {
            self.away(for_skins).set(false);
            let why = format!("could not start a thread: {error}");
            if start {
                // Nobody has read the configuration, so it is still news.
                // Whoever follows it tells of it, once.
                if !matches!(by, By::Save) {
                    self.shared.version.is(None);
                }
                self.not_started(why.into(), by);
            } else {
                self.complain(by, &format!("{why}."));
            }
        }
    }

    /// Takes what the threads that were away have found.
    fn back(&self) {
        while let Ok((for_skins, found)) = self.errands.1.try_recv() {
            self.away(for_skins).set(false);
            match found {
                Back::Start(Ok((config, topology)), _) => {
                    self.bind(*config.hotkeys());
                    self.serve(config, topology);
                }
                Back::Start(Err(why), by) => self.not_started(why, by),
                Back::Reload(Ok(config), by) => {
                    let hotkeys = *config.hotkeys();
                    let rules = Arc::new(config.clone());
                    // The hotkeys go with the configuration that is in
                    // use: not with one that was turned down.
                    if self.ask(by, |remote| remote.reload(config)) {
                        self.bind(hotkeys);
                        self.shared.bench().rules = Some(rules);
                    }
                }
                Back::Reload(Err(Unread { whole, brief, .. }), by) => {
                    self.shared
                        .say(&format!("the configuration was not read again: {whole}"));
                    let brief = format!("configuration not read: {brief}");
                    self.shared.record(&brief, true);
                    let lines = match by {
                        By::Menu => MOST_LINES,
                        By::Key | By::Save => 2,
                    };
                    let text = format!(
                        "The configuration was not read again, and the one in use stays in \
                         use.\n\n{}",
                        model::brief(&whole, lines)
                    );
                    match by {
                        By::Menu | By::Key => self.complain(by, &text),
                        // The open map tells it with the lamp of its key LOGS.
                        By::Save if self.flyout.is_open() => {}
                        By::Save => self.notify(&text),
                    }
                }
                Back::Opened { made, told } => {
                    // Unless another one was chosen while it was made.
                    if let Some((name, _)) = made.filter(|(_, n)| *n == self.skins.chosen()) {
                        self.wear(Choice::Own(name));
                    }
                    if let Some((kind, text)) = told {
                        self.tell(kind, &text);
                    }
                }
            }
        }
    }

    fn not_started(&self, why: Unread, by: By) {
        let Unread { whole, brief, .. } = why;
        self.shared.say(&format!("not started: {whole}"));
        self.shared.record(&format!("not started: {brief}"), true);
        self.shared.set(Status::Stopped(whole));
        if matches!(by, By::Save) && self.flyout.is_open() {
            // Whoever is at work on the file has the reason on the map.
            self.shared.board().hush();
        }
    }

    /// Starts the thread that serves.
    fn serve(&self, config: Config, topology: Topology) {
        // Whoever served before has ended, or is about to: it says that it
        // stopped as the last thing it does, and Start is only offered
        // once it has.
        if let Some(thread) = self.serving.borrow_mut().take() {
            let _ = thread.join();
        }
        let map = corelane_core::meter::CoreMap::of(&topology);
        {
            let mut bench = self.shared.bench();
            bench.view.reset_requests();
            bench.map = map;
            bench.rules = Some(Arc::new(config.clone()));
            bench.roster = corelane_core::engine::Roster::default();
            bench.reset = true;
        }
        let inbox = Inbox::new();
        let remote = inbox.remote();
        let shared = Arc::clone(&self.shared);
        let thread = thread::Builder::new()
            .name("corelane-serve".to_owned())
            .spawn(move || serve(config, &topology, &inbox, &shared));
        match thread {
            Ok(thread) => {
                *self.remote.borrow_mut() = Some(remote);
                *self.serving.borrow_mut() = Some(thread);
            }
            Err(error) => {
                let why = format!("could not start a thread: {error}");
                self.not_started(why.into(), By::Menu);
            }
        }
    }

    /// Shows the last lines of the log.
    fn activity(&self) {
        let folder = self.shared.data.path();
        match logfile::tail(folder, RECENT) {
            Ok(lines) if lines.is_empty() => {
                self.tell(Kind::Information, "Nothing is in the log yet.");
            }
            Ok(lines) => self.tell(
                Kind::Information,
                &format!(
                    "{}\n\n{}",
                    lines.join("\n"),
                    model::reading_the_log(&logfile::path_in(folder))
                ),
            ),
            Err(error) => self.tell(
                Kind::Warning,
                &format!("The log could not be read: {error}"),
            ),
        }
    }

    /// Stops serving, which puts everything back, takes the icon away and
    /// closes the log. Waits for the serving thread, but no longer than
    /// `patience`; how that went is kept in `parting`.
    fn shut_down(&self, patience: Duration) {
        if self.over.replace(true) {
            return;
        }
        self.flyout.destroy();
        self.saves.replace(None);
        self.shared.bench().mode = meter::Mode::Stop;
        self.shared.bench_wake.notify_one();
        let remote = self.remote.borrow_mut().take();
        let mut parting = match remote {
            Some(remote) if !remote.stop_and_wait(patience) => Parting::Unfinished,
            Some(_) | None => Parting::Ended,
        };
        if parting == Parting::Ended {
            // It has a last line to say, and says it at once. What it
            // comes back with says whether everything was put back.
            if let Some(thread) = self.serving.borrow_mut().take() {
                let all_back = thread.join().is_ok_and(|served| {
                    served.left == 0
                        && !served
                            .errors
                            .iter()
                            .any(|error| matches!(error, RunError::PutBack(_)))
                });
                parting = Parting::ended(all_back);
            }
        }
        if let Some(thread) = self.meter.take() {
            let _ = thread.join();
        }
        self.parting.set(parting);
        if let Some(words) = parting.last_words() {
            self.shared.say(words);
        }
        self.remove_icon();
        // The hotkeys are given back: there is nothing left for them to do.
        self.bind(Hotkeys::default());
        // Nothing is shown from here on, and the window may be gone before
        // a thread that did not stop finds out.
        self.shared.window.store(null_mut(), Ordering::Relaxed);
        self.shared.say("corelane-tray has left.");
        self.shared.finish();
    }

    /// Leaves: serving is stopped and given `patience` to put everything
    /// back, and then the window goes, and with it the program.
    fn leave(&self, patience: Duration) {
        self.shut_down(patience);
        // SAFETY: the window is this thread's own.
        unsafe { DestroyWindow(self.window) };
    }

    /// Deals with a message to the window. `None` leaves it to Windows.
    fn handle(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        // Once everything is put back and the log is closed, all that is
        // left to do is to go.
        if self.over.get() && message != WM_DESTROY {
            return None;
        }
        match message {
            CALLBACK => {
                // What was done to the icon is in the lower half of one
                // number, and where on the screen in the halves of the
                // other.
                let [low, high, ..] = lparam.to_le_bytes();
                let event = u32::from(u16::from_le_bytes([low, high]));
                if matches!(event, WM_CONTEXTMENU | NIN_SELECT) || event == NIN_SELECT | NINF_KEY {
                    let (x, y) = pointer(wparam.cast_signed());
                    if event == WM_CONTEXTMENU {
                        self.menu(x, y);
                    } else {
                        self.toggle_map(x, y, event == NIN_SELECT | NINF_KEY);
                    }
                }
                Some(0)
            }
            NEWS => {
                self.look();
                Some(0)
            }
            WM_HOTKEY => {
                // Which hotkey it was is all that is taken from it.
                self.pressed(i32::try_from(wparam).unwrap_or(0));
                Some(0)
            }
            WM_TIMER if wparam == RETRY => {
                // While a menu or a message is open, Windows takes the
                // messages from the queue itself, and the look `run`
                // takes after each of them is not taken. The timer comes
                // round then too.
                self.look();
                self.show();
                Some(0)
            }
            WM_TIMER if wparam == MOVE => {
                // SAFETY: the call takes no pointers.
                unsafe { KillTimer(self.window, MOVE) };
                self.show();
                Some(0)
            }
            WM_CLOSE => {
                self.leave(LEAVING);
                Some(0)
            }
            // Signing out and shutting down are never held up.
            WM_QUERYENDSESSION => Some(1),
            WM_ENDSESSION => {
                // With nothing here the session is not ending after all,
                // and corelane stays.
                if wparam != 0 {
                    // As a rule Windows ends the program soon after this
                    // returns, but not always: the same is sent to have a
                    // program close while its files are replaced, and a
                    // shutdown can be called off after it. So the program
                    // goes by itself once serving is stopped and the log
                    // closed, which takes no time worth the name on top
                    // of those. Staying would leave it behind with no
                    // icon, deaf to everything, its files in use, and
                    // nothing to keep a second corelane from starting
                    // beside it.
                    self.leave(ENDING);
                }
                Some(0)
            }
            WM_DESTROY => {
                // SAFETY: the call takes no pointers.
                unsafe { PostQuitMessage(0) };
                Some(0)
            }
            message if message == self.taskbar_created => {
                self.taskbar_made();
                Some(0)
            }
            _ => None,
        }
    }
}

/// The window's procedure: finds the [`App`] of the window and lets it
/// deal with the message.
unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the call takes no pointers.
    let kept = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) };
    let app = std::ptr::with_exposed_provenance::<App>(kept.cast_unsigned());
    // SAFETY: what is kept with the window is null or the pointer `run`
    // put there, to an `App` that lives until after the window is gone and
    // that only this thread refers to, and never mutably.
    let handled = unsafe { app.as_ref() }.and_then(|app| app.handle(message, wparam, lparam));
    match handled {
        Some(result) => result,
        // SAFETY: the arguments are those Windows gave.
        None => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// Makes the window that is never shown. It is an ordinary window all the
/// same, not one for messages only: those are not told when a taskbar is
/// made or when the person signs out.
fn window() -> Option<HWND> {
    let class = wide(CLASS);
    // SAFETY: with no name, the module is the program itself.
    let module = unsafe { GetModuleHandleW(null()) };
    let registration = WNDCLASSEXW {
        cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap_or(0),
        lpfnWndProc: Some(procedure),
        hInstance: module,
        lpszClassName: class.as_ptr(),
        ..WNDCLASSEXW::default()
    };
    // SAFETY: `registration` is valid for the call, and the name it points
    // to outlives it.
    if unsafe { RegisterClassExW(&raw const registration) } == 0 {
        return None;
    }
    let title = wide(install::TRAY_WINDOW_TITLE);
    // SAFETY: the class was just registered, and both texts end with a
    // zero and outlive the call.
    let window = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            module,
            null(),
        )
    };
    (!window.is_null()).then_some(window)
}

/// Why corelane does not start in the notification area.
enum NoStart {
    /// Something else has the log: another corelane in the notification
    /// area, or one that is being installed or removed.
    Taken,
    /// What to tell the person.
    Failed(String),
}

/// Opens the log in the data directory.
fn open_log() -> Result<(Arc<DataDir>, Lines), NoStart> {
    let failed = |why: String| NoStart::Failed(format!("corelane cannot start: {why}"));
    let data = DataDir::open().map_err(|error| failed(error.to_string()))?;
    let data = Arc::new(data);
    let log = LogFile::open(data.path()).map_err(|error| {
        if error.kind() == io::ErrorKind::ResourceBusy {
            NoStart::Taken
        } else {
            failed(format!("its log could not be opened: {error}"))
        }
    })?;
    let held = HeldLog {
        log,
        _data: Arc::clone(&data),
    };
    let lines = Lines::to_log(held)
        .map_err(|error| failed(format!("a thread could not be started: {error}")))?;
    Ok((data, lines))
}

/// Whether a corelane with a window of its own is in the notification
/// area.
fn another_is_there() -> bool {
    let class = wide(CLASS);
    let title = wide(install::TRAY_WINDOW_TITLE);
    // SAFETY: both texts end with a zero and outlive the call.
    let window = unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) };
    !window.is_null()
}

/// Hands on a message that was just read to the window it is for.
fn dispatch(message: &MSG) {
    #[cfg(feature = "demo")]
    if demo::panel::takes(message) {
        return;
    }
    // SAFETY: the message is valid for the call.
    unsafe { DispatchMessageW(message) };
}

/// Runs corelane in the notification area until the person leaves it or
/// signs out. Returns failure when it could not start, and when it left
/// without having seen everything put back.
#[must_use]
pub fn run() -> ExitCode {
    let (data, log) = match open_log() {
        Ok(opened) => opened,
        Err(NoStart::Failed(why)) => {
            message(Kind::Error, &why);
            return ExitCode::FAILURE;
        }
        Err(NoStart::Taken) => {
            // Said only when there is a corelane to point at. While
            // corelane is being installed or removed there is none, and
            // this one, which Windows may have started at sign-in with
            // nobody waiting for it, leaves without a word: a message
            // would keep it running until someone closed it.
            if another_is_there() {
                message(
                    Kind::Information,
                    "corelane is already in the notification area, perhaps for someone else \
                     who is signed in to this computer.",
                );
            }
            return ExitCode::FAILURE;
        }
    };
    let shared = Arc::new(Shared {
        board: Mutex::new(Board::new()),
        bench: Mutex::default(),
        bench_wake: Condvar::new(),
        log: Mutex::new(Some(log)),
        logs: Mutex::default(),
        version: saved::Version::default(),
        saved: AtomicBool::new(false),
        again: AtomicBool::new(false),
        window: AtomicPtr::new(null_mut()),
        news: AtomicBool::new(false),
        data,
    });
    shared.say(&format!("{} is in the notification area.", model::name()));

    let Some(window) = window() else {
        shared.say("error: the window could not be made");
        shared.finish();
        message(
            Kind::Error,
            "corelane cannot start: Windows would not make a window for it.",
        );
        return ExitCode::FAILURE;
    };
    let taskbar_created = wide("TaskbarCreated");
    // SAFETY: the name ends with a zero and outlives the call.
    let taskbar_created = unsafe { RegisterWindowMessageW(taskbar_created.as_ptr()) };
    // The taskbar belongs to a program without administrator rights, whose
    // messages Windows keeps from a window that has them. This one carries
    // nothing and only has the icon put back.
    // SAFETY: the window is valid, and no details are asked for.
    unsafe { ChangeWindowMessageFilterEx(window, taskbar_created, MSGFLT_ALLOW, null_mut()) };

    let app = Box::into_raw(Box::new(App {
        window,
        shared: Arc::clone(&shared),
        flyout: flyout::Flyout::remembered(shared.data.path(), |what| shared.trouble(what)),
        skins: skins::Skins::remembered(shared.data.path()),
        spectrum: RefCell::default(),
        icon_size: Cell::new(16),
        moves: Cell::new(Throttle::new(ICON_APART)),
        meter: RefCell::new(meter::start(&shared)),
        taskbar_created,
        remote: RefCell::new(None),
        serving: RefCell::new(None),
        errands: channel(),
        away: Cell::new(false),
        away_for_skins: Cell::new(false),
        saves: RefCell::new(None),
        bound: Cell::new(Hotkeys::default()),
        placed: Cell::new(false),
        remakes: Cell::new(Throttle::new(REMAKE_APART)),
        shown: RefCell::new(None),
        busy: Cell::new(false),
        over: Cell::new(false),
        parting: Cell::new(Parting::Ended),
    }));
    // SAFETY: the call takes no pointers; what is kept is read back in
    // `procedure`.
    unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, app.expose_provenance().cast_signed()) };
    shared.window.store(window, Ordering::Relaxed);
    {
        // SAFETY: the pointer was just made from a box, and nothing refers
        // to what it points to mutably.
        let app = unsafe { &*app };
        app.show();
        app.skins.read_first(&app.shared);
        app.saves.replace(saved::follow(&app.shared));
        app.send(Errand::Start(By::Menu));
        #[cfg(feature = "demo")]
        demo::panel::open(app);
    }

    let mut message = MSG::default();
    // Zero is the request to leave, and less than zero an error.
    // SAFETY: `message` is valid for a write.
    while unsafe { GetMessageW(&raw mut message, null_mut(), 0, 0) } > 0 {
        dispatch(&message);
        // Whatever the message was, what another thread left is taken
        // now, also when the message that was to say so could not be
        // posted.
        // SAFETY: the pointer came from a box that is not let go of before
        // the end of this function, and nothing refers to what it points
        // to mutably.
        unsafe { &*app }.look();
    }

    let parting = {
        // SAFETY: as above.
        let app = unsafe { &*app };
        app.shut_down(LEAVING);
        app.parting.get()
    };
    // SAFETY: the call takes no pointers.
    if unsafe { IsWindow(window) } != 0 {
        // SAFETY: the call takes no pointers; from here on the window's
        // procedure finds nothing kept with the window.
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, 0) };
        // SAFETY: the window is this thread's own.
        unsafe { DestroyWindow(window) };
    }
    // SAFETY: the pointer came from a box, the window that knew it is gone
    // or has forgotten it, and it is not used after this.
    drop(unsafe { Box::from_raw(app) });
    // When this returns the program ends, and a serving thread that has
    // not stopped ends with it, wherever it is. That is not a program that
    // did what it was for.
    if parting.is_failure() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The version of a file with this size.
    fn stamp(size: u64) -> Stamp {
        Stamp {
            written: SystemTime::UNIX_EPOCH,
            size,
        }
    }

    /// Tries a file that fails like this until it `works_at` some try, and
    /// has these versions, the last one from then on. Returns how it was to
    /// be taken each time, and whether it was.
    fn tried(passing: bool, works_at: usize, versions: &[u64]) -> (Vec<Take>, bool) {
        let (takes, works, _) = tried_last(passing, works_at, versions);
        (takes, works)
    }

    /// The same with the version that counts as read afterwards.
    fn tried_last(
        passing: bool,
        works_at: usize,
        versions: &[u64],
    ) -> (Vec<Take>, bool, Option<Stamp>) {
        let mut takes = Vec::new();
        let version = saved::Version::default();
        let found = patiently(Duration::ZERO, &version, |take| {
            version.is(Some(stamp(versions[takes.len().min(versions.len() - 1)])));
            takes.push(take);
            let why = Unread {
                passing,
                ..String::from("why").into()
            };
            if takes.len() == works_at {
                Ok(())
            } else {
                Err(why)
            }
        });
        let works = found.is_ok();
        (takes, works, version.stamp())
    }

    #[test]
    fn what_may_pass_is_tried_again_and_a_mistake_is_not() {
        let all = |works_at| {
            let (takes, works) = tried(true, works_at, &[1]);
            (takes.len(), works)
        };
        assert_eq!(all(1), (1, true));
        assert_eq!(all(3), (3, true));
        assert_eq!(all(9), (5, false));
        assert_eq!(tried(false, 3, &[1]).0, [Take::Done]);
        // Only the last time it is taken as it is.
        let (takes, _) = tried(true, 9, &[1]);
        assert_eq!(takes[..4], [Take::Done; 4]);
        assert_eq!(takes[4], Take::Late(Some(stamp(1))));
    }

    #[test]
    fn another_version_has_as_many_tries_as_the_first() {
        // It changed right before it would have been taken as it is.
        let (takes, _) = tried(true, 99, &[1, 1, 1, 1, 2]);
        assert_eq!(takes.len(), 9);
        assert_eq!(takes[4], Take::Late(Some(stamp(1))));
        assert_eq!(takes[5..8], [Take::Done; 3]);
        assert_eq!(takes[8], Take::Late(Some(stamp(2))));
        // One that never stops does not keep others waiting for ever.
        let versions: Vec<_> = (0..99).collect();
        let (takes, works) = tried(true, 99, &versions);
        assert_eq!(takes.len(), 30);
        assert!(!works && takes.iter().all(|take| *take == Take::Done));
        // The last one has not had its tries, and is not done with. One that
        // had them all is.
        let versions: Vec<_> = (0..29).collect();
        assert_eq!(tried_last(true, 99, &versions).2, None);
        assert_eq!(tried_last(true, 99, &[1]).2, Some(stamp(1)));
    }

    #[test]
    fn a_saved_file_without_a_rule_is_only_taken_if_it_stays_like_that() {
        let folder = corelane_test_support::TempDir::new("load");
        let path = folder.path().join("config.toml");
        std::fs::write(&path, "schema = 1").unwrap();
        let version = saved::Version::default();
        let load = |take| load_from(&path, &version, take).map_err(|why| why.passing);
        assert!(load(Take::Done).unwrap_err());
        let first = version.stamp();
        assert!(first.is_some());
        assert!(load(Take::Late(first)).is_ok());
        assert!(load(Take::Now).is_ok());
        // Another one by the time the first would have been taken.
        std::fs::write(&path, "schema = 1 ").unwrap();
        assert!(load(Take::Late(first)).unwrap_err());
        assert_ne!(version.stamp(), first);
        std::fs::remove_file(&path).unwrap();
        assert!(load(Take::Done).unwrap_err());
        assert!(!load(Take::Now).unwrap_err());
        assert_eq!(version.stamp(), None);
    }
}
