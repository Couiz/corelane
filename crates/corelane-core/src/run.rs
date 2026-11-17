//! Running the engine on this machine: telling it what Windows reports,
//! until it is asked to stop.
//!
//! [`serve`] puts the pieces together. It opens the data directory and the
//! journal in it, starts listening for process starts and exits, and hands
//! what it hears to an [`Engine`], with what Windows says about each
//! process. When it returns, everything the engine changed has been put
//! back.
//!
//! Reports of starts and exits are a hint, not a record: Windows may drop
//! them. So the engine is not left to them alone. Every process is gone
//! over when serving starts, whenever reports are known to have been lost,
//! and now and then regardless.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::Duration;
use std::{fmt, io, thread};

use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows_sys::core::BOOL;

use crate::apply::Applier;
use crate::config::{Config, PatternError};
use crate::datadir::{DataDir, DataDirError};
use crate::engine::{Engine, Facts, Host, Notice, Setup};
use crate::journal::{FormatError, Journal, JournalError};
use crate::process::{ProcessError, System, session_of};
use crate::topology::{self, DetectError};
use crate::watch::{ProcessEvent, Subject, WatchError, Watcher};

/// How long the engine goes without looking at every process when nothing
/// suggests it should. Reports that Windows itself dropped leave no trace,
/// and this is what bounds how long one stays missed.
const LOOK_AGAIN: Duration = Duration::from_secs(30);

/// Most reports and requests that wait to be dealt with.
const QUEUE: usize = 4096;

/// How long the closing of the console waits for everything to be put
/// back. Windows ends the process a few seconds after it asks.
const CLOSING: Duration = Duration::from_secs(4);

/// What reaches the engine while it serves.
enum Input {
    /// A process started or exited.
    Event(ProcessEvent),
    /// Someone asked for a stop; this only wakes the engine up to see it.
    Stop,
}

/// Whether serving has ended, for those who wait for it.
#[derive(Default)]
struct Ended {
    ended: Mutex<bool>,
    changed: Condvar,
}

/// Where the engine is told things while it serves.
pub struct Inbox {
    sender: SyncSender<Input>,
    receiver: Receiver<Input>,
    stop: Arc<AtomicBool>,
    ended: Arc<Ended>,
}

impl Inbox {
    /// An inbox with nothing in it.
    #[must_use]
    pub fn new() -> Self {
        let (sender, receiver) = sync_channel(QUEUE);
        Self {
            sender,
            receiver,
            stop: Arc::default(),
            ended: Arc::default(),
        }
    }

    /// The means to make whoever serves from this inbox stop.
    #[must_use]
    pub fn stopper(&self) -> Stopper {
        Stopper {
            wake: self.sender.clone(),
            stop: Arc::clone(&self.stop),
            ended: Arc::clone(&self.ended),
        }
    }
}

impl Default for Inbox {
    fn default() -> Self {
        Self::new()
    }
}

/// Asks the engine to stop serving. Any number of these can exist, on any
/// thread.
#[derive(Clone)]
pub struct Stopper {
    wake: SyncSender<Input>,
    stop: Arc<AtomicBool>,
    ended: Arc<Ended>,
}

impl Stopper {
    /// Asks for a stop and returns at once. The engine puts everything
    /// back and [`serve`] returns.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        // Only to wake it. If the queue is full it is awake already, and
        // if nobody serves there is nobody to wake.
        let _ = self.wake.try_send(Input::Stop);
    }

    /// Asks for a stop and waits until serving has ended, or until
    /// `patience` runs out. Returns whether it has ended.
    #[must_use]
    pub fn stop_and_wait(&self, patience: Duration) -> bool {
        self.stop();
        let ended = self
            .ended
            .ended
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (ended, _) = self
            .ended
            .changed
            .wait_timeout_while(ended, patience, |ended| !*ended)
            .unwrap_or_else(PoisonError::into_inner);
        *ended
    }
}

/// Tells those who wait that serving has ended, however it ended.
struct Ending(Arc<Ended>);

impl Drop for Ending {
    fn drop(&mut self) {
        *self.0.ended.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.0.changed.notify_all();
    }
}

/// Something worth telling whoever started the engine.
#[derive(Debug)]
pub enum Report {
    /// The journal of an earlier run could not be read. It was moved aside,
    /// and what it listed cannot be put back.
    DamagedJournal(FormatError),
    /// Every process was looked at for the first time, and the engine now
    /// waits for starts and exits.
    Ready {
        /// How many processes it knows.
        processes: usize,
    },
    /// Reports of starts or exits were lost, so every process is looked at
    /// again.
    LostReports,
    /// The engine did something.
    Notice(Notice),
}

/// Why the engine could not serve, or stopped serving.
#[derive(Debug)]
pub enum RunError {
    /// The processor's layout could not be read.
    Topology(DetectError),
    /// Windows would not say where it is installed or which session this
    /// process is in.
    Host(&'static str),
    /// The Windows directory is not a path the engine can work with.
    Setup(PatternError),
    /// The data directory cannot be used.
    DataDir(DataDirError),
    /// The journal cannot be used.
    Journal(JournalError),
    /// Process starts and exits cannot be listened for.
    Watch(WatchError),
    /// The session that reports process starts and exits has ended.
    WatchEnded,
    /// The processes of the machine could not be listed.
    Processes(ProcessError),
    /// A thread could not be started.
    Thread(io::Error),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Topology(error) => write!(f, "could not read the processor topology: {error}"),
            Self::Host(what) => write!(f, "Windows would not say {what}"),
            Self::Setup(error) => write!(f, "the Windows directory is not a usable path: {error}"),
            Self::DataDir(error) => error.fmt(f),
            Self::Journal(error) => error.fmt(f),
            Self::Watch(error) => error.fmt(f),
            Self::WatchEnded => f.write_str(
                "the session that reports process starts and exits has ended; something else \
                 stopped it",
            ),
            Self::Processes(error) => write!(f, "could not list the running processes: {error}"),
            Self::Thread(error) => write!(f, "could not start a thread: {error}"),
        }
    }
}

impl std::error::Error for RunError {}

macro_rules! from {
    ($($source:ty => $variant:ident),* $(,)?) => {$(
        impl From<$source> for RunError {
            fn from(error: $source) -> Self {
                Self::$variant(error)
            }
        }
    )*};
}

from! {
    DetectError => Topology,
    PatternError => Setup,
    DataDirError => DataDir,
    JournalError => Journal,
    WatchError => Watch,
}

/// Places processes as `config` says until a [`Stopper`] of `inbox` asks
/// for a stop, and then puts everything back. `report` is told what
/// happens on the way.
///
/// # Errors
///
/// Returns a [`RunError`] when serving cannot start or cannot go on.
/// Everything that was changed is put back first, as far as that is still
/// possible; what is not is on record in the journal for the next run or
/// for `corelane reset`.
pub fn serve(config: Config, inbox: &Inbox, report: impl FnMut(Report)) -> Result<(), RunError> {
    // Told to those who wait even if the directory cannot be opened.
    let _ending = Ending(Arc::clone(&inbox.ended));
    let data = DataDir::open()?;
    serve_in(data.path(), None, config, inbox, report)
}

/// [`serve`] with the journal and the watcher's lock in `dir`, and with a
/// session name of the caller's choosing if one is given.
fn serve_in(
    dir: &Path,
    session: Option<&str>,
    config: Config,
    inbox: &Inbox,
    mut report: impl FnMut(Report),
) -> Result<(), RunError> {
    let _ending = Ending(Arc::clone(&inbox.ended));
    let topology = topology::detect()?;
    let setup = Setup::new(config, &topology, host()?)?;
    let (journal, damaged) = Journal::open(dir)?;
    if let Some(problem) = damaged {
        report(Report::DamagedJournal(problem));
    }
    // Before the first look at the processes, so that none starts unseen
    // between that look and the first report.
    let (watcher, events) = match session {
        Some(name) => Watcher::start_named(dir, name)?,
        None => Watcher::start(dir)?,
    };
    let (mut engine, recovered) = Engine::new(setup, Applier::new(System, journal))?;
    tell(&mut report, recovered);
    forward(events, inbox.sender.clone())?;

    let served = pump(&mut engine, &watcher, inbox, &mut report);
    // However serving ended, everything is put back, as far as it goes.
    let stopped = engine.stop().map(|notices| tell(&mut report, notices));
    served.and(stopped.map_err(RunError::from))
}

fn tell(report: &mut impl FnMut(Report), notices: Vec<Notice>) {
    for notice in notices {
        report(Report::Notice(notice));
    }
}

/// Hands the watcher's reports to the inbox, on a thread of its own, until
/// the watcher or the inbox is gone. When the inbox is full it waits, which
/// makes the watcher's own queue fill up and say that reports were lost.
fn forward(events: Receiver<ProcessEvent>, inbox: SyncSender<Input>) -> Result<(), RunError> {
    thread::Builder::new()
        .name("corelane-reports".to_owned())
        .spawn(move || {
            for event in events {
                if inbox.send(Input::Event(event)).is_err() {
                    break;
                }
            }
        })
        .map(drop)
        .map_err(RunError::Thread)
}

/// Feeds the engine until it is asked to stop.
fn pump(
    engine: &mut Engine<System>,
    watcher: &Watcher,
    inbox: &Inbox,
    report: &mut impl FnMut(Report),
) -> Result<(), RunError> {
    go_over(engine, report)?;
    report(Report::Ready {
        processes: engine.known(),
    });
    loop {
        let input = inbox.receiver.recv_timeout(LOOK_AGAIN);
        if inbox.stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        if watcher.has_stopped() {
            return Err(RunError::WatchEnded);
        }
        // Before anything else is believed: what was lost may be what the
        // next report builds on.
        if watcher.take_missed() {
            report(Report::LostReports);
            go_over(engine, report)?;
        }
        let notices = match input {
            Ok(Input::Event(ProcessEvent::Started { process, parent })) => {
                match facts_of(process, parent) {
                    Some(facts) => engine.started(facts)?,
                    None => continue,
                }
            }
            Ok(Input::Event(ProcessEvent::Exited { process })) => {
                engine.exited(process.pid, process.created)?
            }
            Ok(Input::Stop) => continue,
            Err(RecvTimeoutError::Timeout) => {
                go_over(engine, report)?;
                continue;
            }
            // Every sender is gone, the inbox's own included: nobody is
            // left to ask for a stop.
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        tell(report, notices);
    }
}

/// Has the engine look at every process there is.
fn go_over(engine: &mut Engine<System>, report: &mut impl FnMut(Report)) -> Result<(), RunError> {
    let running = running().map_err(RunError::Processes)?;
    tell(report, engine.sync(running)?);
    Ok(())
}

/// What Windows says about every process that is running. Processes it
/// will not let be opened are left out: there is no telling which process
/// such a one is, and nothing about it could be changed.
fn running() -> Result<Vec<Facts>, ProcessError> {
    let facts = System
        .list()?
        .into_iter()
        .filter_map(|(pid, parent)| {
            let details = System.details(pid).ok()?;
            Some(Facts {
                process: details.process,
                parent: Some(parent),
                image: details.image,
                session: details.session,
            })
        })
        .collect();
    Ok(facts)
}

/// What Windows says about a process that was reported to have started.
/// `None` when it is gone already, or cannot be told from another process
/// that has had its id.
fn facts_of(subject: Subject, parent: Option<u32>) -> Option<Facts> {
    match System.details(subject.pid) {
        Ok(details) => {
            // If the report names another process than the one that has
            // the id now, the one it names is gone.
            let reported = subject
                .created
                .is_none_or(|created| created == details.process.created);
            reported.then_some(Facts {
                process: details.process,
                parent,
                image: details.image,
                session: details.session,
            })
        }
        Err(ProcessError::Gone) => None,
        // It cannot be opened. What the report says is all there is.
        Err(_) => Some(Facts {
            process: subject.key()?,
            parent,
            image: None,
            session: session_of(subject.pid),
        }),
    }
}

/// Where this process runs.
fn host() -> Result<Host, RunError> {
    let pid = std::process::id();
    let session = session_of(pid).ok_or(RunError::Host("which session this process is in"))?;
    let mut path = [0u16; 512];
    // SAFETY: `path` is valid for writes of as many units as it is said to
    // have.
    let length = unsafe { GetSystemWindowsDirectoryW(path.as_mut_ptr(), 512) } as usize;
    // Nothing written, or more than there was room for.
    let windows = match path.get(..length) {
        Some(written) if length > 0 => String::from_utf16_lossy(written),
        _ => return Err(RunError::Host("where it is installed")),
    };
    Ok(Host {
        pid,
        session,
        windows,
    })
}

/// What Ctrl+C and its like ask to stop.
static ON_BREAK: OnceLock<Stopper> = OnceLock::new();

/// Makes Ctrl+C, Ctrl+Break, the closing of the console window, a logoff
/// and a shutdown ask `stopper` for a stop. They then wait a few seconds
/// for serving to end, because Windows ends the process once the last
/// three are answered.
///
/// It can be set up once in a process; later calls change nothing.
///
/// # Errors
///
/// Returns an error when Windows refuses to register the handler.
pub fn stop_on_break(stopper: Stopper) -> io::Result<()> {
    /// Called by Windows on a thread of its own.
    unsafe extern "system" fn on_break(_kind: u32) -> BOOL {
        match ON_BREAK.get() {
            Some(stopper) => {
                let _ = stopper.stop_and_wait(CLOSING);
                // Dealt with: Windows need not end the process for a
                // Ctrl+C.
                1
            }
            None => 0,
        }
    }

    let _ = ON_BREAK.set(stopper);
    // SAFETY: the handler is a function that lives as long as the program
    // and touches only what is safe to touch from any thread.
    if unsafe { SetConsoleCtrlHandler(Some(on_break), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
