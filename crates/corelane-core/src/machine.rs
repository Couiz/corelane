//! What else on this machine has a say in where programs run.
//!
//! corelane changes none of it. It is looked at so that someone whose
//! programs do not stay where corelane puts them can be told why.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SUCCESS, GetLastError,
};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatus, SC_HANDLE,
    SC_MANAGER_CONNECT, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_STATUS,
};

/// Whether Windows' Game Mode is on for an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameMode {
    /// The account has it switched on.
    On,
    /// The account has it switched off.
    Off,
    /// The account has no setting of its own. Windows has Game Mode on by
    /// default.
    Unset,
}

/// How a service of this machine stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    /// It is running.
    Running,
    /// It is installed, and not running.
    Stopped,
    /// There is no such service.
    Absent,
}

/// Text as Windows takes it.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Whether Game Mode is on for the account this process runs as, which is
/// where Windows keeps the setting. For a process that was given another
/// account's administrator rights, that is the other account.
///
/// # Errors
///
/// Returns the code Windows gave when the setting could not be read,
/// which includes a setting that is not a number.
pub fn game_mode() -> Result<GameMode, u32> {
    #[expect(clippy::cast_possible_truncation, reason = "four bytes")]
    const VALUE_BYTES: u32 = size_of::<u32>() as u32;

    let key = wide(r"Software\Microsoft\GameBar");
    let name = wide("AutoGameModeEnabled");
    let mut value: u32 = 0;
    let mut bytes = VALUE_BYTES;
    // SAFETY: the two names end with a NUL, `value` is valid for a write
    // of `bytes` bytes, and only a value of that size is asked for.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut value).cast::<c_void>(),
            &raw mut bytes,
        )
    };
    game_mode_from(code, value)
}

/// What Windows' answer about the setting comes to: the code it gave, and
/// the value it left when that says it has one.
fn game_mode_from(code: u32, value: u32) -> Result<GameMode, u32> {
    match code {
        ERROR_SUCCESS if value == 0 => Ok(GameMode::Off),
        ERROR_SUCCESS => Ok(GameMode::On),
        // Neither the key nor the value is there until the setting is
        // changed for the first time.
        ERROR_FILE_NOT_FOUND => Ok(GameMode::Unset),
        code => Err(code),
    }
}

/// How the service stands that AMD installs for processors with 3D V-Cache
/// on some of their cores, the 3D V-Cache Performance Optimizer.
///
/// As far as the code of one version of it was read (1.0.0.12), and it
/// was not watched at work, the service parks nothing: all it does is have
/// AMD's driver told which half of the processor is to rank first, the
/// cores without the extra cache as a rule and the ones with it while
/// Windows' power mode is the one for games. Whether cores are parked is
/// up to the power configuration, which [`crate::power`] reads, and is so
/// whether this service runs or not.
///
/// # Errors
///
/// Returns the code Windows gave when it would not say.
pub fn cache_optimizer() -> Result<Service, u32> {
    service("amd3dvcacheSvc")
}

/// A handle to the service manager or to a service, closed when dropped.
struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is open and is not used again.
        unsafe { CloseServiceHandle(self.0) };
    }
}

/// How the service called `name` stands.
fn service(name: &str) -> Result<Service, u32> {
    // SAFETY: the function only reads this thread's last error.
    let last_error = || unsafe { GetLastError() };

    // SAFETY: this machine and its usual list of services are asked for.
    let manager = unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT) };
    if manager.is_null() {
        return Err(last_error());
    }
    let manager = Handle(manager);
    let name = wide(name);
    // SAFETY: the manager is open, and the name ends with a NUL.
    let service = unsafe { OpenServiceW(manager.0, name.as_ptr(), SERVICE_QUERY_STATUS) };
    if service.is_null() {
        return not_opened(last_error());
    }
    let service = Handle(service);
    let mut status = SERVICE_STATUS::default();
    // SAFETY: the service is open for this, and `status` is valid for a
    // write.
    if unsafe { QueryServiceStatus(service.0, &raw mut status) } == 0 {
        return Err(last_error());
    }
    Ok(standing(status.dwCurrentState))
}

/// What it comes to that a service could not be opened, with the code
/// Windows gave.
fn not_opened(code: u32) -> Result<Service, u32> {
    match code {
        ERROR_SERVICE_DOES_NOT_EXIST => Ok(Service::Absent),
        code => Err(code),
    }
}

/// How a service stands that is in the state Windows gave. One that is
/// starting or stopping is not at work.
fn standing(state: u32) -> Service {
    if state == SERVICE_RUNNING {
        Service::Running
    } else {
        Service::Stopped
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_UNSUPPORTED_TYPE};
    use windows_sys::Win32::System::Services::{
        SERVICE_CONTINUE_PENDING, SERVICE_PAUSE_PENDING, SERVICE_PAUSED, SERVICE_START_PENDING,
        SERVICE_STOP_PENDING, SERVICE_STOPPED,
    };

    use super::*;

    #[test]
    fn game_mode_is_what_the_account_set_or_nothing() {
        assert_eq!(game_mode_from(ERROR_SUCCESS, 0), Ok(GameMode::Off));
        assert_eq!(game_mode_from(ERROR_SUCCESS, 1), Ok(GameMode::On));
        assert_eq!(game_mode_from(ERROR_SUCCESS, 7), Ok(GameMode::On));
        // No setting, whatever was in the place for the value.
        assert_eq!(game_mode_from(ERROR_FILE_NOT_FOUND, 0), Ok(GameMode::Unset));
        assert_eq!(game_mode_from(ERROR_FILE_NOT_FOUND, 1), Ok(GameMode::Unset));
        // A setting that is not a number, or may not be read, is not
        // known: it is neither on nor off nor missing.
        for code in [ERROR_UNSUPPORTED_TYPE, ERROR_ACCESS_DENIED] {
            assert_eq!(game_mode_from(code, 0), Err(code));
            assert_eq!(game_mode_from(code, 1), Err(code));
        }
    }

    #[test]
    fn a_service_runs_or_does_not_or_is_not_there() {
        assert_eq!(standing(SERVICE_RUNNING), Service::Running);
        for state in [
            SERVICE_STOPPED,
            SERVICE_START_PENDING,
            SERVICE_STOP_PENDING,
            SERVICE_CONTINUE_PENDING,
            SERVICE_PAUSE_PENDING,
            SERVICE_PAUSED,
        ] {
            assert_eq!(standing(state), Service::Stopped, "{state}");
        }
        assert_eq!(
            not_opened(ERROR_SERVICE_DOES_NOT_EXIST),
            Ok(Service::Absent)
        );
        // One that may not be asked about is not known to be absent.
        assert_eq!(not_opened(ERROR_ACCESS_DENIED), Err(ERROR_ACCESS_DENIED));
    }

    #[test]
    fn this_machine_can_be_asked() {
        // What it answers is up to the machine, and so is whether it
        // answers at all: asking must not be what fails.
        let _ = game_mode();
        let _ = cache_optimizer();
        // Where Windows does answer, a service that cannot be there is
        // not there, and the one every other is reached through runs.
        if let Ok(found) = service("corelane-no-such-service") {
            assert_eq!(found, Service::Absent);
        }
        if let Ok(found) = service("RpcSs") {
            assert_eq!(found, Service::Running);
        }
    }
}
