//! [`Processes`] on Windows.
//!
//! Every operation opens the process, checks that it is the one that was
//! meant, does its work and closes it again. A handle keeps a process id
//! from being reused, so between the check and the change the id cannot move
//! to another process.
//!
//! The access rights asked for are the narrowest that do the job: the
//! "limited" rights to read and to set CPU Sets, which software guarding a
//! process (an anti-cheat driver, for example) is least likely to object
//! to, and the fuller right to set information only for a priority change.
//! The right to wait on the process is asked for as well, because it is the
//! one sure way to tell that a process has exited; where it is refused, the
//! process is opened without it and its exit code has to do.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER,
    ERROR_NO_MORE_FILES, FILETIME, GetLastError, HANDLE, INVALID_HANDLE_VALUE, STILL_ACTIVE,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetExitCodeProcess, GetPriorityClass,
    GetProcessDefaultCpuSets, GetProcessTimes, HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS,
    NORMAL_PRIORITY_CLASS, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_INFORMATION, PROCESS_SET_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, REALTIME_PRIORITY_CLASS, SetPriorityClass,
    SetProcessDefaultCpuSets, WaitForSingleObject,
};

use super::{PriorityClass, ProcessError, ProcessKey, Processes, Property, Replaced, Value};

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
    /// The full path of its executable, such as `C:\Games\game.exe`; `None`
    /// when Windows would not say.
    pub image: Option<String>,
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
        let handle = match Handle::open(pid, PROCESS_SYNCHRONIZE) {
            Err(ProcessError::Denied) => Handle::open(pid, 0)?,
            opened => opened?,
        };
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
        // SAFETY: the call takes no pointers; a failure is handled.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        // Closed like any other handle when this goes out of scope.
        let snapshot = Handle(snapshot);
        // SAFETY: all zeroes is a valid value of this plain structure.
        let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
        entry.dwSize = ENTRY_BYTES;
        let mut listed = Vec::new();
        // SAFETY: the snapshot is open, and `entry` is valid for a write and
        // says how large it is.
        let mut more = unsafe { Process32FirstW(snapshot.0, &raw mut entry) };
        while more != 0 {
            listed.push(entry.th32ProcessID);
            // SAFETY: as above.
            more = unsafe { Process32NextW(snapshot.0, &raw mut entry) };
        }
        // SAFETY: the function has no preconditions.
        match unsafe { GetLastError() } {
            ERROR_NO_MORE_FILES => Ok(listed),
            ERROR_ACCESS_DENIED => Err(ProcessError::Denied),
            code => Err(ProcessError::Os(code)),
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the structure is a few hundred bytes"
)]
const ENTRY_BYTES: u32 = size_of::<PROCESSENTRY32W>() as u32;

impl Processes for System {
    fn read(&self, process: ProcessKey, property: Property) -> Result<Value, ProcessError> {
        Handle::of(process, PROCESS_QUERY_LIMITED_INFORMATION)?.read(property)
    }

    fn write(&self, process: ProcessKey, value: &Value) -> Result<(), ProcessError> {
        Handle::of(process, right_to_set(value.property()))?.write(value)
    }

    /// Looks and changes through one handle, with nothing in between but
    /// the comparison.
    fn replace(
        &self,
        process: ProcessKey,
        expected: &[&Value],
        value: &Value,
    ) -> Result<Replaced, ProcessError> {
        let handle = Handle::of(process, right_to_set(value.property()))?;
        let current = handle.read(value.property())?;
        if !expected.contains(&&current) {
            return Ok(Replaced::Found(current));
        }
        handle.write(value)?;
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

/// An open process. Closed when dropped.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from `OpenProcess`, is owned by this value
        // and is closed exactly once.
        unsafe { CloseHandle(self.0) };
    }
}

impl Handle {
    /// Opens whatever process has `pid`, always with the right to query it.
    fn open(pid: u32, access: u32) -> Result<Self, ProcessError> {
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

    /// Opens `process`, and only that process: not one that has exited, and
    /// not a later one with the same id.
    fn of(process: ProcessKey, access: u32) -> Result<Self, ProcessError> {
        // With the right to wait where it is granted. A process may refuse
        // that one right and still grant the rest.
        let handle = match Self::open(process.pid, access | PROCESS_SYNCHRONIZE) {
            Err(ProcessError::Denied) => Self::open(process.pid, access)?,
            opened => opened?,
        };
        if handle.created()? != process.created || !handle.is_running()? {
            return Err(ProcessError::Gone);
        }
        Ok(handle)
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
        Ok(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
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

    /// The full path of the executable, in the form paths usually have
    /// (`C:\Games\game.exe`); `None` when Windows will not say.
    fn image(&self) -> Option<String> {
        let mut path = vec![0u16; 512];
        loop {
            let mut length = u32::try_from(path.len()).unwrap_or(u32::MAX);
            // SAFETY: the handle is open with the right to query, `path` is
            // valid for writes of `length` units, which is no more than it
            // holds, and `length` is valid for a read and a write.
            let ok = unsafe {
                QueryFullProcessImageNameW(
                    self.0,
                    PROCESS_NAME_WIN32,
                    path.as_mut_ptr(),
                    &raw mut length,
                )
            };
            if ok != 0 {
                // On success `length` is what was written, without the
                // terminator.
                return Some(String::from_utf16_lossy(path.get(..length as usize)?));
            }
            // SAFETY: the function has no preconditions.
            let too_small = unsafe { GetLastError() } == ERROR_INSUFFICIENT_BUFFER;
            if !too_small || path.len() >= LONGEST_PATH {
                return None;
            }
            path.resize(LONGEST_PATH, 0);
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
        let image = std::path::PathBuf::from(details.image.unwrap());
        assert!(image.is_absolute(), "{}", image.display());
        assert_eq!(image.file_name(), own.file_name());
        assert!(details.session.is_some());
        assert_eq!(details.session, session_of(std::process::id()));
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
    }

    #[test]
    fn priority_classes_map_onto_the_windows_values_and_back() {
        for class in PriorityClass::ALL {
            assert_eq!(class_of(value_of(class)), Some(class));
        }
        assert_eq!(class_of(0), None);
    }
}
