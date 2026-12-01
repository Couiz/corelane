//! The event tracing session that reports process starts and exits.
//!
//! A real-time session is started, the kernel's process provider is enabled
//! on it, and a thread sits in `ProcessTrace`, which calls back for every
//! event until the session is stopped or the trace is closed.
//!
//! Sessions belong to the system, not to the process that started them, and
//! they are found by name: one that is not stopped outlives corelane, and
//! anyone may stop a session by naming it. Two things follow.
//!
//! - **One watcher per machine.** A watcher holds a lock file for as long
//!   as it lives, so there is never a second one to fight over the name.
//!   Windows releases the lock when a process dies, however it dies.
//! - **A session left behind is reclaimed.** With the lock held, a session
//!   that already has corelane's name can only be what a dead run left, so
//!   it is stopped and replaced.

use std::ffi::c_void;
use std::fs::{File, TryLockError};
use std::mem::{offset_of, size_of, zeroed};
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::Path;
use std::ptr::null;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;
use std::{fmt, io, slice};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_INVALID_PARAMETER, ERROR_SUCCESS,
    ERROR_WMI_INSTANCE_NOT_FOUND, GetLastError,
};
use windows_sys::Win32::System::Diagnostics::Etw::{
    CONTROLTRACE_HANDLE, CloseTrace, ControlTraceW, EVENT_CONTROL_CODE_ENABLE_PROVIDER,
    EVENT_RECORD, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_LOGFILEW,
    EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING, EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE,
    EnableTraceEx2, OpenTraceW, PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_REAL_TIME,
    PROCESSTRACE_HANDLE, ProcessTrace, StartTraceW, WNODE_FLAG_TRACED_GUID,
};
use windows_sys::core::GUID;

use super::{ProcessEvent, decode};

/// Name of the session. There is one per machine.
const SESSION: &str = "corelane-process-events";

/// `FILE_SHARE_READ | FILE_SHARE_WRITE`: everything but the right of others
/// to rename or delete the file while it is open.
const SHARE_READ_AND_WRITE: u32 = 0x1 | 0x2;

/// Name of the lock file, inside the directory given to [`Watcher::start`].
const LOCK: &str = "watch.lock";

/// Microsoft-Windows-Kernel-Process.
static PROVIDER: GUID = GUID::from_u128(0x22fb2cd6_0e7b_422b_a0c7_2fad1fd0e716);

/// The provider's keyword for process starts and exits.
const KEYWORD_PROCESS: u64 = 0x10;

/// `EVENT_TRACE_USE_MS_FLUSH_TIMER`: the flush timer is in milliseconds, not
/// seconds. The flag is in the Windows SDK's internal headers rather than
/// its public ones, so a Windows that refuses it is provided for.
const USE_MS_FLUSH_TIMER: u32 = 0x10;

/// How long an event may wait in a buffer before it is handed over, in
/// milliseconds, where Windows takes milliseconds.
const FLUSH_MS: u32 = 100;

/// The same in seconds, the unit Windows documents: the shortest there is.
const FLUSH_SECONDS: u32 = 1;

/// Size of the session's buffers in KiB. Process events are small and rare.
const BUFFER_KIB: u32 = 64;

/// `TRACE_LEVEL_INFORMATION`, in the width `EnableTraceEx2` takes it.
const LEVEL_INFORMATION: u8 = 4;

/// What `OpenTraceW` returns when it fails.
const INVALID_TRACE: u64 = u64::MAX;

/// Room for the session name, in UTF-16 units, terminator included.
const NAME_UNITS: usize = 64;

/// Most events that wait to be received. A machine starts and stops a few
/// processes a second at its busiest; a receiver that falls this far behind
/// is not reading.
const QUEUE: usize = 4096;

/// The session's settings, followed by the room Windows wants for the name.
#[repr(C)]
struct Properties {
    head: EVENT_TRACE_PROPERTIES,
    name: [u16; NAME_UNITS],
}

impl Properties {
    /// Settings for a session whose flush timer is in milliseconds if
    /// `fine`, in seconds otherwise.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the structure is a few hundred bytes"
    )]
    fn new(fine: bool) -> Self {
        // SAFETY: both fields are plain data for which all zeroes is valid.
        let mut properties: Self = unsafe { zeroed() };
        let head = &mut properties.head;
        head.Wnode.BufferSize = size_of::<Self>() as u32;
        head.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        // Timestamps from the performance counter.
        head.Wnode.ClientContext = 1;
        head.BufferSize = BUFFER_KIB;
        // Buffers shared by all processors rather than a set for each. For
        // events this rare that halved the time they took to arrive.
        head.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING;
        if fine {
            head.LogFileMode |= USE_MS_FLUSH_TIMER;
            head.FlushTimer = FLUSH_MS;
        } else {
            head.FlushTimer = FLUSH_SECONDS;
        }
        head.LoggerNameOffset = offset_of!(Self, name) as u32;
        properties
    }
}

/// A session name as Windows wants it: UTF-16 with a terminator. A name too
/// long for the buffer is cut, which keeps the terminator in place.
fn wide(name: &str) -> [u16; NAME_UNITS] {
    let mut units = [0u16; NAME_UNITS];
    for (slot, unit) in units[..NAME_UNITS - 1].iter_mut().zip(name.encode_utf16()) {
        *slot = unit;
    }
    units
}

/// Why process events cannot be received.
#[derive(Debug)]
pub enum WatchError {
    /// Another corelane on this machine is watching already.
    InUse,
    /// The lock file or the thread that receives events could not be set
    /// up.
    Io {
        /// What was being done.
        doing: &'static str,
        /// What went wrong.
        error: io::Error,
    },
    /// Windows refused a step of setting up the session.
    Os {
        /// What was being done.
        doing: &'static str,
        /// The Windows error code.
        code: u32,
    },
}

impl fmt::Display for WatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InUse => f.write_str("another corelane is already receiving process events"),
            Self::Io { doing, error } => write!(f, "{doing} failed: {error}"),
            Self::Os { doing, code } => {
                write!(f, "{doing} failed with Windows error {code}")?;
                if *code == ERROR_ACCESS_DENIED {
                    f.write_str("; receiving process events needs administrator rights")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for WatchError {}

fn check(doing: &'static str, code: u32) -> Result<(), WatchError> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(WatchError::Os { doing, code })
    }
}

/// Takes the lock that makes this the only watcher on the machine.
fn lock(dir: &Path) -> Result<File, WatchError> {
    let io = |doing| move |error| WatchError::Io { doing, error };
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        // Others may read and write the file, but not rename or delete it
        // while it is open: a lock on a file that was moved out of the way
        // would guard nothing.
        .share_mode(SHARE_READ_AND_WRITE)
        .open(dir.join(LOCK))
        .map_err(io("opening the watch lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(WatchError::InUse),
        Err(TryLockError::Error(error)) => Err(io("taking the watch lock")(error)),
    }
}

/// A session this process started. Stopped when dropped.
struct Session(CONTROLTRACE_HANDLE);

impl Session {
    /// Starts the session, in place of one left behind by a run that died.
    /// The caller holds the lock, so no live corelane owns such a session.
    fn start(name: &[u16; NAME_UNITS]) -> Result<Self, WatchError> {
        let mut fine = true;
        let mut reclaimed = false;
        loop {
            let mut handle = CONTROLTRACE_HANDLE { Value: 0 };
            let mut properties = Properties::new(fine);
            // SAFETY: `handle` is valid for a write, `name` is
            // NUL-terminated, and `properties` is a buffer of the size it
            // declares; all outlive the call.
            let code =
                unsafe { StartTraceW(&raw mut handle, name.as_ptr(), &raw mut properties.head) };
            match code {
                // A Windows that does not take the millisecond timer.
                ERROR_INVALID_PARAMETER if fine => fine = false,
                // Whether stopping it worked shows in the next attempt.
                ERROR_ALREADY_EXISTS if !reclaimed => {
                    Self::stop_named(name);
                    reclaimed = true;
                }
                code => {
                    check("starting the event session", code)?;
                    return Ok(Self(handle));
                }
            }
        }
    }

    /// Stops whatever session has the name, and returns what Windows said
    /// to that.
    fn stop_named(name: &[u16; NAME_UNITS]) -> u32 {
        let mut properties = Properties::new(false);
        // SAFETY: `name` is NUL-terminated and `properties` is a buffer of
        // the size it declares; both outlive the call.
        unsafe {
            ControlTraceW(
                CONTROLTRACE_HANDLE { Value: 0 },
                name.as_ptr(),
                &raw mut properties.head,
                EVENT_TRACE_CONTROL_STOP,
            )
        }
    }

    /// Turns on the events of the kernel's process provider. Windows does
    /// this in its own time: events of the first moments may be missing.
    fn enable_process_events(&self) -> Result<(), WatchError> {
        // SAFETY: the handle is this session's, and the provider id is a
        // static that outlives the call.
        let code = unsafe {
            EnableTraceEx2(
                self.0,
                &raw const PROVIDER,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER,
                LEVEL_INFORMATION,
                KEYWORD_PROCESS,
                0,
                0,
                null(),
            )
        };
        check("enabling process events", code)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let mut properties = Properties::new(false);
        // By handle, never by name: this stops the session this process
        // started and no other. SAFETY: `properties` is a buffer of the
        // size it declares and outlives the call.
        unsafe {
            ControlTraceW(
                self.0,
                null(),
                &raw mut properties.head,
                EVENT_TRACE_CONTROL_STOP,
            );
        }
    }
}

/// What the callback needs, at an address that stays put.
///
/// It is kept in an [`Arc`], and the address the callback is given is the
/// one the `Arc` keeps it at. That address holds for as long as anyone has
/// a reference, wherever the references themselves are moved. A `Box`
/// would not do: the watcher is moved while the callback may already run,
/// and moving a box ends the standing of every pointer taken from it
/// before.
struct Shared {
    sender: SyncSender<ProcessEvent>,
    /// Set when an event had to be dropped because the queue was full.
    missed: AtomicBool,
}

impl Shared {
    /// What Windows is to hand the callback with every event: where
    /// `shared` is kept. Whoever lets the callback run must hold a
    /// reference to `shared` for as long as it may run.
    fn context(shared: &Arc<Self>) -> *mut c_void {
        Arc::as_ptr(shared).cast_mut().cast()
    }
}

/// A consumer of the session. Closed when dropped, which also makes a
/// `ProcessTrace` on it return.
struct Trace(PROCESSTRACE_HANDLE);

impl Trace {
    /// Opens the session for reading. The callback is handed `shared`, so
    /// whoever runs `ProcessTrace` on this trace must hold a reference to
    /// it until that has returned.
    fn open(name: &mut [u16; NAME_UNITS], shared: &Arc<Shared>) -> Result<Self, WatchError> {
        // SAFETY: the structure is plain data for which all zeroes is valid.
        let mut logfile: EVENT_TRACE_LOGFILEW = unsafe { zeroed() };
        logfile.LoggerName = name.as_mut_ptr();
        logfile.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        logfile.Anonymous2.EventRecordCallback = Some(on_event);
        logfile.Context = Shared::context(shared);
        // SAFETY: `logfile` is fully initialised and `name` outlives the
        // call; Windows copies what it needs.
        let trace = unsafe { OpenTraceW(&raw mut logfile) };
        if trace.Value == INVALID_TRACE {
            // SAFETY: the function has no preconditions.
            let code = unsafe { GetLastError() };
            return Err(WatchError::Os {
                doing: "opening the event session",
                code,
            });
        }
        Ok(Self(trace))
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        // SAFETY: the handle came from `OpenTraceW` and is closed once.
        // Closing while `ProcessTrace` runs is how Windows wants a consumer
        // cancelled; it then returns once the events it already holds are
        // dealt with.
        unsafe { CloseTrace(self.0) };
    }
}

/// Called by Windows on the thread that runs `ProcessTrace`, once for every
/// event of the session.
unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    // SAFETY: Windows passes a record that is valid until this returns.
    let Some(record) = (unsafe { record.as_ref() }) else {
        return;
    };
    let provider = record.EventHeader.ProviderId;
    let ours = provider.data1 == PROVIDER.data1
        && provider.data2 == PROVIDER.data2
        && provider.data3 == PROVIDER.data3
        && provider.data4 == PROVIDER.data4;
    if !ours || record.UserContext.is_null() {
        return;
    }
    let data: &[u8] = if record.UserData.is_null() {
        &[]
    } else {
        // SAFETY: Windows guarantees `UserDataLength` readable bytes at
        // `UserData` for as long as the record is valid.
        unsafe { slice::from_raw_parts(record.UserData.cast(), usize::from(record.UserDataLength)) }
    };
    let descriptor = record.EventHeader.EventDescriptor;
    let Some(event) = decode(descriptor.Id, descriptor.Version, data) else {
        return;
    };
    // SAFETY: `UserContext` is where `Shared::context` found the `Shared`
    // that `Trace::open` handed to Windows. It is kept in an `Arc`, and the
    // thread this callback runs on holds a reference to it until
    // `ProcessTrace` has returned. It is only ever shared, never written to
    // as a whole.
    let shared = unsafe { &*record.UserContext.cast::<Shared>() };
    match shared.sender.try_send(event) {
        // The receiver being gone only means nobody listens any more.
        Ok(()) | Err(TrySendError::Disconnected(_)) => {}
        Err(TrySendError::Full(_)) => shared.missed.store(true, Ordering::Relaxed),
    }
}

/// A running session. Process events arrive on the receiver that came with
/// it until it is dropped.
pub struct Watcher {
    session: Option<Session>,
    trace: Option<Trace>,
    thread: Option<JoinHandle<u32>>,
    /// What the callback writes to. The thread that runs the callback
    /// holds a reference of its own, so this one may go at any time.
    shared: Arc<Shared>,
    /// Released last, so that no other watcher starts while this one still
    /// has a session.
    _lock: File,
}

impl Watcher {
    /// Starts listening for process starts and exits.
    ///
    /// `dir` holds the lock that makes this the only watcher on the
    /// machine, so every corelane must use the same directory, and it must
    /// be one that only administrators can write to.
    ///
    /// Events are a hint, not a record. Windows hands them over some time
    /// after the fact: about a tenth of a second as a rule, about a second
    /// on a Windows that does not offer the finer timer, and neither is a
    /// promise. It tries to keep them in order without promising that
    /// either, and it drops them rather than slow the system down. Those of
    /// the first moments after starting may be missing too. A caller that
    /// must not miss a process has to look at all processes when it starts,
    /// and again now and then.
    ///
    /// # Errors
    ///
    /// Returns [`WatchError::InUse`] when another watcher holds the lock,
    /// and another [`WatchError`] when the session cannot be set up, which
    /// is the case without administrator rights.
    pub fn start(dir: &Path) -> Result<(Self, Receiver<ProcessEvent>), WatchError> {
        Self::start_named(dir, SESSION)
    }

    /// [`Watcher::start`] with a session name of the caller's choosing, so
    /// that tests never touch the session a running corelane depends on.
    pub(crate) fn start_named(
        dir: &Path,
        session: &str,
    ) -> Result<(Self, Receiver<ProcessEvent>), WatchError> {
        let lock = lock(dir)?;
        let mut name = wide(session);
        // Each of these is undone when dropped, so leaving early from here
        // on leaks nothing.
        let session = Session::start(&name)?;
        session.enable_process_events()?;

        let (sender, receiver) = sync_channel(QUEUE);
        let shared = Arc::new(Shared {
            sender,
            missed: AtomicBool::new(false),
        });
        let trace = Trace::open(&mut name, &shared)?;

        let handle = trace.0.Value;
        // The callback runs inside `ProcessTrace` and nowhere else, so the
        // thread that calls it is the one to keep what the callback is
        // handed.
        let handed = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("corelane-events".to_owned())
            .spawn(move || {
                let trace = PROCESSTRACE_HANDLE { Value: handle };
                // Returns when the session is stopped or the trace closed.
                // SAFETY: `trace` is one open handle, null times mean
                // "everything", and `handed` keeps what the callback is
                // given in place until the call has returned.
                let code = unsafe { ProcessTrace(&raw const trace, 1, null(), null()) };
                drop(handed);
                code
            })
            .map_err(|error| WatchError::Io {
                doing: "starting the thread that receives events",
                error,
            })?;

        let watcher = Self {
            session: Some(session),
            trace: Some(trace),
            thread: Some(thread),
            shared,
            _lock: lock,
        };
        Ok((watcher, receiver))
    }

    /// Stops the session that a run which died left going, if there is
    /// one, and returns whether there was. Such a session costs little and
    /// is taken over by the next watcher, but it is something corelane
    /// left behind.
    ///
    /// `dir` is the directory every watcher keeps its lock in.
    ///
    /// # Errors
    ///
    /// Returns [`WatchError::InUse`] when a watcher is running, whose
    /// session is not left over, and another [`WatchError`] when the lock
    /// cannot be taken or Windows will not stop the session.
    pub fn stop_leftover(dir: &Path) -> Result<bool, WatchError> {
        Self::stop_leftover_named(dir, SESSION)
    }

    /// [`Watcher::stop_leftover`] for a session name of the caller's
    /// choosing.
    pub(crate) fn stop_leftover_named(dir: &Path, session: &str) -> Result<bool, WatchError> {
        // With the lock held, no live watcher has a session of that name.
        let _lock = lock(dir)?;
        match Session::stop_named(&wide(session)) {
            ERROR_SUCCESS => Ok(true),
            ERROR_WMI_INSTANCE_NOT_FOUND => Ok(false),
            code => Err(WatchError::Os {
                doing: "stopping the event session an earlier run left",
                code,
            }),
        }
    }

    /// Whether events have stopped coming for good, because the session was
    /// stopped from outside or Windows gave up on it. The receiver only
    /// falls silent then, so a caller that waits on it should ask now and
    /// then, and start a new watcher in place of this one.
    #[must_use]
    pub fn has_stopped(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Whether events were dropped since this was last asked because they
    /// were not received fast enough. A caller that is told so has missed
    /// starts or exits and should look at all processes again.
    ///
    /// Events that Windows itself dropped before they got this far are not
    /// counted here.
    pub fn take_missed(&self) -> bool {
        self.shared.missed.swap(false, Ordering::Relaxed)
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // Stopping the session ends the events at their source.
        drop(self.session.take());
        // Closing the trace makes `ProcessTrace` return even if the session
        // could not be stopped, so the wait below always ends.
        drop(self.trace.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // No callback can run any more. The lock is released after this,
        // last of all.
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::System::Diagnostics::Etw::EVENT_TRACE_CONTROL_QUERY;

    use super::*;
    use crate::process::{ProcessKey, System};
    use crate::testing::{Target, TempDir};
    use crate::watch::Subject;

    /// Waits for an event about `pid`, skipping everything else that
    /// happens on the machine meanwhile.
    fn wait_for(
        events: &Receiver<ProcessEvent>,
        wanted: impl Fn(ProcessEvent) -> Option<Subject>,
        pid: u32,
    ) -> Subject {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let event = events
                .recv_timeout(left)
                .expect("no event within ten seconds");
            if let Some(subject) = wanted(event).filter(|subject| subject.pid == pid) {
                return subject;
            }
        }
    }

    fn started(event: ProcessEvent) -> Option<Subject> {
        match event {
            // Every process of these tests is started by the test program.
            ProcessEvent::Started { process, parent } => {
                (parent == Some(std::process::id())).then_some(process)
            }
            ProcessEvent::Exited { .. } => None,
        }
    }

    fn exited(event: ProcessEvent) -> Option<Subject> {
        match event {
            ProcessEvent::Exited { process } => Some(process),
            ProcessEvent::Started { .. } => None,
        }
    }

    /// When the processes of [`report_exit`] were created.
    const CREATED: u64 = 0x01DB_1234_5678_9ABC;

    /// Calls the callback as Windows does, with an event from `provider`
    /// that says the process `pid` exited, in the first layout that event
    /// had, and with `context` for what the trace was opened with.
    ///
    /// # Safety
    ///
    /// `context` must be null, or where a `Shared` is kept that stays there
    /// until this returns.
    unsafe fn report_exit(provider: GUID, pid: u32, context: *mut c_void) {
        let mut data = Vec::new();
        data.extend(pid.to_le_bytes());
        data.extend(CREATED.to_le_bytes());
        let mut record = EVENT_RECORD::default();
        record.EventHeader.ProviderId = provider;
        record.EventHeader.EventDescriptor.Id = 2;
        record.UserData = data.as_mut_ptr().cast();
        record.UserDataLength = u16::try_from(data.len()).unwrap();
        record.UserContext = context;
        // SAFETY: the record is whole and its data is as long as it says,
        // both until the call returns, and the caller vouches for the
        // context.
        unsafe { on_event(&raw mut record) };
    }

    fn exit_of(pid: u32) -> ProcessEvent {
        ProcessEvent::Exited {
            process: Subject {
                pid,
                created: Some(CREATED),
            },
        }
    }

    #[test]
    fn the_callback_hands_events_on_wherever_the_references_have_gone() {
        let (sender, receiver) = sync_channel(2);
        let shared = Arc::new(Shared {
            sender,
            missed: AtomicBool::new(false),
        });
        // What Windows is given when the trace is opened. An address as a
        // number, so that it can be handed to another thread as Windows
        // hands it to the one that runs the callback.
        let context = Shared::context(&shared) as usize;
        // As a watcher does it: one reference goes to the thread the
        // callback runs on, and the other is moved about with the watcher
        // while that thread is already running.
        let handed = Arc::clone(&shared);
        let moved_about = Box::new(shared);
        let events = std::thread::spawn(move || {
            let context = context as *mut c_void;
            let other = GUID::from_u128(0x1234_5678_9abc_def0_1234_5678_9abc_def0);
            // Not an event of the provider that was asked for.
            // SAFETY: `handed` keeps the `Shared` the context is the
            // address of, here and below.
            unsafe { report_exit(other, 1, context) };
            // One that came with nothing to hand it on to.
            // SAFETY: the context is null.
            unsafe { report_exit(PROVIDER, 2, std::ptr::null_mut()) };
            // SAFETY: the callback takes a missing record for none.
            unsafe { on_event(std::ptr::null_mut()) };
            // One more than there is room for.
            for pid in [10, 20, 30] {
                // SAFETY: as for the first.
                unsafe { report_exit(PROVIDER, pid, context) };
            }
            drop(handed);
        });
        events.join().unwrap();

        let shared = *moved_about;
        assert_eq!(receiver.try_recv(), Ok(exit_of(10)));
        assert_eq!(receiver.try_recv(), Ok(exit_of(20)));
        assert!(receiver.try_recv().is_err());
        // The third found the queue full, and that is on record.
        assert!(shared.missed.swap(false, Ordering::Relaxed));

        // With nobody left to receive, events are dropped and not missed.
        drop(receiver);
        // SAFETY: `shared` keeps the `Shared` the context is the address
        // of.
        unsafe { report_exit(PROVIDER, 40, Shared::context(&shared)) };
        assert!(!shared.missed.load(Ordering::Relaxed));
    }

    #[test]
    fn the_session_name_fits_with_its_terminator() {
        assert!(SESSION.encode_utf16().count() < NAME_UNITS);
        assert_eq!(wide(SESSION)[NAME_UNITS - 1], 0);
        // A name that does not fit is cut, never left without a terminator.
        let long = wide(&"x".repeat(NAME_UNITS * 2));
        assert_eq!(long[NAME_UNITS - 2], u16::from(b'x'));
        assert_eq!(long[NAME_UNITS - 1], 0);
    }

    /// A session name no running corelane and no other test uses.
    fn test_session(test: &str) -> String {
        format!("corelane-test-{}-{test}", std::process::id())
    }

    /// The session name of one test. Whatever becomes of the test,
    /// including a panic half-way, the session of that name is told to stop
    /// when this goes out of scope. Declare it before the watchers that use
    /// it, so that it goes last. It cannot help a test that is killed, or a
    /// Windows that refuses to stop the session.
    struct TestSession(String);

    impl TestSession {
        fn new(test: &str) -> Self {
            Self(test_session(test))
        }

        /// Whether Windows has a session of this name right now. Any answer
        /// other than "yes" or "there is none" fails the test: an error is
        /// not proof that the session is gone.
        fn exists(&self) -> bool {
            let name = wide(&self.0);
            let mut properties = Properties::new(false);
            // SAFETY: `name` is NUL-terminated and `properties` is a buffer
            // of the size it declares; both outlive the call.
            let code = unsafe {
                ControlTraceW(
                    CONTROLTRACE_HANDLE { Value: 0 },
                    name.as_ptr(),
                    &raw mut properties.head,
                    EVENT_TRACE_CONTROL_QUERY,
                )
            };
            match code {
                ERROR_SUCCESS => true,
                ERROR_WMI_INSTANCE_NOT_FOUND => false,
                code => panic!("asking for session {} failed with error {code}", self.0),
            }
        }
    }

    impl Drop for TestSession {
        fn drop(&mut self) {
            Session::stop_named(&wide(&self.0));
        }
    }

    #[test]
    fn where_no_session_was_left_there_is_none_to_stop() {
        let dir = TempDir::new("watch-no-leftover");
        let session = TestSession::new("no-leftover");
        // Without administrator rights Windows may not even say that there
        // is no such session.
        match Watcher::stop_leftover_named(dir.path(), &session.0) {
            Ok(stopped) => assert!(!stopped),
            Err(WatchError::Os { code, .. }) => assert_eq!(code, ERROR_ACCESS_DENIED),
            Err(error) => panic!("{error}"),
        }
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_a_session_left_by_a_dead_run_can_be_stopped() {
        let dir = TempDir::new("watch-leftover");
        let session = TestSession::new("leftover");
        let (mut watcher, _events) = Watcher::start_named(dir.path(), &session.0).unwrap();
        // While a watcher runs, its session is nobody's leftover.
        assert!(matches!(
            Watcher::stop_leftover_named(dir.path(), &session.0),
            Err(WatchError::InUse)
        ));
        assert!(session.exists());

        // What a run that died leaves: its session still going, its lock
        // released.
        std::mem::forget(watcher.session.take());
        drop(watcher);
        assert!(session.exists());

        assert!(Watcher::stop_leftover_named(dir.path(), &session.0).unwrap());
        assert!(!session.exists());
        assert!(!Watcher::stop_leftover_named(dir.path(), &session.0).unwrap());
    }

    #[test]
    fn test_sessions_have_names_of_their_own() {
        assert_ne!(test_session("a"), SESSION);
        assert_ne!(test_session("a"), test_session("b"));
        assert!(test_session("identity").encode_utf16().count() < NAME_UNITS);
    }

    #[test]
    fn the_settings_ask_for_milliseconds_only_where_they_are_understood() {
        let fine = Properties::new(true);
        assert_ne!(fine.head.LogFileMode & USE_MS_FLUSH_TIMER, 0);
        assert_eq!(fine.head.FlushTimer, FLUSH_MS);

        let coarse = Properties::new(false);
        assert_eq!(coarse.head.LogFileMode & USE_MS_FLUSH_TIMER, 0);
        assert_eq!(coarse.head.FlushTimer, FLUSH_SECONDS);

        for properties in [fine, coarse] {
            let head = properties.head;
            assert_eq!(head.Wnode.BufferSize as usize, size_of::<Properties>());
            assert_eq!(
                head.LoggerNameOffset as usize,
                size_of::<EVENT_TRACE_PROPERTIES>()
            );
            assert_ne!(head.LogFileMode & EVENT_TRACE_REAL_TIME_MODE, 0);
        }
    }

    #[test]
    fn without_administrator_rights_the_reason_is_named() {
        let error = WatchError::Os {
            doing: "starting the event session",
            code: ERROR_ACCESS_DENIED,
        };
        assert_eq!(
            error.to_string(),
            "starting the event session failed with Windows error 5; receiving process \
             events needs administrator rights"
        );
    }

    #[test]
    fn a_second_watcher_is_refused_before_it_touches_any_session() {
        let dir = TempDir::new("watch-lock");
        // Held the way a running watcher holds it.
        let held = lock(dir.path()).unwrap();
        assert!(matches!(
            Watcher::start_named(dir.path(), &test_session("lock")),
            Err(WatchError::InUse)
        ));
        assert!(matches!(lock(dir.path()), Err(WatchError::InUse)));
        drop(held);
        drop(lock(dir.path()).unwrap());
    }

    #[test]
    fn a_start_that_fails_leaves_the_lock_free() {
        let dir = TempDir::new("watch-denied");
        // Without administrator rights starting is refused by Windows; with
        // them it works. Either way the lock must be free again afterwards.
        let session = TestSession::new("denied");
        match Watcher::start_named(dir.path(), &session.0) {
            Ok(watcher) => drop(watcher),
            Err(WatchError::Os { code, .. }) => assert_eq!(code, ERROR_ACCESS_DENIED),
            Err(other) => panic!("{other}"),
        }
        drop(lock(dir.path()).unwrap());
    }

    #[test]
    fn a_directory_that_does_not_exist_is_an_error() {
        let dir = TempDir::new("watch-missing");
        assert!(matches!(
            Watcher::start_named(&dir.path().join("nowhere"), &test_session("missing")),
            Err(WatchError::Io { .. })
        ));
    }

    // The tests below open an event session, which needs administrator
    // rights, so they are not run by default. Each uses a session name of
    // its own and never the one a running corelane uses. From an elevated
    // prompt:
    //
    //     cargo test -p corelane-core --lib -- --ignored elevated --nocapture

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_starts_and_exits_are_reported_with_the_process_identity() {
        let dir = TempDir::new("watch-identity");
        let session = TestSession::new("identity");
        let (watcher, events) = Watcher::start_named(dir.path(), &session.0).unwrap();
        assert!(session.exists());

        let mut target = Target::start();
        let subject = wait_for(&events, started, target.key.pid);
        // What the event says is what Windows says about the process.
        assert_eq!(subject.key(), Some(target.key));
        assert_eq!(System.key(target.key.pid), Ok(target.key));

        target.child.kill().unwrap();
        target.child.wait().unwrap();
        let subject = wait_for(&events, exited, target.key.pid);
        assert_eq!(subject.key(), Some(target.key));

        assert!(!watcher.has_stopped());
        assert!(!watcher.take_missed());
        assert!(matches!(
            Watcher::start_named(dir.path(), &session.0),
            Err(WatchError::InUse)
        ));

        drop(watcher);
        assert!(!session.exists());
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_a_session_left_by_a_dead_run_is_reclaimed() {
        let dir = TempDir::new("watch-reclaim");
        let session = TestSession::new("reclaim");
        let (mut first, _events) = Watcher::start_named(dir.path(), &session.0).unwrap();
        // What a run that died leaves: its session still going, its lock
        // released. From here on `session` is what keeps a failure of this
        // test from leaving that session behind. Dropping a watcher that
        // cannot stop its session must still end, and promptly.
        std::mem::forget(first.session.take());
        let before = Instant::now();
        drop(first);
        println!(
            "dropping a watcher whose session goes on took {:?}",
            before.elapsed()
        );
        assert!(session.exists());

        let (second, events) = Watcher::start_named(dir.path(), &session.0).unwrap();
        let target = Target::start();
        assert_eq!(
            wait_for(&events, started, target.key.pid).key(),
            Some(target.key)
        );

        // Someone stops the session from outside; the watcher notices.
        Session::stop_named(&wide(&session.0));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !second.has_stopped() {
            assert!(Instant::now() < deadline, "the session never ended");
            std::thread::sleep(Duration::from_millis(20));
        }
        // Dropping it now must neither hang nor fail.
        drop(second);
        assert!(!session.exists());

        let (third, _events) = Watcher::start_named(dir.path(), &session.0).unwrap();
        assert!(session.exists());
        drop(third);
        assert!(!session.exists());
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_processes_that_exit_at_once_start_before_they_exit() {
        let dir = TempDir::new("watch-order");
        let session = TestSession::new("order");
        let (_watcher, events) = Watcher::start_named(dir.path(), &session.0).unwrap();

        // This test program again, asked to run a test that does not
        // exist: it starts, finds nothing to do and exits. One after the
        // other, so this is about a start and an exit that are close
        // together, not about many processes at once; and it shows what
        // was seen here, not what Windows promises.
        //
        // Ids repeat among processes this short-lived; id and creation time
        // together do not. Both can still be asked for after the process
        // has exited, for as long as its handle is held.
        let mut seen: BTreeMap<ProcessKey, Vec<&str>> = BTreeMap::new();
        for _ in 0..30 {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "no-such-test"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            seen.insert(System.key(child.id()).unwrap(), Vec::new());
            child.wait().unwrap();
        }

        // Only these processes count: other tests start processes too.
        let deadline = Instant::now() + Duration::from_secs(10);
        while seen.values().any(|what| what.len() < 2) {
            let left = deadline.saturating_duration_since(Instant::now());
            let event = events.recv_timeout(left).expect("events are missing");
            let (process, what) = match event {
                ProcessEvent::Started { process, .. } => (process, "started"),
                ProcessEvent::Exited { process } => (process, "exited"),
            };
            let ours = process.key().and_then(|key| seen.get_mut(&key));
            if let Some(events_of_process) = ours {
                events_of_process.push(what);
            }
        }
        for (key, what) in &seen {
            assert_eq!(what, &["started", "exited"], "{key}");
        }
    }

    /// Prints how long events take to arrive; run it with `--nocapture`.
    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_report_how_quickly_a_start_is_reported() {
        let dir = TempDir::new("watch-delay");
        let session = TestSession::new("delay");
        let (_watcher, events) = Watcher::start_named(dir.path(), &session.0).unwrap();
        let mut delays = Vec::new();
        for _ in 0..40 {
            let before = Instant::now();
            let target = Target::start();
            wait_for(&events, started, target.key.pid);
            delays.push(before.elapsed());
            std::thread::sleep(Duration::from_millis(37));
        }
        delays.sort();
        println!(
            "start to event over {} processes: fastest {:?}, median {:?}, slowest {:?}",
            delays.len(),
            delays[0],
            delays[delays.len() / 2],
            delays[delays.len() - 1]
        );
        // Loose enough for a Windows that only offers the one-second timer.
        assert!(delays[delays.len() / 2] < Duration::from_secs(2));
    }
}
