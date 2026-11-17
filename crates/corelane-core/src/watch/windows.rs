//! The event tracing session that reports process starts and exits.
//!
//! A real-time session is started, the kernel's process provider is enabled
//! on it, and a thread sits in `ProcessTrace`, which calls back for every
//! event until the session is stopped.
//!
//! Sessions belong to the system, not to the process that started them: one
//! that is not stopped outlives corelane. That is why a session left by a
//! run that died is stopped before a new one is started, and why
//! [`Watcher`] stops its session when it is dropped.

use std::mem::{offset_of, size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::{fmt, slice};

use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_SUCCESS};
use windows_sys::Win32::System::Diagnostics::Etw::{
    CONTROLTRACE_HANDLE, CloseTrace, ControlTraceW, EVENT_CONTROL_CODE_ENABLE_PROVIDER,
    EVENT_RECORD, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_LOGFILEW,
    EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING, EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE,
    EnableTraceEx2, OpenTraceW, PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_REAL_TIME,
    PROCESSTRACE_HANDLE, ProcessTrace, StartTraceW, WNODE_FLAG_TRACED_GUID,
};
use windows_sys::core::GUID;

use super::{ProcessEvent, decode};

/// Name of the session. There is one per machine, so a second corelane
/// would take it over.
const SESSION: &str = "corelane-process-events";

/// Microsoft-Windows-Kernel-Process.
static PROVIDER: GUID = GUID::from_u128(0x22fb2cd6_0e7b_422b_a0c7_2fad1fd0e716);

/// The provider's keyword for process starts and exits.
const KEYWORD_PROCESS: u64 = 0x10;

/// `EVENT_TRACE_USE_MS_FLUSH_TIMER`: the flush timer is in milliseconds, not
/// seconds. Not among the constants of `windows-sys`.
const USE_MS_FLUSH_TIMER: u32 = 0x10;

/// How long an event may wait in a buffer before it is handed over, in
/// milliseconds. Without it Windows delivers once a second.
const FLUSH_MS: u32 = 100;

/// Size of the session's buffers in KiB. Process events are small and rare.
const BUFFER_KIB: u32 = 64;

/// `TRACE_LEVEL_INFORMATION`, in the width `EnableTraceEx2` takes it.
const LEVEL_INFORMATION: u8 = 4;

/// What `OpenTraceW` returns when it fails.
const INVALID_TRACE: u64 = u64::MAX;

/// Room for the session name, in UTF-16 units, terminator included.
const NAME_UNITS: usize = 64;

/// The session's settings, followed by the room Windows wants for the name.
#[repr(C)]
struct Properties {
    head: EVENT_TRACE_PROPERTIES,
    name: [u16; NAME_UNITS],
}

impl Properties {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the structure is a few hundred bytes"
    )]
    fn new() -> Self {
        // SAFETY: both fields are plain data for which all zeroes is valid.
        let mut properties: Self = unsafe { zeroed() };
        let head = &mut properties.head;
        head.Wnode.BufferSize = size_of::<Self>() as u32;
        head.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        // Timestamps from the performance counter.
        head.Wnode.ClientContext = 1;
        head.BufferSize = BUFFER_KIB;
        // One buffer for all processors rather than one each, so that events
        // arrive in the order they happened: an exit never before the start
        // it belongs to, however briefly the process lived.
        head.LogFileMode = EVENT_TRACE_REAL_TIME_MODE
            | EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING
            | USE_MS_FLUSH_TIMER;
        head.FlushTimer = FLUSH_MS;
        head.LoggerNameOffset = offset_of!(Self, name) as u32;
        properties
    }
}

/// The session name as Windows wants it.
fn session_name() -> [u16; NAME_UNITS] {
    let mut name = [0u16; NAME_UNITS];
    // The name is shorter than the buffer, so the last unit stays zero.
    for (slot, unit) in name.iter_mut().zip(SESSION.encode_utf16()) {
        *slot = unit;
    }
    name
}

/// Why process events cannot be received.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchError {
    /// What was being done.
    pub doing: &'static str,
    /// The Windows error code.
    pub code: u32,
}

impl fmt::Display for WatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} failed with Windows error {}", self.doing, self.code)?;
        if self.code == ERROR_ACCESS_DENIED {
            f.write_str("; receiving process events needs administrator rights")?;
        }
        Ok(())
    }
}

impl std::error::Error for WatchError {}

fn check(doing: &'static str, code: u32) -> Result<(), WatchError> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(WatchError { doing, code })
    }
}

/// Stops the session with corelane's name, whoever started it.
fn stop_session() -> u32 {
    let name = session_name();
    let mut properties = Properties::new();
    // SAFETY: `name` is NUL-terminated and `properties` is a buffer of the
    // size it declares; both outlive the call.
    unsafe {
        ControlTraceW(
            CONTROLTRACE_HANDLE { Value: 0 },
            name.as_ptr(),
            &raw mut properties.head,
            EVENT_TRACE_CONTROL_STOP,
        )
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
    if let Some(event) = decode(descriptor.Id, descriptor.Version, data) {
        // SAFETY: `UserContext` is the sender `Watcher::start` handed to
        // `OpenTraceW`. It is freed only after the thread that runs this
        // callback has ended.
        let sender = unsafe { &*record.UserContext.cast::<Sender<ProcessEvent>>() };
        // The receiver being gone only means nobody listens any more.
        let _ = sender.send(event);
    }
}

/// A running session. Process events arrive on the receiver that came with
/// it until it is dropped.
pub struct Watcher {
    session: CONTROLTRACE_HANDLE,
    trace: PROCESSTRACE_HANDLE,
    thread: Option<JoinHandle<()>>,
    /// The sender the callback writes to, as a raw pointer because Windows
    /// holds on to it.
    sender: *mut Sender<ProcessEvent>,
}

impl Watcher {
    /// Starts listening for process starts and exits.
    ///
    /// Events are delivered within about a tenth of a second. Under load
    /// Windows may drop events instead of slowing the system down, so a
    /// caller that must not miss a process should also look at all of them
    /// now and then.
    ///
    /// # Errors
    ///
    /// Returns a [`WatchError`] when the session cannot be set up, which is
    /// the case without administrator rights.
    pub fn start() -> Result<(Self, Receiver<ProcessEvent>), WatchError> {
        let mut name = session_name();
        let mut session = CONTROLTRACE_HANDLE { Value: 0 };
        let mut start = || {
            let mut properties = Properties::new();
            // SAFETY: `session` is valid for a write, `name` is
            // NUL-terminated, and `properties` is a buffer of the size it
            // declares; all outlive the call.
            unsafe { StartTraceW(&raw mut session, name.as_ptr(), &raw mut properties.head) }
        };
        let mut code = start();
        if code == ERROR_ALREADY_EXISTS {
            // Left behind by a run that did not get to stop it.
            check("stopping an old event session", stop_session())?;
            code = start();
        }
        check("starting the event session", code)?;

        // From here on the session exists and must not be leaked.
        let enabled = check(
            "enabling process events",
            // SAFETY: `session` is the session just started, and the
            // provider id outlives the call.
            unsafe {
                EnableTraceEx2(
                    session,
                    &raw const PROVIDER,
                    EVENT_CONTROL_CODE_ENABLE_PROVIDER,
                    LEVEL_INFORMATION,
                    KEYWORD_PROCESS,
                    0,
                    0,
                    null(),
                )
            },
        );
        if let Err(error) = enabled {
            stop_session();
            return Err(error);
        }

        let (sender, receiver) = channel();
        let sender = Box::into_raw(Box::new(sender));
        // SAFETY: the structure is plain data for which all zeroes is valid.
        let mut logfile: EVENT_TRACE_LOGFILEW = unsafe { zeroed() };
        logfile.LoggerName = name.as_mut_ptr();
        logfile.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        logfile.Anonymous2.EventRecordCallback = Some(on_event);
        logfile.Context = sender.cast();
        // SAFETY: `logfile` is fully initialised and `name` outlives the
        // call; Windows copies what it needs.
        let trace = unsafe { OpenTraceW(&raw mut logfile) };
        if trace.Value == INVALID_TRACE {
            // SAFETY: the function has no preconditions.
            let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
            stop_session();
            // SAFETY: the pointer came from `Box::into_raw` above and was
            // handed to nobody, since `OpenTraceW` failed.
            drop(unsafe { Box::from_raw(sender) });
            return Err(WatchError {
                doing: "opening the event session",
                code,
            });
        }

        let handle = trace.Value;
        let thread = std::thread::spawn(move || {
            let trace = PROCESSTRACE_HANDLE { Value: handle };
            // Returns when the session is stopped. SAFETY: `trace` is one
            // open handle, and null times mean "everything".
            unsafe { ProcessTrace(&raw const trace, 1, null(), null()) };
        });
        let watcher = Self {
            session,
            trace,
            thread: Some(thread),
            sender,
        };
        Ok((watcher, receiver))
    }

    /// Whether events have stopped coming for good: the session was stopped
    /// from outside, by another corelane taking it over or by an
    /// administrator, or Windows gave up on it. The receiver only falls
    /// silent then, so a caller that waits on it should ask now and then.
    #[must_use]
    pub fn has_stopped(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // A session that has stopped already is not ours to stop: the
        // handle may by now stand for the session of whoever took over.
        if !self.has_stopped() {
            let mut properties = Properties::new();
            // Stopping the session makes `ProcessTrace` return. SAFETY: the
            // handle is the session this watcher started, and `properties`
            // is a buffer of the size it declares.
            unsafe {
                ControlTraceW(
                    self.session,
                    null(),
                    &raw mut properties.head,
                    EVENT_TRACE_CONTROL_STOP,
                );
            }
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // SAFETY: the handle came from `OpenTraceW` and is closed once.
        unsafe { CloseTrace(self.trace) };
        // SAFETY: the pointer came from `Box::into_raw`, and the only user
        // of it, the callback, ran on the thread that has just ended.
        drop(unsafe { Box::from_raw(self.sender) });
        self.sender = null_mut();
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::process::{ProcessKey, System};
    use crate::testing::Target;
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

    #[test]
    fn the_session_name_fits_with_its_terminator() {
        assert!(SESSION.encode_utf16().count() < NAME_UNITS);
        assert_eq!(session_name()[NAME_UNITS - 1], 0);
    }

    #[test]
    fn without_administrator_rights_the_reason_is_named() {
        let error = WatchError {
            doing: "starting the event session",
            code: ERROR_ACCESS_DENIED,
        };
        assert_eq!(
            error.to_string(),
            "starting the event session failed with Windows error 5; receiving process \
             events needs administrator rights"
        );
    }

    /// Needs administrator rights, so it is not run by default:
    /// `cargo test -p corelane-core --lib -- --ignored elevated` from an
    /// elevated prompt.
    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_starts_and_exits_are_reported_with_the_process_identity() {
        let (watcher, events) = Watcher::start().unwrap();

        let mut target = Target::start();
        let subject = wait_for(&events, started, target.key.pid);
        // What the event says is what Windows says about the process.
        assert_eq!(subject.key(), Some(target.key));
        assert_eq!(System.key(target.key.pid), Ok(target.key));

        target.child.kill().unwrap();
        target.child.wait().unwrap();
        let subject = wait_for(&events, exited, target.key.pid);
        assert_eq!(subject.key(), Some(target.key));

        // A second watcher takes the session over, as a new run does from
        // one that never stopped its own. The first one notices.
        assert!(!watcher.has_stopped());
        let (second, events) = Watcher::start().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !watcher.has_stopped() {
            assert!(Instant::now() < deadline, "the old session never ended");
            std::thread::sleep(Duration::from_millis(20));
        }

        // Dropping the first must not stop the session that replaced it.
        drop(watcher);
        assert!(!second.has_stopped());
        let target = Target::start();
        assert_eq!(
            wait_for(&events, started, target.key.pid).key(),
            Some(target.key)
        );
    }

    /// Prints how long events take to arrive. Run it like the test above,
    /// with `--nocapture`.
    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_report_how_quickly_a_start_is_reported() {
        let (_watcher, events) = Watcher::start().unwrap();
        let mut delays = Vec::new();
        for _ in 0..40 {
            let before = Instant::now();
            let target = Target::start();
            let key: ProcessKey = target.key;
            wait_for(&events, started, key.pid);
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
        assert!(delays[delays.len() / 2] < Duration::from_millis(500));
    }
}
