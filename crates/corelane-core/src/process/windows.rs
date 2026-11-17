//! [`Processes`] on Windows.
//!
//! Every operation opens the process, checks that it is the one that was
//! meant, does one thing and closes it again. A handle keeps a process id
//! from being reused, so between the check and the change the id cannot move
//! to another process.
//!
//! The access rights asked for are the narrowest that do the job. Reading
//! and CPU Sets need only the "limited" rights, which software guarding a
//! process (an anti-cheat driver, for example) is least likely to object to.

use std::ptr::null;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER, FILETIME,
    GetLastError, HANDLE, STILL_ACTIVE,
};
use windows_sys::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetExitCodeProcess, GetPriorityClass,
    GetProcessAffinityMask, GetProcessDefaultCpuSets, GetProcessTimes, HIGH_PRIORITY_CLASS,
    IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_INFORMATION, PROCESS_SET_LIMITED_INFORMATION, REALTIME_PRIORITY_CLASS,
    SetPriorityClass, SetProcessAffinityMask, SetProcessDefaultCpuSets,
};

use super::{PriorityClass, ProcessError, ProcessKey, Processes, Property, Value};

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
}

impl Processes for System {
    fn read(&self, process: ProcessKey, property: Property) -> Result<Value, ProcessError> {
        let handle = Handle::of(process, PROCESS_QUERY_LIMITED_INFORMATION)?;
        match property {
            Property::CpuSets => handle.cpu_sets().map(Value::cpu_sets),
            Property::Affinity => handle.affinity().map(Value::Affinity),
            Property::Priority => handle.priority().map(Value::Priority),
        }
    }

    fn write(&self, process: ProcessKey, value: &Value) -> Result<(), ProcessError> {
        match value {
            Value::CpuSets(ids) => {
                Handle::of(process, PROCESS_SET_LIMITED_INFORMATION)?.set_cpu_sets(ids)
            }
            Value::Affinity(mask) => {
                Handle::of(process, PROCESS_SET_INFORMATION)?.set_affinity(*mask)
            }
            Value::Priority(class) => {
                Handle::of(process, PROCESS_SET_INFORMATION)?.set_priority(*class)
            }
        }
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
        let handle = Self::open(process.pid, access)?;
        if handle.created()? != process.created || !handle.is_running()? {
            return Err(ProcessError::Gone);
        }
        Ok(handle)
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

    /// A process that has exited stays openable for as long as anyone holds
    /// a handle to it.
    fn is_running(&self) -> Result<bool, ProcessError> {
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

    fn affinity(&self) -> Result<u64, ProcessError> {
        let (mut process, mut system) = (0usize, 0usize);
        // SAFETY: the handle is open with the right to query, and both
        // pointers are valid for writes.
        if unsafe { GetProcessAffinityMask(self.0, &raw mut process, &raw mut system) } == 0 {
            return Err(last_error());
        }
        // Windows reports zero for a process spread over several processor
        // groups, where one mask cannot describe where it runs.
        match u64::try_from(process) {
            Ok(mask) if mask != 0 => Ok(mask),
            _ => Err(ProcessError::Unsupported),
        }
    }

    fn set_affinity(&self, mask: u64) -> Result<(), ProcessError> {
        let mask = usize::try_from(mask).map_err(|_| ProcessError::Unsupported)?;
        // SAFETY: the call takes no pointers.
        if unsafe { SetProcessAffinityMask(self.0, mask) } != 0 {
            return Ok(());
        }
        Err(match last_error() {
            // A mask that is empty or names processors the machine lacks.
            ProcessError::Os(ERROR_INVALID_PARAMETER) => ProcessError::Unsupported,
            error => error,
        })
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
    use crate::testing::{CHILD, Target, two_processors};

    /// Not a test of anything: when started by [`Target::start`], this is
    /// the process the other tests read and change. It waits until its
    /// standard input closes, which happens when the test that started it
    /// ends.
    #[test]
    fn child_that_waits_to_be_changed() {
        if std::env::var_os(CHILD).is_some() {
            let _ = std::io::stdin().read_to_end(&mut Vec::new());
        }
    }

    #[test]
    fn a_new_process_has_no_cpu_sets_and_takes_and_returns_them() {
        let target = Target::start();
        let (ids, _) = two_processors();
        let none = Value::cpu_sets([]);
        let some = Value::cpu_sets(ids);

        assert_eq!(System.read(target.key, Property::CpuSets), Ok(none.clone()));
        assert_eq!(System.write(target.key, &some), Ok(()));
        assert_eq!(System.read(target.key, Property::CpuSets), Ok(some));
        assert_eq!(System.write(target.key, &none), Ok(()));
        assert_eq!(System.read(target.key, Property::CpuSets), Ok(none));
    }

    #[test]
    fn affinity_can_be_narrowed_and_widened_again() {
        let target = Target::start();
        let (_, mask) = two_processors();
        let before = System.read(target.key, Property::Affinity).unwrap();

        assert_eq!(System.write(target.key, &Value::Affinity(mask)), Ok(()));
        assert_eq!(
            System.read(target.key, Property::Affinity),
            Ok(Value::Affinity(mask))
        );
        assert_eq!(System.write(target.key, &before), Ok(()));
        assert_eq!(System.read(target.key, Property::Affinity), Ok(before));
    }

    #[test]
    fn an_affinity_mask_without_processors_is_unsupported() {
        let target = Target::start();
        assert_eq!(
            System.write(target.key, &Value::Affinity(0)),
            Err(ProcessError::Unsupported)
        );
    }

    #[test]
    fn priority_can_be_lowered_and_put_back() {
        let target = Target::start();
        let normal = Value::Priority(PriorityClass::Normal);
        let lower = Value::Priority(PriorityClass::BelowNormal);

        assert_eq!(
            System.read(target.key, Property::Priority),
            Ok(normal.clone())
        );
        assert_eq!(System.write(target.key, &lower), Ok(()));
        assert_eq!(System.read(target.key, Property::Priority), Ok(lower));
        assert_eq!(System.write(target.key, &normal), Ok(()));
        assert_eq!(System.read(target.key, Property::Priority), Ok(normal));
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
    }

    #[test]
    fn the_same_id_with_another_start_time_is_gone() {
        let target = Target::start();
        let impostor = ProcessKey {
            created: target.key.created + 1,
            ..target.key
        };
        assert_eq!(
            System.read(impostor, Property::Priority),
            Err(ProcessError::Gone)
        );
        assert_eq!(
            System.write(impostor, &Value::Priority(PriorityClass::BelowNormal)),
            Err(ProcessError::Gone)
        );
        // The real process was not touched.
        assert_eq!(
            System.read(target.key, Property::Priority),
            Ok(Value::Priority(PriorityClass::Normal))
        );
    }

    #[test]
    fn an_id_nobody_has_is_gone() {
        // Process ids are multiples of four; this one cannot exist.
        assert_eq!(System.key(u32::MAX), Err(ProcessError::Gone));
    }

    #[test]
    fn priority_classes_map_onto_the_windows_values_and_back() {
        for class in PriorityClass::ALL {
            assert_eq!(class_of(value_of(class)), Some(class));
        }
        assert_eq!(class_of(0), None);
    }
}
