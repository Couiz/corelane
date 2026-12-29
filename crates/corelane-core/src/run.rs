//! Running the engine on this machine: telling it what Windows reports,
//! until it is asked to stop.
//!
//! [`serve`] puts the pieces together. It opens the data directory and the
//! journal in it, starts listening for process starts and exits, and hands
//! what it hears to an [`Engine`], with what Windows says about each
//! process. When it returns, everything the engine changed has been put
//! back, as far as Windows let it be: what it returns says how many
//! changes were not, and stay on record in the journal.
//!
//! What a run that did not get to stop left changed is put back before any
//! of that, as soon as the journal is open: nothing that serving needs
//! besides, and may not get, stands in the way of it. [`recover`] does
//! that and no more, for whoever has nothing to serve with.
//!
//! Reports of starts and exits are a hint, not a record: Windows may drop
//! them. So the engine is not left to them alone. Every process is gone
//! over when serving starts, when reports are known to have been lost, and
//! at a fixed interval regardless of how busy the machine is.
//!
//! Going over every process takes longer than a report takes to arrive. So
//! when reports are lost because they come too fast, it is done at a
//! measured pace, with the reports dealt with in between: otherwise each
//! look would lose the reports that the next look is for.

mod session_end;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use std::{fmt, io, thread};

use session_end::SessionEnd;
use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows_sys::core::BOOL;

use crate::apply::Applier;
use crate::config::{Config, PatternError};
use crate::datadir::{DataDir, DataDirError};
use crate::engine::{Engine, Facts, Host, Notice, Reasserted, Roster, Setup};
use crate::journal::{FormatError, Journal, JournalError};
use crate::process::{Details, ProcessError, ProcessKey, Processes, System, session_of};
use crate::topology::{self, DetectError};
use crate::watch::{ProcessEvent, Subject, WatchError, Watcher};

/// How often the engine goes over every process when nothing suggests it
/// should. Reports that Windows itself dropped leave no trace, and this is
/// what bounds how long one stays missed.
const LOOK_AGAIN: Duration = Duration::from_secs(30);

/// How long the engine goes by reports alone after it went over every
/// process because reports were lost, before it does so again for the same
/// reason.
///
/// Reports are lost when they come faster than they are dealt with, and a
/// look at every process is the slowest thing the engine does. Looking
/// again whenever more were lost would keep it from the reports for as
/// long as they keep coming, and say so in the log each time.
const LOST_AGAIN: Duration = Duration::from_secs(1);

/// Most reports and requests that wait to be dealt with.
const QUEUE: usize = 4096;

/// How long the forwarding of reports waits before it tries a full inbox
/// again.
const FULL_INBOX: Duration = Duration::from_millis(5);

/// How long the closing of the console, a logoff and a shutdown wait for
/// everything to be put back. Windows waits five seconds for a program's
/// answer to each of them before it takes the program to be stuck, and may
/// end it as soon as it has answered.
const CLOSING: Duration = Duration::from_secs(4);

/// What reaches the engine while it serves.
enum Input {
    /// A process started or exited.
    Event(ProcessEvent),
    /// Someone asked for a stop; this only wakes the engine up to see it.
    Stop,
    /// Placing is to stop for a while, and everything is to be put back.
    Pause,
    /// Placing is to go on.
    Resume,
    /// A new configuration is to take the place of the one in use.
    Reload(Box<Config>),
    Reassert(Vec<ProcessKey>),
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

    /// The means to tell whoever serves from this inbox what to do.
    #[must_use]
    pub fn remote(&self) -> Remote {
        Remote {
            inbox: self.sender.clone(),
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

/// Tells the engine what to do while it serves: to stop, to pause and go
/// on, to take a new configuration. Any number of these can exist, on any
/// thread.
///
/// Nothing here waits for the engine. A request to pause, to go on or to
/// take a configuration is turned down when the engine is too far behind
/// with what it was told already, and can then be made again; it is also
/// turned down once a stop was asked for or serving has ended. A request
/// to stop is never lost.
///
/// A request that was taken is waiting, not done. That it was acted on
/// shows in the [`Report`] the engine makes of it.
#[derive(Clone)]
pub struct Remote {
    inbox: SyncSender<Input>,
    stop: Arc<AtomicBool>,
    ended: Arc<Ended>,
}

impl Remote {
    /// Asks for a stop and returns at once. The engine puts everything
    /// back and [`serve`] returns.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        // Only to wake it. If the queue is full it is awake already, and
        // if nobody serves there is nobody to wake.
        let _ = self.inbox.try_send(Input::Stop);
    }

    /// Asks for placing to pause: everything is put back, and nothing is
    /// placed until [`Remote::resume`]. Returns whether the request was
    /// taken; see [`Remote`].
    #[must_use]
    pub fn pause(&self) -> bool {
        self.ask(Input::Pause)
    }

    /// Asks for placing to go on after a pause. Returns whether the
    /// request was taken; see [`Remote`].
    #[must_use]
    pub fn resume(&self) -> bool {
        self.ask(Input::Resume)
    }

    /// Asks for `config` to take the place of the configuration in use.
    /// Only what differs between the two is changed on any process.
    /// Returns whether the request was taken; see [`Remote`].
    #[must_use]
    pub fn reload(&self, config: Config) -> bool {
        self.ask(Input::Reload(Box::new(config)))
    }

    /// Asks the engine to place these processes again. The answer comes
    /// in a [`Report::Reasserted`] if the request was taken.
    #[must_use]
    pub fn reassert(&self, processes: Vec<ProcessKey>) -> bool {
        self.ask(Input::Reassert(processes))
    }

    /// Puts a request where the engine will find it, and returns whether
    /// it could: not when a stop was asked for or serving has ended, since
    /// nobody would read it, and not when the engine is too far behind
    /// with what it was told already.
    ///
    /// A request that was taken is waiting, not done. That it was acted on
    /// shows in the report the engine makes of it.
    fn ask(&self, input: Input) -> bool {
        let over = self.stop.load(Ordering::Relaxed)
            || *self
                .ended
                .ended
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
        !over && self.inbox.try_send(input).is_ok()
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
    /// Placing is paused. What follows is everything being put back.
    Paused,
    /// Placing goes on. What follows is every process being placed again.
    Resumed,
    /// A new configuration is in use. What follows is what that changes.
    Reloaded,
    /// The engine did something.
    Notice(Notice),
    /// The games and managed programs changed.
    Roster(Roster),
    /// Answers in request order, or none while paused.
    Reasserted(Vec<Reasserted>),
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
    /// Everything was put back when serving ended, as far as Windows let
    /// it be, but the journal could not be brought up to date with that.
    /// It lists changes that are no longer in place, which the next run
    /// or `corelane reset` finds out.
    PutBack(JournalError),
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
            Self::PutBack(error) => write!(
                f,
                "the programs were dealt with, but the record of changes could not be updated: \
                 {error}"
            ),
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

/// How serving ended.
#[derive(Debug)]
pub struct Served {
    /// What went wrong, in the order it did: why serving could not start
    /// or could not go on, and then why the journal could not be brought
    /// up to date when everything was put back. Nothing, when serving went
    /// on until it was asked to stop.
    pub errors: Vec<RunError>,
    /// How many changes Windows would not let be put back when serving
    /// ended: its own, or those of an earlier run if it did not get as
    /// far as placing anything. They stay on record in the journal, for
    /// the next run or for `corelane reset` to try again. Each was also
    /// told to `report`.
    ///
    /// What a journal that could not be brought up to date still lists is
    /// not counted: [`RunError::PutBack`] in `errors` stands for that.
    pub left: usize,
}

impl Served {
    /// Serving that ended with `error` before it placed anything, with
    /// `left` changes of an earlier run still on record.
    fn failed(error: RunError, left: usize) -> Self {
        Self {
            errors: vec![error],
            left,
        }
    }
}

/// Places processes as `config` says until a [`Remote`] of `inbox` asks
/// for a stop, and then puts everything back.
///
/// What a run that did not get to stop left changed is put back first of
/// all, whether or not serving can start after that.
///
/// `report` is told what happens on the way. It is called on the thread
/// that serves, between one process and the next, so it must not wait for
/// anything: while it does, nothing is placed, and a stop is not heard.
///
/// However serving ends, also when it cannot go on, everything that was
/// changed is put back first, as far as that is still possible. What is
/// not is on record in the journal for the next run or for `corelane
/// reset`, and [`Served`] says how much that is and what went wrong.
pub fn serve(config: Config, inbox: &Inbox, report: impl FnMut(Report)) -> Served {
    // Told to those who wait even if the directory cannot be opened.
    let _ending = Ending(Arc::clone(&inbox.ended));
    match DataDir::open() {
        Ok(data) => serve_in(data.path(), None, config, inbox, report),
        Err(error) => Served::failed(error.into(), 0),
    }
}

/// [`serve`] with the journal and the watcher's lock in `dir`, and with a
/// session name of the caller's choosing if one is given.
fn serve_in(
    dir: &Path,
    session: Option<&str>,
    config: Config,
    inbox: &Inbox,
    mut report: impl FnMut(Report),
) -> Served {
    let _ending = Ending(Arc::clone(&inbox.ended));
    // Before anything that serving needs and may not get: programs are
    // not left as a run that died left them because the processor cannot
    // be read, or because nothing can be listened for.
    let (applier, recovered) = match take_over(dir, System, &mut report) {
        Ok(taken) => taken,
        Err(error) => return Served::failed(error, 0),
    };
    let served = start_and_serve(
        dir,
        session,
        config,
        inbox,
        applier,
        &recovered,
        &mut report,
    );
    match served {
        Ok(served) => served,
        // Nothing was placed, so what is on record is what could not be
        // put back just now.
        Err(error) => Served::failed(error, not_put_back(&recovered)),
    }
}

/// What came of [`recover`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovered {
    /// Everything the journal listed was dealt with.
    Done {
        /// How many changes Windows would not let be put back. They stay
        /// on record, to be tried again.
        left: usize,
    },
    /// Another corelane has the journal, and looks after what is in it.
    InUse,
}

/// Puts back what a corelane that did not get to stop left changed, and
/// does nothing else: no program is placed.
///
/// [`serve`] does this itself, first of all. This is for whoever has
/// nothing to serve with: a configuration that is missing or cannot be
/// used is no reason to leave programs as they were left.
///
/// `report` is told what the journal was found to be and what came of
/// each change in it. The data directory is not created for this: where
/// there is none, there is no journal, and nothing to put back.
///
/// This reads and writes files and changes processes. It takes a moment,
/// and may take longer; it is not for a thread that must not wait.
///
/// # Errors
///
/// Returns a [`RunError`] when the data directory or the journal cannot
/// be used. That another corelane has the journal is not one: see
/// [`Recovered::InUse`].
pub fn recover(mut report: impl FnMut(Report)) -> Result<Recovered, RunError> {
    match DataDir::find()? {
        Some(data) => recover_in(data.path(), &mut report),
        None => Ok(Recovered::Done { left: 0 }),
    }
}

/// [`recover`] with the journal in `dir`.
fn recover_in(dir: &Path, report: &mut impl FnMut(Report)) -> Result<Recovered, RunError> {
    match take_over(dir, System, report) {
        // The journal is let go of here, for the next corelane.
        Ok((_, recovered)) => Ok(Recovered::Done {
            left: not_put_back(&recovered),
        }),
        Err(RunError::Journal(JournalError::InUse)) => Ok(Recovered::InUse),
        Err(error) => Err(error),
    }
}

/// Opens the journal in `dir`, which keeps every other corelane from it,
/// and puts back everything it lists: what a run that did not get to stop
/// left changed. `report` is told what the journal was found to be and
/// what came of each change.
///
/// Returns the journal, in the hands of what changes processes, and what
/// was told about the changes. What could not be put back is still in the
/// journal.
///
/// This needs the journal and nothing else.
fn take_over<P: Processes>(
    dir: &Path,
    processes: P,
    report: &mut impl FnMut(Report),
) -> Result<(Applier<P>, Vec<Notice>), RunError> {
    let (journal, damaged) = Journal::open(dir)?;
    if let Some(problem) = damaged {
        report(Report::DamagedJournal(problem));
    }
    let mut applier = Applier::new(processes, journal);
    let recovered: Vec<Notice> = applier
        .release_all()?
        .into_iter()
        .map(Notice::Recovered)
        .collect();
    tell(report, recovered.clone());
    Ok((applier, recovered))
}

/// What is worth telling of the notices `again`, when `told` was told a
/// moment ago: everything but what only repeats it.
fn news(again: Vec<Notice>, told: &[Notice]) -> Vec<Notice> {
    again
        .into_iter()
        .filter(|notice| !told.contains(notice))
        .collect()
}

/// Gets everything ready and serves, with the journal that `applier` has
/// and that `recovered` was told about already.
///
/// # Errors
///
/// Returns a [`RunError`] when serving cannot start. No process was
/// placed then.
fn start_and_serve(
    dir: &Path,
    session: Option<&str>,
    config: Config,
    inbox: &Inbox,
    applier: Applier<System>,
    recovered: &[Notice],
    report: &mut impl FnMut(Report),
) -> Result<Served, RunError> {
    let topology = topology::detect()?;
    let host = host()?;
    let prepare = |config: Config| Setup::new(config, &topology, host.clone());
    let setup = prepare(config)?;
    // Before the first look at the processes, so that none starts unseen
    // between that look and the first report.
    let (watcher, events) = match session {
        Some(name) => Watcher::start_named(dir, name)?,
        None => Watcher::start(dir)?,
    };
    // The engine starts by putting back what its journal lists, which by
    // now is only what could not be put back a moment ago. That it still
    // cannot be is not said twice.
    let (engine, again) = Engine::new(setup, applier)?;
    tell(report, news(again, recovered));
    let forwarding = Forwarding::start(events, inbox.sender.clone())?;

    let served = pump_and_stop(
        engine,
        &Windows(&watcher),
        inbox,
        Pace {
            look_again: LOOK_AGAIN,
            lost_again: LOST_AGAIN,
            roster_apart: Duration::from_millis(200),
        },
        &prepare,
        report,
    );
    // The session first, which ends the reports at their source; then the
    // thread that hands them on has nothing left to wait for.
    drop(watcher);
    forwarding.end();
    Ok(served)
}

/// Feeds the engine until serving ends, and then has it put everything
/// back, however serving ended. Neither what ended serving nor what went
/// wrong after that is left out of what this comes to.
fn pump_and_stop<P: Processes>(
    mut engine: Engine<P>,
    surroundings: &impl Surroundings,
    inbox: &Inbox,
    pace: Pace,
    prepare: &impl Fn(Config) -> Result<Setup, PatternError>,
    report: &mut impl FnMut(Report),
) -> Served {
    let mut errors = Vec::new();
    errors.extend(pump(&mut engine, surroundings, inbox, pace, prepare, report).err());
    // However serving ended, everything is put back, as far as it goes.
    let left = match engine.stop() {
        Ok(notices) => {
            let left = not_put_back(&notices);
            tell(report, notices);
            left
        }
        Err(error) => {
            errors.push(RunError::PutBack(error));
            0
        }
    };
    Served { errors, left }
}

fn tell(report: &mut impl FnMut(Report), notices: Vec<Notice>) {
    for notice in notices {
        report(Report::Notice(notice));
    }
}

/// How many of the changes these notices are about could not be put back.
/// That is how many of them the journal still lists: a change leaves it
/// when it is put back, when someone else has changed the value since, and
/// when its process is gone.
fn not_put_back(notices: &[Notice]) -> usize {
    notices
        .iter()
        .filter(|notice| match notice {
            Notice::Recovered(release) | Notice::Released { release, .. } => {
                release.outcome.is_err()
            }
            Notice::Placed { .. } | Notice::BackgroundOn | Notice::BackgroundOff => false,
        })
        .count()
}

/// The thread that hands the watcher's reports to the inbox.
///
/// When the inbox is full it waits, which makes the watcher's own queue
/// fill up and say that reports were lost: a slow engine shows as lost
/// reports, not as memory that grows.
struct Forwarding {
    cancelled: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl Forwarding {
    fn start(events: Receiver<ProcessEvent>, inbox: SyncSender<Input>) -> Result<Self, RunError> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let thread = thread::Builder::new()
            .name("corelane-reports".to_owned())
            .spawn({
                let cancelled = Arc::clone(&cancelled);
                move || forward(&events, &inbox, &cancelled)
            })
            .map_err(RunError::Thread)?;
        Ok(Self { cancelled, thread })
    }

    /// Ends the thread and waits for it. The watcher must be gone by now:
    /// that is what ends a wait for its next report.
    fn end(self) {
        self.cancelled.store(true, Ordering::Relaxed);
        // It does nothing that could panic; if it did, there is nothing to
        // be done about it here.
        let _ = self.thread.join();
    }
}

/// Hands reports on until the watcher is gone, the inbox is gone, or it is
/// told to stop. It never waits on a full inbox for longer than a moment
/// without looking whether it should stop.
fn forward(events: &Receiver<ProcessEvent>, inbox: &SyncSender<Input>, cancelled: &AtomicBool) {
    for event in events {
        let mut input = Input::Event(event);
        loop {
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            match inbox.try_send(input) {
                Ok(()) => break,
                Err(TrySendError::Disconnected(_)) => return,
                Err(TrySendError::Full(back)) => {
                    input = back;
                    thread::sleep(FULL_INBOX);
                }
            }
        }
    }
}

/// What the engine is fed from. The machine itself when serving; something
/// made up in tests.
trait Surroundings {
    /// What is known about every process that is running. It must be
    /// looked up when asked, not before.
    fn running(&self) -> Result<Vec<Facts>, ProcessError>;

    /// What is known about a process that was reported to have started.
    /// `None` when it is gone already, or cannot be told from another
    /// process that has had its id.
    fn facts_of(&self, subject: Subject, parent: Option<u32>) -> Option<Facts>;

    /// Whether reports were dropped since this was last asked.
    fn lost_reports(&self) -> bool;

    /// Whether reports have stopped coming for good.
    fn reports_ended(&self) -> bool;
}

/// This machine, and the watcher that reports from it.
struct Windows<'a>(&'a Watcher);

impl Surroundings for Windows<'_> {
    fn running(&self) -> Result<Vec<Facts>, ProcessError> {
        running()
    }

    fn facts_of(&self, subject: Subject, parent: Option<u32>) -> Option<Facts> {
        facts_of(subject, parent)
    }

    fn lost_reports(&self) -> bool {
        self.0.take_missed()
    }

    fn reports_ended(&self) -> bool {
        self.0.has_stopped()
    }
}

/// What Windows says about every process that is running.
///
/// The list only gives ids. Everything else is asked of each process
/// through one handle, its parent included, so that what is said about a
/// process is about that process even if its id belonged to another one
/// when the list was made. Processes Windows will not let be opened are
/// left out: there is no telling which process such a one is, and nothing
/// about it could be changed.
fn running() -> Result<Vec<Facts>, ProcessError> {
    let facts = System
        .list()?
        .into_iter()
        .filter_map(|pid| System.details(pid).ok())
        .map(|details| facts(details, None))
        .collect();
    Ok(facts)
}

/// What Windows says about a process that was reported to have started.
fn facts_of(subject: Subject, parent: Option<u32>) -> Option<Facts> {
    match System.details(subject.pid) {
        Ok(details) => {
            // If the report names another process than the one that has
            // the id now, the one it names is gone.
            let reported = subject
                .created
                .is_none_or(|created| created == details.process.created);
            reported.then(|| facts(details, parent))
        }
        Err(ProcessError::Gone) => None,
        // It cannot be opened. What the report says is all there is.
        Err(_) => Some(Facts {
            process: subject.key()?,
            sequence: None,
            parent,
            image: None,
            session: session_of(subject.pid),
        }),
    }
}

/// What the engine is told about a process Windows described. The parent
/// is the one Windows has on record for that very process; `reported` is
/// what a report said, for when Windows will not say.
fn facts(details: Details, reported: Option<u32>) -> Facts {
    Facts {
        process: details.process,
        sequence: details.sequence,
        parent: details.parent.or(reported),
        image: details.image,
        session: details.session,
    }
}

/// How often the engine goes over every process while it serves.
#[derive(Debug, Clone, Copy)]
struct Pace {
    /// How long after the last time it does so whatever happens.
    look_again: Duration,
    /// How long it goes by reports alone after it did so because reports
    /// were lost, before it does so again for that reason.
    lost_again: Duration,
    /// The least time between two different rosters.
    roster_apart: Duration,
}

struct Publication {
    last: Option<(Instant, Roster)>,
    pending: bool,
}

impl Publication {
    fn new() -> Self {
        Self {
            last: None,
            pending: true,
        }
    }

    /// Publishes a change when due, or shortens the wait so it cannot
    /// be lost if the next process report takes a long time to come.
    fn wait<P: Processes>(
        &mut self,
        engine: &Engine<P>,
        report: &mut impl FnMut(Report),
        apart: Duration,
        wait: Duration,
    ) -> Duration {
        if self.pending {
            if let Some((at, _)) = &self.last {
                let left = apart.saturating_sub(at.elapsed());
                if !left.is_zero() {
                    return wait.min(left);
                }
            }
            self.pending = false;
            let roster = engine.roster();
            if self.last.as_ref().is_none_or(|(_, last)| *last != roster) {
                self.last = Some((Instant::now(), roster.clone()));
                report(Report::Roster(roster));
            }
        }
        wait
    }
}

/// Feeds the engine until it is asked to stop.
///
/// Every process is gone over at the start, when reports were lost, and
/// every `pace.look_again`, counted from the last time and not from the
/// last report: on a machine where something starts every few seconds,
/// waiting for a quiet moment would mean never looking.
///
/// Reports that were lost are looked into at once, before the next report
/// is believed, unless that was done less than `pace.lost_again` ago. Then
/// it waits until that time is up, and the reports that come meanwhile are
/// dealt with as they come. While reports are lost over and over, that
/// makes one look, and one [`Report::LostReports`], every `lost_again`.
///
/// While placing is paused the engine has no process on record and is told
/// of none: nothing is placed, so nothing needs to be known but which game
/// a process belongs to, and that the engine keeps. Going on starts with a
/// look at every process, as serving does. `prepare` makes a configuration
/// that comes in ready for this machine.
fn pump<P: Processes>(
    engine: &mut Engine<P>,
    surroundings: &impl Surroundings,
    inbox: &Inbox,
    pace: Pace,
    prepare: &impl Fn(Config) -> Result<Setup, PatternError>,
    report: &mut impl FnMut(Report),
) -> Result<(), RunError> {
    go_over(engine, surroundings, report)?;
    report(Report::Ready {
        processes: engine.known(),
    });
    let mut publication = Publication::new();
    let mut paused = false;
    // A configuration that came in while paused.
    let mut waiting: Option<Setup> = None;
    let mut look_at = Instant::now() + pace.look_again;
    // Whether reports were lost since every process was last gone over,
    // and the earliest that it is done again for that.
    let mut lost = false;
    let mut lost_look_at = Instant::now();
    loop {
        // Reports that were lost are not left waiting for the next report
        // to come in.
        let next = if lost {
            look_at.min(lost_look_at)
        } else {
            look_at
        };
        let wait = next.saturating_duration_since(Instant::now());
        let wait = publication.wait(engine, report, pace.roster_apart, wait);
        let input = inbox.receiver.recv_timeout(wait);
        publication.pending |= input.is_ok();
        if inbox.stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        if surroundings.reports_ended() {
            return Err(RunError::WatchEnded);
        }
        lost |= surroundings.lost_reports();
        let now = Instant::now();
        let due = now >= look_at;
        if due {
            // Moved on even while paused, when there is nothing to look
            // at: a time that stays in the past would mean no waiting.
            look_at = now + pace.look_again;
        }
        if paused {
            // No process is known, so none was missed: going on starts
            // with a look at every one of them.
            lost = false;
        } else if due || (lost && now >= lost_look_at) {
            // Before anything else is believed: what was lost may be what
            // the next report builds on.
            let was_lost = std::mem::take(&mut lost);
            if was_lost {
                report(Report::LostReports);
            }
            go_over(engine, surroundings, report)?;
            publication.pending = true;
            // Counted from the end of the look. However long it took, the
            // reports get their turn before the next one.
            let now = Instant::now();
            look_at = now + pace.look_again;
            if was_lost {
                lost_look_at = now + pace.lost_again;
            }
        }
        // A report taken out before that look is older than the look. It
        // is still told: the engine ignores what it knows already.
        let notices = match input {
            Ok(Input::Event(_)) if paused => continue,
            Ok(Input::Event(ProcessEvent::Started { process, parent })) => {
                match surroundings.facts_of(process, parent) {
                    Some(facts) => engine.started(facts)?,
                    None => continue,
                }
            }
            Ok(Input::Event(ProcessEvent::Exited { process })) => {
                engine.exited(process.pid, process.created)?
            }
            Ok(Input::Pause) if !paused => {
                paused = true;
                report(Report::Paused);
                engine.release()?
            }
            Ok(Input::Resume) if paused => {
                paused = false;
                report(Report::Resumed);
                if let Some(setup) = waiting.take() {
                    tell(report, engine.reconfigure(setup)?);
                }
                go_over(engine, surroundings, report)?;
                look_at = Instant::now() + pace.look_again;
                // Told in any case, so that whoever kept the games of before
                // the pause knows who is there now.
                publication = Publication::new();
                continue;
            }
            Ok(Input::Reassert(keys)) => {
                let (notices, results) = if paused {
                    (Vec::new(), Vec::new())
                } else {
                    engine.reassert(&keys)?
                };
                tell(report, notices);
                report(Report::Reasserted(results));
                continue;
            }
            Ok(Input::Reload(config)) => {
                let setup = prepare(*config)?;
                report(Report::Reloaded);
                if paused {
                    // It waits for placing to go on, like the one it
                    // replaces. Handing it to the engine now would have it
                    // say that the background applies while nothing does.
                    waiting = Some(setup);
                    continue;
                }
                engine.reconfigure(setup)?
            }
            // A pause while paused, going on while going: nothing to do.
            Ok(Input::Stop | Input::Pause | Input::Resume) | Err(RecvTimeoutError::Timeout) => {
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
fn go_over<P: Processes>(
    engine: &mut Engine<P>,
    surroundings: &impl Surroundings,
    report: &mut impl FnMut(Report),
) -> Result<(), RunError> {
    let running = surroundings.running().map_err(RunError::Processes)?;
    tell(report, engine.sync(running)?);
    Ok(())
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
static ON_BREAK: OnceLock<Remote> = OnceLock::new();

/// What hears that the session is ending, kept for as long as the program
/// runs.
static ON_SESSION_END: OnceLock<SessionEnd> = OnceLock::new();

/// Makes what ends a program in a terminal ask `stopper` for a stop
/// instead, so that everything is put back first:
///
/// - **Ctrl+C, Ctrl+Break and the closing of the console window** come to
///   the console's control handler. It waits a few seconds for serving to
///   end before it answers, because Windows ends the process once the
///   closing of the window is answered.
/// - **A logoff and a shutdown** come to a window that is never shown,
///   which waits the same way. Windows tells the control handler of them
///   only in a program that has loaded neither user32.dll nor gdi32.dll,
///   and corelane loads the first; any other program hears of them through
///   its windows, or not at all. The handler acts on them all the same,
///   should they come.
/// - **A request to close that window**, which is how one program asks
///   another to leave, is a request to stop like Ctrl+C.
///
/// What ends the process without asking, such as Task Manager's "End
/// task", is not heard by anything. The changes are then on record for
/// the next run or for `corelane reset`.
///
/// It can be set up once in a process; later calls change nothing.
///
/// # Errors
///
/// Returns an error when Windows refuses to register the handler or to
/// make the window, or when the window's thread cannot be started.
pub fn stop_on_break(stopper: Remote) -> io::Result<()> {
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

    if ON_BREAK.set(stopper.clone()).is_err() {
        return Ok(());
    }
    // SAFETY: the handler is a function that lives as long as the program
    // and touches only what is safe to touch from any thread.
    if unsafe { SetConsoleCtrlHandler(Some(on_break), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // Only one call gets this far, so there is no other to keep.
    let _ = ON_SESSION_END.set(SessionEnd::start(stopper, CLOSING)?);
    Ok(())
}

#[cfg(test)]
mod tests;
