//! [`Processes`] on Windows.
//!
//! Every operation opens the process, checks that it is the one that was
//! meant, does its work and closes it again. A handle keeps a process id
//! from being reused, so between the check and the change the id cannot move
//! to another process.
//!
//! Who the process is comes before what it allows. It is opened to be
//! looked at first, which takes no more than the "limited" right to query,
//! and only a process that turned out to be the one that was meant is then
//! opened to be changed. The other way round, an id that has passed to a
//! process corelane may not change would be answered with "access denied"
//! for good, where the truth is that the process that was meant is gone. A
//! process that refuses even to be looked at leaves no way to tell: "access
//! denied" is then all there is to say, and it is what is said.
//!
//! The access rights asked for are the narrowest that do the job: the
//! "limited" rights to read and to set CPU Sets, which software guarding a
//! process (an anti-cheat driver, for example) is least likely to object
//! to, and the fuller right to set information only for a priority change.
//! To look at a process, the right to wait on it is asked for as well,
//! because it is the one sure way to tell that a process has exited; where
//! it is refused, the process is opened without it and its exit code has to
//! do.
//!
//! A few processes Windows makes itself, without an executable file, refuse
//! an administrator even the right to be looked at unless the privilege to
//! debug programs is in effect. `vmmemWSL`, the virtual machine of WSL 2, is
//! one. An administrator holds that privilege switched off, and corelane
//! leaves the token of its process as it found it. Where a process refuses
//! to be opened, the thread asks once more, with the privilege switched on
//! in a copy of its token for that one call ([`with_debug_privilege`]). What
//! that opens is looked at for nothing but its name, and kept only if the
//! process turns out to have no executable file; any other process is closed
//! again at once and refused as before. The privilege opens nothing more for
//! corelane than those few. (A corelane started with the privilege already
//! switched on, from a program that switched it on, has it for every call,
//! as any program started that way does.)

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null, null_mut};

use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessInformation,
};
use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER,
    ERROR_NO_TOKEN, ERROR_SUCCESS, FILETIME, GetLastError, HANDLE, LUID,
    STATUS_INFO_LENGTH_MISMATCH, STILL_ACTIVE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, ImpersonateSelf, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
    RevertToSelf, SE_DEBUG_NAME, SE_PRIVILEGE_ENABLED, SecurityImpersonation,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows_sys::Win32::System::ProcessStatus::K32EnumProcesses;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetCurrentThread, GetExitCodeProcess,
    GetPriorityClass, GetProcessAffinityMask, GetProcessDefaultCpuSets, GetProcessTimes,
    HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, OpenProcess, OpenThreadToken,
    PROCESS_NAME_FORMAT, PROCESS_NAME_NATIVE, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_SET_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, REALTIME_PRIORITY_CLASS, SetPriorityClass,
    SetProcessDefaultCpuSets, WaitForSingleObject,
};
use windows_sys::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;

use super::{
    CpuSetIds, Image, Listed, Measured, PriorityClass, ProcessError, ProcessKey, Processes,
    Property, Replaced, Value,
};

/// Longest path Windows hands out, in UTF-16 units.
const LONGEST_PATH: usize = 32_768;

/// What Windows says a running process is, apart from the values corelane
/// changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Details {
    /// The process.
    pub process: ProcessKey,
    /// Its place in the order in which Windows created processes since it
    /// started; `None` when Windows would not say. Unlike the creation
    /// time, which is read from a clock that can be set back, this only
    /// goes up.
    pub sequence: Option<u64>,
    /// The id of the process that started it, as Windows has it on record
    /// for this very process; `None` when Windows would not say. Like
    /// every bare id, it may have passed to another process since.
    pub parent: Option<u32>,
    /// What Windows calls the program it runs (see [`Image`]); `None` when
    /// Windows would not say.
    pub image: Option<Image>,
    /// The session it runs in; `None` when Windows would not say.
    pub session: Option<u32>,
}

/// The session a process id belongs to, if it belongs to a process.
#[must_use]
pub fn session_of(pid: u32) -> Option<u32> {
    let mut session = 0u32;
    // SAFETY: `session` is valid for a write; the id may be anything.
    (unsafe { ProcessIdToSessionId(pid, &raw mut session) } != 0).then_some(session)
}

/// The processes of the machine corelane runs on.
#[derive(Debug, Clone, Copy, Default)]
pub struct System;

impl System {
    /// Reads the time and cores of the process and closes it again.
    ///
    /// # Errors
    ///
    /// Returns the reason the process could not be identified or read.
    pub fn measure(self, process: ProcessKey) -> Result<Measured, ProcessError> {
        let handle = Handle::of(process)?;
        let (_, kernel, user) = handle.times()?;
        let cpu_time = kernel.checked_add(user).ok_or(ProcessError::Unsupported)?;
        Ok(Measured {
            cpu_time,
            cpu_sets: CpuSetIds::new(handle.cpu_sets()?),
            affinity: handle.affinity(),
        })
    }

    /// Identifies the process that has `pid` right now.
    ///
    /// # Errors
    ///
    /// Returns [`ProcessError::Gone`] when no process has that id, and
    /// another [`ProcessError`] when the process cannot be opened.
    pub fn key(self, pid: u32) -> Result<ProcessKey, ProcessError> {
        let handle = Handle::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        Ok(ProcessKey {
            pid,
            created: handle.created()?,
        })
    }

    /// Says what the process that has `pid` right now is.
    ///
    /// # Errors
    ///
    /// Returns [`ProcessError::Gone`] when no process has that id or the
    /// one that had it has exited, and another [`ProcessError`] when the
    /// process cannot be opened: then there is no telling which process it
    /// is.
    pub fn details(self, pid: u32) -> Result<Details, ProcessError> {
        let handle = Handle::to_look_at(pid)?;
        let created = handle.created()?;
        if !handle.is_running()? {
            return Err(ProcessError::Gone);
        }
        Ok(Details {
            process: ProcessKey { pid, created },
            sequence: handle.sequence(),
            parent: handle.parent(),
            image: handle.image(),
            session: session_of(pid),
        })
    }

    /// The id of every process there is. They are bare ids: by the time
    /// one is looked at, its process may have exited and the id passed on,
    /// so nothing else the list knows about a process is handed out. What
    /// a process is has to be asked of the process itself, with
    /// [`System::details`].
    ///
    /// # Errors
    ///
    /// Returns a [`ProcessError`] when Windows will not list its processes.
    pub fn list(self) -> Result<Vec<u32>, ProcessError> {
        // Many times what a desktop runs, and only a few pages.
        list_from(4096)
    }

    /// Every process there is with its name and its CPU time, except the one
    /// that stands for idle processors. No process is opened for it, so also
    /// those that refuse to be looked at are here.
    ///
    /// It costs some milliseconds, many times what [`System::list`] does:
    /// Windows writes down every thread as well.
    ///
    /// # Errors
    ///
    /// Returns a [`ProcessError`] when Windows will not list its processes.
    pub fn times(self) -> Result<Vec<Listed>, ProcessError> {
        // Room for a desktop with twice as much running as usual.
        let mut buffer = vec![0_u64; 1 << 17];
        loop {
            let bytes = u32::try_from(size_of_val(buffer.as_slice()))
                .map_err(|_| ProcessError::Unsupported)?;
            let mut written = 0;
            // SAFETY: `buffer` is aligned and valid for writes of the bytes
            // it is said to have, and `written` for a write.
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    buffer.as_mut_ptr().cast(),
                    bytes,
                    &raw mut written,
                )
            };
            match status {
                STATUS_INFO_LENGTH_MISMATCH => buffer.resize(buffer.len().saturating_mul(2), 0),
                0.. => return Ok(entries(&buffer)),
                status => return Err(ProcessError::Os(status.cast_unsigned())),
            }
        }
    }
}

/// Reads the list Windows has written into `buffer`. Each entry says how far
/// away the next one is. One that would lie outside ends the list.
fn entries(buffer: &[u64]) -> Vec<Listed> {
    const ENTRY: usize = size_of::<SYSTEM_PROCESS_INFORMATION>();
    let bytes = size_of_val(buffer);
    let start = buffer.as_ptr();
    let mut listed = Vec::new();
    let mut at = 0_usize;
    while at.checked_add(ENTRY).is_some_and(|end| end <= bytes) {
        // Windows starts each at a whole word.
        let entry = start
            .wrapping_add(at / 8)
            .cast::<SYSTEM_PROCESS_INFORMATION>();
        // SAFETY: the entry is aligned like the words of the buffer and lies
        // inside it, and any bytes are a valid value of this plain structure.
        let entry = unsafe { entry.read() };
        let pid = u32::try_from(entry.UniqueProcessId.addr()).unwrap_or_default();
        if pid != 0 {
            // What the headers call reserved ends with when the process was
            // created and its user and kernel time.
            let (words, _) = entry.Reserved1.as_chunks::<8>();
            let mut words = words.iter().skip(3).map(|word| u64::from_le_bytes(*word));
            let mut word = || words.next().unwrap_or_default();
            let (created, user, kernel) = (word(), word(), word());
            // The name lies behind the entry, in the same buffer.
            let from = entry.ImageName.Buffer.addr().wrapping_sub(start.addr());
            let units = (0..usize::from(entry.ImageName.Length) / 2).map_while(|unit| {
                let byte = from.checked_add(2 * unit)?;
                let word = buffer.get(byte / 8)?.to_ne_bytes();
                let (units, _) = word.as_chunks::<2>();
                units
                    .get(byte % 8 / 2)
                    .map(|unit| u16::from_ne_bytes(*unit))
            });
            listed.push(Listed {
                process: ProcessKey { pid, created },
                name: char::decode_utf16(units)
                    .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                    .collect(),
                cpu_time: user.saturating_add(kernel),
            });
        }
        match entry.NextEntryOffset as usize {
            0 => break,
            next => at = at.saturating_add(next),
        }
    }
    listed
}

/// The id of every process, asked for with room for `room` of them at
/// first, which has to be more than none.
fn list_from(room: usize) -> Result<Vec<u32>, ProcessError> {
    let mut ids = vec![0_u32; room];
    loop {
        let bytes =
            u32::try_from(size_of_val(ids.as_slice())).map_err(|_| ProcessError::Unsupported)?;
        let mut written = 0;
        // SAFETY: `ids` is valid for writes of the bytes it is said to
        // have, and `written` for a write.
        if unsafe { K32EnumProcesses(ids.as_mut_ptr(), bytes, &raw mut written) } == 0 {
            return Err(last_error());
        }
        // Windows does not say when there was no room for all of them. A
        // list with room to spare is whole.
        if written < bytes {
            ids.truncate(written as usize / size_of::<u32>());
            return Ok(ids);
        }
        ids.resize(ids.len().saturating_mul(2), 0);
    }
}

impl Processes for System {
    fn read(&self, process: ProcessKey, property: Property) -> Result<Value, ProcessError> {
        Handle::of(process)?.read(property)
    }

    fn write(&self, process: ProcessKey, value: &Value) -> Result<(), ProcessError> {
        Changeable::of(process, value.property())?.write(value)
    }

    /// Looks and changes with the process held open throughout, and
    /// nothing in between but the comparison.
    fn replace(
        &self,
        process: ProcessKey,
        expected: &[&Value],
        value: &Value,
    ) -> Result<Replaced, ProcessError> {
        let process = Changeable::of(process, value.property())?;
        let current = process.known.read(value.property())?;
        if !expected.contains(&&current) {
            return Ok(Replaced::Found(current));
        }
        process.write(value)?;
        Ok(Replaced::Done)
    }
}

/// The access right that changing `property` takes.
fn right_to_set(property: Property) -> u32 {
    match property {
        Property::CpuSets => PROCESS_SET_LIMITED_INFORMATION,
        Property::Priority => PROCESS_SET_INFORMATION,
    }
}

/// The error of the Windows call that just failed.
fn last_error() -> ProcessError {
    // SAFETY: the function has no preconditions.
    match unsafe { GetLastError() } {
        ERROR_ACCESS_DENIED => ProcessError::Denied,
        code => ProcessError::Os(code),
    }
}

/// What a process is known by, going by the two forms in which Windows
/// names the program it runs: `usual`, the full path in the form paths
/// usually have, and `native`, the form the kernel uses. Either is `None`
/// when Windows will not say.
///
/// The path in the usual form is what a process is known by wherever there
/// is one. The few processes Windows makes without an executable file have
/// none, and asking for it fails; only then is `native` asked for, and
/// [`Image::without_file`] says whether it is the name of such a process.
fn known_by(usual: Option<String>, native: impl FnOnce() -> Option<String>) -> Option<Image> {
    match usual {
        Some(path) => Some(Image::Path(path.into())),
        None => Image::without_file(&native()?),
    }
}

fn class_of(value: u32) -> Option<PriorityClass> {
    Some(match value {
        IDLE_PRIORITY_CLASS => PriorityClass::Idle,
        BELOW_NORMAL_PRIORITY_CLASS => PriorityClass::BelowNormal,
        NORMAL_PRIORITY_CLASS => PriorityClass::Normal,
        ABOVE_NORMAL_PRIORITY_CLASS => PriorityClass::AboveNormal,
        HIGH_PRIORITY_CLASS => PriorityClass::High,
        REALTIME_PRIORITY_CLASS => PriorityClass::Realtime,
        _ => return None,
    })
}

fn value_of(class: PriorityClass) -> u32 {
    match class {
        PriorityClass::Idle => IDLE_PRIORITY_CLASS,
        PriorityClass::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
        PriorityClass::Normal => NORMAL_PRIORITY_CLASS,
        PriorityClass::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
        PriorityClass::High => HIGH_PRIORITY_CLASS,
        PriorityClass::Realtime => REALTIME_PRIORITY_CLASS,
    }
}

/// A process that is known to be the one that was meant, and open to have
/// one of its properties changed.
struct Changeable {
    /// Open to be looked at. This is what says who the process is and
    /// whether it still runs.
    known: Handle,
    /// Open with the right to change the property.
    writer: Handle,
}

impl Changeable {
    /// Opens `process`, and only that process, to change `property` on it.
    ///
    /// # Errors
    ///
    /// Returns [`ProcessError::Gone`] when the process has exited or its
    /// id has passed to another, whatever that other one allows, and
    /// [`ProcessError::Denied`] when it is there and refuses.
    fn of(process: ProcessKey, property: Property) -> Result<Self, ProcessError> {
        let known = Handle::of(process)?;
        // `known` is open on the process that was meant, so its id cannot
        // have passed on: whatever this is refused, that process refuses.
        let writer = Handle::open(process.pid, right_to_set(property))?;
        // What is changed is this handle's process, so it is this handle
        // that has to be shown to be on the right one. It costs one
        // question, and then nothing rests on how Windows hands out ids.
        if !writer.is(process)? {
            return Err(ProcessError::Gone);
        }
        Ok(Self { known, writer })
    }

    /// Sets the property `value` belongs to. A change that fails on a
    /// process that has exited by then is reported as what it is: the
    /// process is gone, whatever Windows made of the attempt.
    fn write(&self, value: &Value) -> Result<(), ProcessError> {
        let written = self.writer.write(value);
        if written.is_err() && self.known.is_running() == Ok(false) {
            return Err(ProcessError::Gone);
        }
        written
    }
}

/// Runs `call` on this thread with the privilege to debug programs in
/// effect, for that call only. `None`, without running it, when the
/// privilege cannot be had: the token does not hold it, as without
/// administrator rights, or Windows refuses a step on the way.
///
/// The token of the process is not touched. The thread takes a copy of it
/// (it impersonates itself), switches the privilege on in the copy, makes
/// the call and drops the copy again, so no other thread, and no later call
/// on this one, ever has the privilege from here.
///
/// A thread that has a token of its own already, because it impersonates
/// someone, is left as it is and the call is not made: dropping the copy
/// would end that impersonation too, and with it whatever its token held
/// back.
fn with_debug_privilege<T>(call: impl FnOnce() -> T) -> Option<T> {
    if has_own_token() {
        return None;
    }
    // SAFETY: the call takes no pointers.
    if unsafe { ImpersonateSelf(SecurityImpersonation) } == 0 {
        return None;
    }
    // Declared first, so dropped last: the copy of the token is let go of
    // after its handle is closed, on every way out of this function.
    let _copy = Impersonating;
    // SAFETY: the function has no preconditions. What it returns is a
    // pseudo-handle, which needs no closing.
    let thread = unsafe { GetCurrentThread() };
    let mut token: HANDLE = null_mut();
    // SAFETY: `thread` stands for the current thread, and `token` is valid
    // for a write.
    let opened = unsafe { OpenThreadToken(thread, TOKEN_ADJUST_PRIVILEGES, 1, &raw mut token) };
    if opened == 0 {
        return None;
    }
    // Closed like any other handle when this goes out of scope.
    let token = Handle(token);
    let mut wanted = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES {
            Luid: LUID {
                LowPart: 0,
                HighPart: 0,
            },
            Attributes: SE_PRIVILEGE_ENABLED,
        }],
    };
    // SAFETY: the name is a terminated string Windows defines, and the LUID
    // is valid for a write.
    if unsafe { LookupPrivilegeValueW(null(), SE_DEBUG_NAME, &raw mut wanted.Privileges[0].Luid) }
        == 0
    {
        return None;
    }
    // SAFETY: the token is open with the right to adjust its privileges,
    // `wanted` is valid for a read, and no earlier state is asked for.
    let adjusted =
        unsafe { AdjustTokenPrivileges(token.0, 0, &raw const wanted, 0, null_mut(), null_mut()) };
    // The call succeeds also when the token does not hold the privilege,
    // and then says so as its last error.
    // SAFETY: the function has no preconditions.
    if adjusted == 0 || unsafe { GetLastError() } != ERROR_SUCCESS {
        return None;
    }
    Some(call())
}

/// Whether the current thread has a token of its own: whether it
/// impersonates. Where Windows will not say, the answer is yes, which is
/// the answer that leaves the thread alone.
fn has_own_token() -> bool {
    // SAFETY: the function has no preconditions. What it returns is a
    // pseudo-handle, which needs no closing.
    let thread = unsafe { GetCurrentThread() };
    let mut token: HANDLE = null_mut();
    // SAFETY: `thread` stands for the current thread, and `token` is valid
    // for a write.
    if unsafe { OpenThreadToken(thread, TOKEN_QUERY, 1, &raw mut token) } != 0 {
        drop(Handle(token));
        return true;
    }
    // SAFETY: the function has no preconditions.
    let error = unsafe { GetLastError() };
    error != ERROR_NO_TOKEN
}

/// That the current thread impersonates itself. Dropping it ends that.
struct Impersonating;

impl Drop for Impersonating {
    fn drop(&mut self) {
        // SAFETY: the function has no preconditions.
        if unsafe { RevertToSelf() } == 0 {
            // A thread that cannot drop the copy of its token would go on
            // with the privilege switched on, for every call to come. It
            // must not go on. What corelane changed is on record, and the
            // next corelane to start puts it back.
            std::process::abort();
        }
    }
}

/// An open process. Closed when dropped.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a Windows call that hands out a handle
        // to be closed with `CloseHandle` (`OpenProcess`, a process
        // snapshot, `OpenThreadToken`, `OpenProcessToken`), is owned by this
        // value and is closed exactly once.
        unsafe { CloseHandle(self.0) };
    }
}

impl Handle {
    /// Opens whatever process has `pid`, always with the right to query it.
    ///
    /// A process that refuses is asked once more, with the privilege to
    /// debug programs in effect, and is opened that way only if it has no
    /// executable file ([`Handle::open_without_file`]). Any other process
    /// that refuses is [`ProcessError::Denied`], as it was.
    fn open(pid: u32, access: u32) -> Result<Self, ProcessError> {
        match Self::open_as_is(pid, access) {
            Err(ProcessError::Denied) => match Self::open_without_file(pid, access) {
                Err(ProcessError::Gone) => Err(ProcessError::Gone),
                Err(_) => Err(ProcessError::Denied),
                opened => opened,
            },
            opened => opened,
        }
    }

    /// Opens a process that refused to be opened, if it is one that has no
    /// executable file: with the privilege to debug programs in effect for
    /// that one call, and kept only when it then turns out to be known by a
    /// bare name. [`ProcessError::Denied`] for any other process, and when
    /// the privilege cannot be had, as in a terminal without administrator
    /// rights.
    fn open_without_file(pid: u32, access: u32) -> Result<Self, ProcessError> {
        let handle = with_debug_privilege(|| Self::open_as_is(pid, access))
            .ok_or(ProcessError::Denied)??;
        match handle.image() {
            Some(Image::Name(_)) => Ok(handle),
            // A program with a file that refused corelane stays refused:
            // the handle is closed again without anything done with it.
            _ => Err(ProcessError::Denied),
        }
    }

    /// Opens whatever process has `pid` with the token the thread has,
    /// always with the right to query it.
    fn open_as_is(pid: u32, access: u32) -> Result<Self, ProcessError> {
        let access = access | PROCESS_QUERY_LIMITED_INFORMATION;
        // SAFETY: the call takes no pointers; a null result is handled.
        let handle = unsafe { OpenProcess(access, 0, pid) };
        if !handle.is_null() {
            return Ok(Self(handle));
        }
        Err(match last_error() {
            // What Windows says about an id that no process has.
            ProcessError::Os(ERROR_INVALID_PARAMETER) => ProcessError::Gone,
            error => error,
        })
    }

    /// Opens whatever process has `pid` to be looked at: with the right to
    /// query it, and with the right to wait on it where that is granted. A
    /// process may refuse that one right and still grant the other.
    fn to_look_at(pid: u32) -> Result<Self, ProcessError> {
        match Self::open(pid, PROCESS_SYNCHRONIZE) {
            Err(ProcessError::Denied) => Self::open(pid, 0),
            opened => opened,
        }
    }

    /// Opens `process`, and only that process, to be looked at: not one
    /// that has exited, and not a later one with the same id.
    ///
    /// Nothing is asked of it but to be looked at, so a process that has
    /// the id now is told from the one that was meant whatever else it
    /// would refuse. One that refuses this too is not told from it, and
    /// the answer is that Windows denied access.
    fn of(process: ProcessKey) -> Result<Self, ProcessError> {
        let handle = Self::to_look_at(process.pid)?;
        if !handle.is(process)? || !handle.is_running()? {
            return Err(ProcessError::Gone);
        }
        Ok(handle)
    }

    /// Whether this is `process` and not another that has or had its id.
    fn is(&self, process: ProcessKey) -> Result<bool, ProcessError> {
        Ok(self.created()? == process.created)
    }

    fn read(&self, property: Property) -> Result<Value, ProcessError> {
        match property {
            Property::CpuSets => self.cpu_sets().map(Value::cpu_sets),
            Property::Priority => self.priority().map(Value::Priority),
        }
    }

    fn write(&self, value: &Value) -> Result<(), ProcessError> {
        match value {
            Value::CpuSets(ids) => self.set_cpu_sets(ids.ids()),
            Value::Priority(class) => self.set_priority(*class),
        }
    }

    fn created(&self) -> Result<u64, ProcessError> {
        self.times().map(|(created, _, _)| created)
    }

    fn times(&self) -> Result<(u64, u64, u64), ProcessError> {
        let empty = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exited, mut kernel, mut user) = (empty, empty, empty, empty);
        // SAFETY: the handle is open with the right to query, and the four
        // pointers are valid for writes for the duration of the call.
        let ok = unsafe {
            GetProcessTimes(
                self.0,
                &raw mut created,
                &raw mut exited,
                &raw mut kernel,
                &raw mut user,
            )
        };
        if ok == 0 {
            return Err(last_error());
        }
        let ticks =
            |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
        Ok((ticks(created), ticks(kernel), ticks(user)))
    }

    /// The id of the process that started this one, as Windows keeps it
    /// with the process; `None` when it will not say.
    fn parent(&self) -> Option<u32> {
        /// `PROCESS_BASIC_INFORMATION`, of which only the last field is
        /// looked at.
        #[repr(C)]
        struct Basic {
            exit_status: i32,
            environment: *mut c_void,
            affinity: usize,
            base_priority: i32,
            id: usize,
            parent: usize,
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the structure is a few dozen bytes"
        )]
        const BASIC_BYTES: u32 = size_of::<Basic>() as u32;

        let mut basic = Basic {
            exit_status: 0,
            environment: null_mut(),
            affinity: 0,
            base_priority: 0,
            id: 0,
            parent: 0,
        };
        // SAFETY: the handle is open with the right to query, and `basic`
        // is valid for a write of the size it is said to have, which is the
        // size of the structure Windows fills in for this class.
        let status = unsafe {
            NtQueryInformationProcess(
                self.0,
                ProcessBasicInformation,
                (&raw mut basic).cast(),
                BASIC_BYTES,
                null_mut(),
            )
        };
        // A negative status is a failure.
        if status < 0 {
            return None;
        }
        u32::try_from(basic.parent).ok()
    }

    /// The number Windows gave this process when it created it. Every
    /// process gets the next one, so a lower number is an earlier creation,
    /// whatever the clock said at the time.
    ///
    /// It is asked for by an information class that the Windows SDK does
    /// not describe. `None` where Windows refuses it: whoever needs the
    /// order of creation then has to do without, and must not fall back on
    /// creation times.
    fn sequence(&self) -> Option<u64> {
        /// `ProcessSequenceNumber`.
        const SEQUENCE_NUMBER: i32 = 92;

        let mut sequence = 0u64;
        // SAFETY: the handle is open with the right to query, and
        // `sequence` is valid for a write of the eight bytes it is said to
        // have, which is the size of what this class returns.
        let status = unsafe {
            NtQueryInformationProcess(
                self.0,
                SEQUENCE_NUMBER,
                (&raw mut sequence).cast(),
                8,
                null_mut(),
            )
        };
        (status >= 0 && sequence != 0).then_some(sequence)
    }

    /// What Windows calls the program this process runs; `None` when it
    /// will not say. See [`known_by`] for what is made of the two forms
    /// Windows has for that.
    fn image(&self) -> Option<Image> {
        known_by(self.image_name(PROCESS_NAME_WIN32), || {
            self.image_name(PROCESS_NAME_NATIVE)
        })
    }

    /// What Windows calls the program this process runs, in one of the two
    /// forms it has: the one paths usually have (`PROCESS_NAME_WIN32`), or
    /// the one the kernel uses (`PROCESS_NAME_NATIVE`), in which a path
    /// begins at a device, as in `\Device\HarddiskVolume3\Games\game.exe`.
    /// `None` when Windows will not say.
    fn image_name(&self, form: PROCESS_NAME_FORMAT) -> Option<String> {
        let mut name = vec![0u16; 512];
        loop {
            let mut length = u32::try_from(name.len()).unwrap_or(u32::MAX);
            // SAFETY: the handle is open with the right to query, `name` is
            // valid for writes of `length` units, which is no more than it
            // holds, and `length` is valid for a read and a write.
            let ok = unsafe {
                QueryFullProcessImageNameW(self.0, form, name.as_mut_ptr(), &raw mut length)
            };
            if ok != 0 {
                // On success `length` is what was written, without the
                // terminator.
                return Some(String::from_utf16_lossy(name.get(..length as usize)?));
            }
            // SAFETY: the function has no preconditions.
            let too_small = unsafe { GetLastError() } == ERROR_INSUFFICIENT_BUFFER;
            if !too_small || name.len() >= LONGEST_PATH {
                return None;
            }
            name.resize(LONGEST_PATH, 0);
        }
    }

    /// A process that has exited stays openable for as long as anyone holds
    /// a handle to it. Its handle is then signalled, which a wait of no
    /// length finds out.
    fn is_running(&self) -> Result<bool, ProcessError> {
        // SAFETY: the call takes no pointers and does not block.
        match unsafe { WaitForSingleObject(self.0, 0) } {
            WAIT_TIMEOUT => return Ok(true),
            WAIT_OBJECT_0 => return Ok(false),
            _ => {}
        }
        // The handle came without the right to wait. The exit code is the
        // next best thing: it is wrong only for a process that exited with
        // the very code Windows uses to say "still running", which is then
        // taken to be running.
        let mut code = 0u32;
        // SAFETY: the handle is open with the right to query, and `code` is
        // valid for a write.
        if unsafe { GetExitCodeProcess(self.0, &raw mut code) } == 0 {
            return Err(last_error());
        }
        Ok(code == STILL_ACTIVE.cast_unsigned())
    }

    fn cpu_sets(&self) -> Result<Vec<u32>, ProcessError> {
        let mut ids = vec![0u32; 64];
        loop {
            let capacity = u32::try_from(ids.len()).unwrap_or(u32::MAX);
            let mut count = 0u32;
            // SAFETY: `ids` is valid for writes of `capacity` elements, which
            // is no more than it holds, and `count` is valid for a write.
            let ok = unsafe {
                GetProcessDefaultCpuSets(self.0, ids.as_mut_ptr(), capacity, &raw mut count)
            };
            let count = count as usize;
            if ok != 0 {
                ids.truncate(count);
                return Ok(ids);
            }
            // SAFETY: the function has no preconditions.
            let code = unsafe { GetLastError() };
            if code != ERROR_INSUFFICIENT_BUFFER || count <= ids.len() {
                return Err(match code {
                    ERROR_ACCESS_DENIED => ProcessError::Denied,
                    code => ProcessError::Os(code),
                });
            }
            ids.resize(count, 0);
        }
    }

    /// The hard affinity mask. Nothing if Windows will not say, or if the
    /// process has threads in several processor groups.
    fn affinity(&self) -> Option<u64> {
        let (mut mask, mut system) = (0_usize, 0_usize);
        // SAFETY: the handle is open with the limited right to query, and
        // both pointers are valid for writes for the duration of the call.
        let ok = unsafe { GetProcessAffinityMask(self.0, &raw mut mask, &raw mut system) };
        (ok != 0 && mask != 0).then(|| u64::try_from(mask).ok())?
    }

    fn set_cpu_sets(&self, ids: &[u32]) -> Result<(), ProcessError> {
        let count = u32::try_from(ids.len()).map_err(|_| ProcessError::Unsupported)?;
        // An empty list is passed as a null pointer, which clears the sets.
        let pointer = if ids.is_empty() { null() } else { ids.as_ptr() };
        // SAFETY: `pointer` is null with a count of zero, or valid for reads
        // of `count` elements.
        if unsafe { SetProcessDefaultCpuSets(self.0, pointer, count) } == 0 {
            return Err(last_error());
        }
        Ok(())
    }

    fn priority(&self) -> Result<PriorityClass, ProcessError> {
        // SAFETY: the call takes no pointers.
        match unsafe { GetPriorityClass(self.0) } {
            0 => Err(last_error()),
            value => class_of(value).ok_or(ProcessError::Unsupported),
        }
    }

    fn set_priority(&self, class: PriorityClass) -> Result<(), ProcessError> {
        // SAFETY: the call takes no pointers.
        if unsafe { SetPriorityClass(self.0, value_of(class)) } == 0 {
            return Err(last_error());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;
    use std::mem::zeroed;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Security::SecurityIdentification;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcessToken, SetProcessAffinityMask,
    };

    use super::*;
    use crate::testing::{CHILD, Target, another_priority, some_cpu_sets};

    /// Not a test of anything: when started by [`Target`], this is the
    /// process the other tests read and change. It waits until its standard
    /// input closes, which happens when the test that started it ends or
    /// says so, and then exits with the code it was told to, if any.
    #[test]
    fn child_that_waits_to_be_changed() {
        let Some(mode) = std::env::var_os(CHILD) else {
            return;
        };
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        let code = mode
            .to_str()
            .and_then(|mode| mode.strip_prefix("exit:"))
            .and_then(|code| code.parse().ok());
        if let Some(code) = code {
            std::process::exit(code);
        }
    }

    #[test]
    fn a_new_process_has_no_cpu_sets_and_takes_and_returns_them() {
        let target = Target::start();
        let some = some_cpu_sets();
        let none = Value::cpu_sets([]);

        assert_eq!(System.read(target.key, Property::CpuSets), Ok(none.clone()));
        assert_eq!(System.write(target.key, &some), Ok(()));
        assert_eq!(System.read(target.key, Property::CpuSets), Ok(some));
        assert_eq!(System.write(target.key, &none), Ok(()));
        assert_eq!(System.read(target.key, Property::CpuSets), Ok(none));
    }

    #[test]
    fn measurement_follows_the_process_and_its_cores() {
        let mut target = Target::start();
        let first = System.measure(target.key).unwrap();
        assert_eq!(first.cpu_sets, CpuSetIds::default());
        let some = some_cpu_sets();
        System.write(target.key, &some).unwrap();
        let next = System.measure(target.key).unwrap();
        assert_eq!(Value::CpuSets(next.cpu_sets), some);
        assert!(next.cpu_time >= first.cpu_time);
        // Somebody else holds it to one of its processors.
        let all = next.affinity.unwrap();
        let one = all.isolate_lowest_one();
        let handle = Handle::open(target.key.pid, PROCESS_SET_INFORMATION).unwrap();
        // SAFETY: the handle is open with the right to set information.
        let ok = unsafe { SetProcessAffinityMask(handle.0, usize::try_from(one).unwrap()) };
        assert_ne!(ok, 0);
        assert_eq!(System.measure(target.key).unwrap().affinity, Some(one));
        target.finish();
        assert_eq!(System.measure(target.key), Err(ProcessError::Gone));
    }

    #[test]
    fn priority_can_be_changed_and_put_back() {
        let target = Target::start();
        let before = System.read(target.key, Property::Priority).unwrap();
        let other = another_priority(&before);

        assert_eq!(System.write(target.key, &other), Ok(()));
        assert_eq!(System.read(target.key, Property::Priority), Ok(other));
        assert_eq!(System.write(target.key, &before), Ok(()));
        assert_eq!(System.read(target.key, Property::Priority), Ok(before));
    }

    #[test]
    fn a_value_is_replaced_only_when_it_is_one_of_those_expected() {
        let target = Target::start();
        let before = System.read(target.key, Property::Priority).unwrap();
        let other = another_priority(&before);
        let third = Value::Priority(PriorityClass::Idle);

        // Not what the process has: nothing happens, and it says what it
        // found.
        assert_eq!(
            System.replace(target.key, &[&other, &third], &third),
            Ok(Replaced::Found(before.clone()))
        );
        assert_eq!(
            System.read(target.key, Property::Priority),
            Ok(before.clone())
        );

        assert_eq!(
            System.replace(target.key, &[&third, &before], &other),
            Ok(Replaced::Done)
        );
        assert_eq!(
            System.read(target.key, Property::Priority),
            Ok(other.clone())
        );
        assert_eq!(
            System.replace(target.key, &[], &before),
            Ok(Replaced::Found(other))
        );
    }

    #[test]
    fn a_process_that_exited_is_gone_even_while_a_handle_keeps_it_around() {
        let mut target = Target::start();
        let key = target.key;
        target.child.kill().unwrap();
        target.child.wait().unwrap();
        // `target.child` still holds a handle, so the id is not free yet.
        assert_eq!(
            System.read(key, Property::Priority),
            Err(ProcessError::Gone)
        );
        assert_eq!(
            System.write(key, &Value::cpu_sets([])),
            Err(ProcessError::Gone)
        );
        assert_eq!(
            System.replace(key, &[], &Value::cpu_sets([])),
            Err(ProcessError::Gone)
        );
    }

    #[test]
    fn a_process_that_exited_with_the_still_running_code_is_gone_too() {
        // 259 is what Windows reports as the exit code of a process that
        // has not exited.
        let mut target = Target::start_exiting_with(259);
        let key = target.key;
        assert!(System.read(key, Property::Priority).is_ok());

        assert_eq!(target.finish(), Some(259));
        assert_eq!(
            System.read(key, Property::Priority),
            Err(ProcessError::Gone)
        );
    }

    #[test]
    fn the_same_id_with_another_start_time_is_gone() {
        let target = Target::start();
        let before = System.read(target.key, Property::Priority).unwrap();
        let impostor = ProcessKey {
            created: target.key.created + 1,
            ..target.key
        };
        assert_eq!(
            System.read(impostor, Property::Priority),
            Err(ProcessError::Gone)
        );
        assert_eq!(
            System.write(impostor, &another_priority(&before)),
            Err(ProcessError::Gone)
        );
        // The real process was not touched.
        assert_eq!(System.read(target.key, Property::Priority), Ok(before));
    }

    /// Lets everyone look at a process and wait for it, and nobody change
    /// it: what a service that runs as the system is to an administrator.
    const LOOKED_AT_ONLY: &str = "D:P(A;;0x101000;;;WD)";

    /// The same without the right to wait, which a process may refuse
    /// while it grants the other.
    const LOOKED_AT_NOT_WAITED_FOR: &str = "D:P(A;;0x1000;;;WD)";

    /// Lets nobody do anything with a process.
    const CLOSED: &str = "D:P";

    /// Puts the access list `sddl` describes on a process this test
    /// started, in place of the one it had. The handle the test holds was
    /// opened before that and keeps its rights, so the process is still
    /// ended with the test.
    fn protect(target: &Target, sddl: &str) {
        use std::os::windows::io::AsRawHandle as _;

        use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            SE_KERNEL_OBJECT, SetSecurityInfo,
        };
        use windows_sys::Win32::Security::{
            ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
            PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        };

        let sddl: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: the text is terminated, and the third argument is where
        // the function leaves the descriptor it allocated.
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &raw mut descriptor,
                null_mut(),
            )
        };
        assert_ne!(converted, 0);
        let (mut present, mut defaulted) = (0, 0);
        let mut list: *mut ACL = null_mut();
        // SAFETY: the descriptor was just made, and the other three are
        // valid for a write.
        let found = unsafe {
            GetSecurityDescriptorDacl(
                descriptor,
                &raw mut present,
                &raw mut list,
                &raw mut defaulted,
            )
        };
        assert!(found != 0 && present != 0 && !list.is_null());
        // SAFETY: the handle is the one the process was started with, which
        // may change its protection, and the list lies in the descriptor,
        // which is still allocated. No owner, group or auditing is passed,
        // as the third argument says.
        let set = unsafe {
            SetSecurityInfo(
                target.child.as_raw_handle(),
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                list,
                null(),
            )
        };
        // SAFETY: the descriptor came from a function that documents
        // `LocalFree` as the way to release it, and is released once.
        unsafe { LocalFree(descriptor) };
        assert_eq!(set, ERROR_SUCCESS);
    }

    /// A process that may be looked at and not changed, as `sddl` has it;
    /// `None` where this test program is let in regardless. That is so
    /// with the privilege to debug programs enabled, which a program
    /// started from an elevated PowerShell has: no process refuses it
    /// anything, and there is nothing to try this on.
    fn guarded(sddl: &str) -> Option<Target> {
        let target = Target::start();
        protect(&target, sddl);
        for property in Property::ALL {
            match Handle::open(target.key.pid, right_to_set(property)) {
                Err(ProcessError::Denied) => {}
                Ok(_) => return None,
                Err(other) => panic!("{other}"),
            }
        }
        Some(target)
    }

    /// The process that had the id of `target` before, as a record of it
    /// would name it.
    fn earlier(target: &Target) -> ProcessKey {
        ProcessKey {
            created: target.key.created - 1,
            ..target.key
        }
    }

    #[test]
    fn a_process_whose_id_went_to_one_that_may_not_be_changed_is_gone() {
        for sddl in [LOOKED_AT_ONLY, LOOKED_AT_NOT_WAITED_FOR] {
            let Some(target) = guarded(sddl) else {
                return;
            };
            let gone = earlier(&target);
            let none = Value::cpu_sets([]);
            let normal = Value::Priority(PriorityClass::Normal);

            assert_eq!(
                System.read(gone, Property::CpuSets),
                Err(ProcessError::Gone)
            );
            for value in [&none, &normal] {
                assert_eq!(System.write(gone, value), Err(ProcessError::Gone));
                assert_eq!(
                    System.replace(gone, &[value], value),
                    Err(ProcessError::Gone)
                );
            }

            // The process that has the id now is there, and is the one
            // that refuses. What it has is not this test's to say: a
            // corelane that runs on the machine may have placed it.
            assert!(System.read(target.key, Property::CpuSets).is_ok());
            for value in [&none, &normal] {
                assert_eq!(System.write(target.key, value), Err(ProcessError::Denied));
                assert_eq!(
                    System.replace(target.key, &[value], value),
                    Err(ProcessError::Denied)
                );
            }
        }
    }

    #[test]
    fn a_process_that_exited_is_gone_although_it_may_not_be_changed() {
        for sddl in [LOOKED_AT_ONLY, LOOKED_AT_NOT_WAITED_FOR] {
            let Some(mut target) = guarded(sddl) else {
                return;
            };
            let none = Value::cpu_sets([]);
            assert_eq!(System.write(target.key, &none), Err(ProcessError::Denied));

            // The handle the test holds keeps the id from passing on.
            target.finish();
            assert_eq!(System.write(target.key, &none), Err(ProcessError::Gone));
            assert_eq!(
                System.replace(target.key, &[&none], &none),
                Err(ProcessError::Gone)
            );
        }
    }

    #[test]
    fn a_change_that_fails_on_a_process_that_has_exited_says_it_is_gone() {
        let mut target = Target::start();
        // Opened without the right to change anything, which is how a
        // change is made to fail here.
        let process = Changeable {
            known: Handle::of(target.key).unwrap(),
            writer: Handle::open(target.key.pid, 0).unwrap(),
        };
        let none = Value::cpu_sets([]);
        let normal = Value::Priority(PriorityClass::Normal);
        for value in [&none, &normal] {
            assert_eq!(process.write(value), Err(ProcessError::Denied));
        }

        target.finish();
        for value in [&none, &normal] {
            assert_eq!(process.write(value), Err(ProcessError::Gone));
        }
    }

    #[test]
    fn a_process_that_may_not_be_looked_at_is_not_known_to_be_gone() {
        let target = Target::start();
        protect(&target, CLOSED);
        if Handle::open(target.key.pid, 0).is_ok() {
            // Let in regardless: see `guarded`.
            return;
        }
        let none = Value::cpu_sets([]);
        // Not even its start time is given out, so there is no telling
        // whether it is the process that was meant or a later one with its
        // id. Calling it gone would be a guess, and what was changed on a
        // process that is still there would never be put back.
        for process in [target.key, earlier(&target)] {
            assert_eq!(
                System.read(process, Property::CpuSets),
                Err(ProcessError::Denied)
            );
            assert_eq!(System.write(process, &none), Err(ProcessError::Denied));
            assert_eq!(
                System.replace(process, &[&none], &none),
                Err(ProcessError::Denied)
            );
        }
        assert_eq!(System.key(target.key.pid), Err(ProcessError::Denied));
        assert_eq!(System.details(target.key.pid), Err(ProcessError::Denied));
    }

    #[test]
    fn an_id_nobody_has_is_gone() {
        // Process ids are multiples of four; this one cannot exist.
        assert_eq!(System.key(u32::MAX), Err(ProcessError::Gone));
    }

    #[test]
    fn the_details_of_a_process_say_what_it_is() {
        let target = Target::start();

        let details = System.details(target.key.pid).unwrap();

        assert_eq!(details.process, target.key);
        // The child is this test program run again, in the same session.
        let own = std::env::current_exe().unwrap();
        assert_eq!(details.parent, Some(std::process::id()));
        // It was created after the test program that started it, and before
        // one that is started now.
        let runner = System.details(std::process::id()).unwrap();
        let later = Target::start();
        let later = System.details(later.key.pid).unwrap();
        assert!(runner.sequence.unwrap() < details.sequence.unwrap());
        assert!(details.sequence.unwrap() < later.sequence.unwrap());
        let Some(Image::Path(image)) = details.image else {
            panic!("a program with an executable file is known by its path");
        };
        let image = std::path::PathBuf::from(&*image);
        assert!(image.is_absolute(), "{}", image.display());
        assert_eq!(image.file_name(), own.file_name());
        assert!(details.session.is_some());
        assert_eq!(details.session, session_of(std::process::id()));
    }

    #[test]
    fn a_process_windows_has_no_path_for_is_known_by_its_bare_name() {
        let native = |name: &'static str| move || Some(name.to_owned());
        // No path in the usual form, which is what asking for the path of
        // `vmmemWSL` comes to, and a bare name in the kernel's form.
        assert_eq!(
            known_by(None, native("vmmemWSL")),
            Some(Image::Name("vmmemWSL".into()))
        );
        // No path and no name to speak of: `System`, or an ordinary
        // program whose path could not be put in the usual form.
        assert_eq!(known_by(None, native("")), None);
        assert_eq!(
            known_by(None, native(r"\Device\HarddiskVolume3\Games\game.exe")),
            None
        );
        assert_eq!(known_by(None, || None), None);
        // Where there is a path, that is what the process is known by, and
        // the kernel's form is not asked for.
        assert_eq!(
            known_by(Some(r"C:\Games\game.exe".to_owned()), || {
                panic!("the kernel's form was asked for")
            }),
            Some(Image::Path(r"C:\Games\game.exe".into()))
        );
    }

    #[test]
    fn the_kernel_names_an_ordinary_program_by_a_path_too() {
        let target = Target::start();
        let handle = Handle::open(target.key.pid, 0).unwrap();

        // A path from the device up, with the same file at its end as the
        // path in the usual form.
        let native = handle.image_name(PROCESS_NAME_NATIVE).unwrap();
        let usual = handle.image_name(PROCESS_NAME_WIN32).unwrap();
        assert!(native.starts_with(r"\Device\"), "{native}");
        assert_eq!(native.rsplit('\\').next(), usual.rsplit('\\').next());

        // So a program whose path could not be put in the usual form is
        // never taken for a process that has no executable file.
        assert_eq!(Image::without_file(&native), None);
        assert_eq!(handle.image(), Some(Image::Path(usual.into())));
    }

    /// The privilege to debug programs switched off in the token of this
    /// test program, as it is in a corelane started from the sign-in task,
    /// until this is dropped. A test program started from an elevated
    /// Windows PowerShell has it switched on, because PowerShell switches
    /// it on for itself.
    ///
    /// The token is the whole test program's, and tests run side by side,
    /// so one guard at a time holds [`PRIVILEGE_SWITCHED`] from switching
    /// to putting back.
    struct DebugPrivilegeOff {
        token: Handle,
        before: TOKEN_PRIVILEGES,
        _alone: MutexGuard<'static, ()>,
    }

    /// Held for as long as a test has the privilege switched off.
    static PRIVILEGE_SWITCHED: Mutex<()> = Mutex::new(());

    impl DebugPrivilegeOff {
        fn new() -> Self {
            // A test that failed while holding it leaves nothing behind to
            // guard: its guard put the privilege back while unwinding.
            let alone = PRIVILEGE_SWITCHED
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            // SAFETY: the function has no preconditions; the pseudo-handle
            // it returns needs no closing.
            let process = unsafe { GetCurrentProcess() };
            let mut token: HANDLE = null_mut();
            // SAFETY: `token` is valid for a write.
            let opened = unsafe {
                OpenProcessToken(
                    process,
                    TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                    &raw mut token,
                )
            };
            assert_ne!(opened, 0);
            let token = Handle(token);
            let mut off = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: LUID {
                        LowPart: 0,
                        HighPart: 0,
                    },
                    Attributes: 0,
                }],
            };
            // SAFETY: the name is a terminated string and the LUID is valid
            // for a write.
            let found = unsafe {
                LookupPrivilegeValueW(null(), SE_DEBUG_NAME, &raw mut off.Privileges[0].Luid)
            };
            assert_ne!(found, 0);
            let mut before = TOKEN_PRIVILEGES::default();
            let mut length = 0u32;
            #[expect(
                clippy::cast_possible_truncation,
                reason = "the structure is a few bytes"
            )]
            let size = size_of::<TOKEN_PRIVILEGES>() as u32;
            // SAFETY: the token is open to adjust and query its privileges,
            // `off` is valid for a read, and `before` and `length` are valid
            // for writes of the size given.
            let adjusted = unsafe {
                AdjustTokenPrivileges(
                    token.0,
                    0,
                    &raw const off,
                    size,
                    &raw mut before,
                    &raw mut length,
                )
            };
            // SAFETY: the function has no preconditions.
            let error = unsafe { GetLastError() };
            assert!(adjusted != 0 && error == ERROR_SUCCESS, "error {error}");
            Self {
                token,
                before,
                _alone: alone,
            }
        }
    }

    impl Drop for DebugPrivilegeOff {
        fn drop(&mut self) {
            // SAFETY: the token is open to adjust its privileges and
            // `before` is what Windows said it had; nothing else is asked.
            let restored = unsafe {
                AdjustTokenPrivileges(
                    self.token.0,
                    0,
                    &raw const self.before,
                    0,
                    null_mut(),
                    null_mut(),
                )
            };
            // SAFETY: the function has no preconditions.
            let error = unsafe { GetLastError() };
            if restored == 0 || error != ERROR_SUCCESS {
                // A second panic while unwinding would abort the run and
                // hide the first; then it is only said.
                if std::thread::panicking() {
                    eprintln!("the privilege to debug was not put back: error {error}");
                } else {
                    panic!("the privilege to debug was not put back: error {error}");
                }
            }
        }
    }

    /// The id of every process whose program Windows lists by `name`.
    fn listed_as(name: &str) -> Vec<u32> {
        // SAFETY: the call takes no pointers; a failure is handled.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        assert_ne!(snapshot, INVALID_HANDLE_VALUE);
        let snapshot = Handle(snapshot);
        // SAFETY: all zeroes is a valid value of this plain structure.
        let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
        entry.dwSize = u32::try_from(size_of::<PROCESSENTRY32W>()).unwrap();
        let mut found = Vec::new();
        // SAFETY: the snapshot is open, and `entry` is valid for a write and
        // says how large it is.
        let mut more = unsafe { Process32FirstW(snapshot.0, &raw mut entry) };
        while more != 0 {
            let end = entry
                .szExeFile
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(0);
            if String::from_utf16_lossy(&entry.szExeFile[..end]) == name {
                found.push(entry.th32ProcessID);
            }
            // SAFETY: as above.
            more = unsafe { Process32NextW(snapshot.0, &raw mut entry) };
        }
        found
    }

    #[test]
    fn the_privilege_to_debug_ends_with_the_call() {
        // Without administrator rights the privilege cannot be had, and the
        // call is not made; with them, it is made by a thread that has a
        // token of its own for the moment.
        if let Some(inside) = with_debug_privilege(has_own_token) {
            assert!(inside);
        }
        assert!(!has_own_token());
    }

    #[test]
    fn a_thread_that_impersonates_is_left_as_it_is() {
        // SAFETY: the call takes no pointers.
        assert_ne!(unsafe { ImpersonateSelf(SecurityIdentification) }, 0);
        let _end = Impersonating;
        assert_eq!(with_debug_privilege(|| ()), None);
        // The impersonation the thread had is still there.
        assert!(has_own_token());
    }

    #[test]
    fn a_program_with_a_file_is_not_opened_with_the_privilege_to_debug() {
        let target = Target::start();
        // Whether or not the privilege can be had here, a process with an
        // executable file is never kept open through it.
        assert_eq!(
            Handle::open_without_file(target.key.pid, 0).err(),
            Some(ProcessError::Denied)
        );
        assert!(!has_own_token());
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_a_process_without_an_executable_file_is_known_by_its_name() {
        let _off = DebugPrivilegeOff::new();
        let images: Vec<Option<Image>> = System
            .list()
            .unwrap()
            .into_iter()
            .filter_map(|pid| System.details(pid).ok())
            .map(|details| details.image)
            .collect();

        // Windows keeps the registry in a process it makes itself, on every
        // machine, and calls it by this name.
        assert!(
            images.contains(&Some(Image::Name("Registry".into()))),
            "no process is known by the name Registry"
        );
        // The kernel's own process, which always has this id, can be
        // looked at but has no name to be known by.
        let system = System.details(4).unwrap();
        assert_eq!(system.image, None);
        assert_eq!(system.session, Some(0));

        // The virtual machine of WSL 2 refuses an administrator unless the
        // privilege to debug programs is in effect. It is there only while
        // WSL runs.
        // It is only looked at and opened with the right to change its CPU
        // Sets, never changed: it is a machine somebody is using.
        for pid in listed_as("vmmemWSL") {
            let details = System.details(pid).unwrap();
            assert_eq!(details.image, Some(Image::Name("vmmemWSL".into())));
            System.read(details.process, Property::CpuSets).unwrap();
            Changeable::of(details.process, Property::CpuSets).unwrap();
        }
        assert!(!has_own_token());
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_the_privilege_to_debug_is_had_and_opens_no_program_with_a_file() {
        let _off = DebugPrivilegeOff::new();
        assert_eq!(with_debug_privilege(has_own_token), Some(true));
        assert!(!has_own_token());

        let target = Target::start();
        // With the privilege, the program could be opened...
        assert_eq!(
            with_debug_privilege(|| Handle::open_as_is(target.key.pid, 0).is_ok()),
            Some(true)
        );
        // ...but it has a file, so it is not kept open that way.
        assert_eq!(
            Handle::open_without_file(target.key.pid, 0).err(),
            Some(ProcessError::Denied)
        );
        assert!(!has_own_token());
    }

    #[test]
    fn a_process_that_has_exited_has_no_details() {
        let mut target = Target::start();
        // The handle the test holds keeps the process openable.
        target.finish();
        assert_eq!(System.details(target.key.pid), Err(ProcessError::Gone));
        assert_eq!(System.details(u32::MAX), Err(ProcessError::Gone));
        assert_eq!(session_of(u32::MAX), None);
    }

    #[test]
    fn the_list_of_processes_has_every_running_process() {
        let target = Target::start();

        let listed = System.list().unwrap();

        assert!(listed.contains(&std::process::id()));
        assert!(listed.contains(&target.key.pid), "{listed:?}");
        // Also when there was too little room for it at first.
        assert!(list_from(1).unwrap().contains(&target.key.pid));
    }

    #[test]
    fn the_times_are_those_each_process_has() {
        let target = Target::start();
        let own = System.key(std::process::id()).unwrap();
        let before = System.measure(own).unwrap().cpu_time;

        let listed = System.times().unwrap();

        let after = System.measure(own).unwrap().cpu_time;
        let find = |key| listed.iter().find(|p| p.process == key).unwrap();
        assert!((before..=after).contains(&find(own).cpu_time));
        let file = std::env::current_exe().unwrap();
        let file = file.file_name().unwrap().to_str().unwrap();
        assert_eq!(find(own).name, file);
        assert_eq!(find(target.key).name, file);
        // The kernel's own process, which has a name here.
        assert!(
            listed
                .iter()
                .any(|p| p.process.pid == 4 && p.name == "System")
        );
        assert!(listed.iter().all(|p| p.process.pid != 0));
        assert_eq!(entries(&[]), []);
    }

    #[test]
    fn priority_classes_map_onto_the_windows_values_and_back() {
        for class in PriorityClass::ALL {
            assert_eq!(class_of(value_of(class)), Some(class));
        }
        assert_eq!(class_of(0), None);
    }
}
