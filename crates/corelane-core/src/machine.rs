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
    /// It was switched on.
    On,
    /// It was switched off.
    Off,
    /// It was never switched either way. Windows has it on until it is
    /// switched off.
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
/// where Windows keeps the setting.
///
/// # Errors
///
/// Returns the code Windows gave when the setting could not be read.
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
/// on some of their cores, the 3D V-Cache Performance Optimizer. With Game
/// Mode on, it has Windows park the cores without the extra cache while a
/// game runs.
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
        return match last_error() {
            ERROR_SERVICE_DOES_NOT_EXIST => Ok(Service::Absent),
            code => Err(code),
        };
    }
    let service = Handle(service);
    let mut status = SERVICE_STATUS::default();
    // SAFETY: the service is open for this, and `status` is valid for a
    // write.
    if unsafe { QueryServiceStatus(service.0, &raw mut status) } == 0 {
        return Err(last_error());
    }
    // One that is starting or stopping is not at work.
    Ok(if status.dwCurrentState == SERVICE_RUNNING {
        Service::Running
    } else {
        Service::Stopped
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_mode_is_one_of_three_things() {
        // Which one is up to whoever runs this.
        let found = game_mode().unwrap();
        assert!(matches!(
            found,
            GameMode::On | GameMode::Off | GameMode::Unset
        ));
    }

    #[test]
    fn a_service_runs_or_does_not_or_is_not_there() {
        // The one every other service of Windows is reached through.
        assert_eq!(service("RpcSs"), Ok(Service::Running));
        assert_eq!(service("corelane-no-such-service"), Ok(Service::Absent));
        // Whether AMD's is there depends on the machine; asking works.
        assert!(cache_optimizer().is_ok());
    }
}
