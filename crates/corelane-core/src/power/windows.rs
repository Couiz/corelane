//! Asks Windows for its power configuration. Everything here reads, and
//! nothing is opened for more than reading.

use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{ERROR_INVALID_DATA, ERROR_SUCCESS, GetLastError, LocalFree};
use windows_sys::Win32::System::Power::{
    GetSystemPowerStatus, PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex,
    SYSTEM_POWER_STATUS,
};
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows_sys::core::GUID;

use super::layout::{self, Id};
use super::{CoreParking, Reading, Shares, Supply, Unread};

/// What the power configuration of this machine says of parking cores.
///
/// A plan's own share is asked of Windows the way it documents. What the
/// profile named `GameMode` puts in its place, and which plan is laid over
/// the active one, are read from the registry, where Windows keeps them
/// without documenting it. Each is read apart from the others, and what
/// could not be read is in the part it belongs to, with the reason.
pub fn core_parking() -> CoreParking {
    let active = active_plan();
    let reading = |supply| Reading {
        plan: match active {
            Ok(plan) => shares(plan, supply),
            // Without the plan there is nothing to ask either share of.
            Err(unread) => Shares {
                own: Err(unread),
                game_mode: Err(unread),
            },
        },
        overlay: overlay(supply).map(|plan| plan.map(|plan| shares(plan, supply))),
    };
    CoreParking {
        supply: supply(),
        ac: reading(Supply::Ac),
        battery: reading(Supply::Battery),
    }
}

/// Text as Windows takes it.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// What Windows names by `id`, as its functions take it.
fn guid(id: Id) -> GUID {
    GUID::from_u128(id.0)
}

/// What the machine runs on, `None` where Windows does not know.
fn supply() -> Result<Option<Supply>, u32> {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status` is valid for a write of the structure the function
    // fills in.
    if unsafe { GetSystemPowerStatus(&raw mut status) } == 0 {
        // SAFETY: the function only reads this thread's last error.
        return Err(unsafe { GetLastError() });
    }
    Ok(layout::supply(status.ACLineStatus))
}

/// The power plan that is active.
fn active_plan() -> Result<Id, Unread> {
    let mut plan: *mut GUID = null_mut();
    // SAFETY: no key is the documented way to ask about the plans of this
    // machine, and `plan` is valid for a write of a pointer.
    let code = unsafe { PowerGetActiveScheme(null_mut(), &raw mut plan) };
    if code != ERROR_SUCCESS {
        return Err(Unread::Os(code));
    }
    // Windows does not say that it succeeds without a plan. Should it,
    // that is no answer, and not one to read through.
    if plan.is_null() {
        return Err(Unread::Os(ERROR_INVALID_DATA));
    }
    // SAFETY: Windows said it left a pointer to an identifier it
    // allocated, which is not null and is still allocated; the read asks
    // for no alignment.
    let active = unsafe { plan.read_unaligned() };
    // SAFETY: the identifier was allocated by `PowerGetActiveScheme`,
    // which documents `LocalFree` as how it is freed, and it is not used
    // again.
    unsafe { LocalFree(plan.cast::<c_void>()) };
    Ok(Id(u128::from(active.data1) << 96
        | u128::from(active.data2) << 80
        | u128::from(active.data3) << 64
        | u128::from(u64::from_be_bytes(active.data4))))
}

/// What `plan` says for `supply`: its own share, and what the profile
/// named `GameMode` puts in its place. Neither depends on the other.
fn shares(plan: Id, supply: Supply) -> Shares {
    Shares {
        own: own_share(plan, supply).and_then(layout::percent),
        game_mode: profile_share(plan, supply)
            .and_then(|share| share.map(layout::percent).transpose()),
    }
}

/// The share `plan` itself has for `supply`, as Windows gives it.
fn own_share(plan: Id, supply: Supply) -> Result<u32, Unread> {
    let read = match supply {
        Supply::Ac => PowerReadACValueIndex,
        Supply::Battery => PowerReadDCValueIndex,
    };
    let (plan, subgroup, setting) = (guid(plan), guid(Id::PROCESSOR), guid(Id::MINIMUM));
    let mut share: u32 = 0;
    // SAFETY: no key asks about the plans of this machine, the three
    // identifiers are valid for reads, and `share` is valid for a write.
    let code = unsafe {
        read(
            null_mut(),
            &raw const plan,
            &raw const subgroup,
            &raw const setting,
            &raw mut share,
        )
    };
    // Whatever is not success is no answer here: a plan has a share.
    if code == ERROR_SUCCESS {
        Ok(share)
    } else {
        Err(Unread::Os(code))
    }
}

/// The share the profile named `GameMode` has under `plan` for `supply`,
/// where the registry holds it under a name the power service goes by;
/// `None` if it holds none there.
fn profile_share(plan: Id, supply: Supply) -> Result<Option<u32>, Unread> {
    let key = layout::profile_key(plan);
    layout::first(&layout::profile_values(supply), |name| {
        number_at(&key, name)
    })
}

/// The plan Windows has on record as laid over the active one on
/// `supply`; `None` if it has none, which it also says by naming a plan
/// that is all zeros.
fn overlay(supply: Supply) -> Result<Option<Id>, Unread> {
    let found = layout::first(&layout::overlay_places(supply), |(key, name)| {
        plan_at(key, name)
    })?;
    Ok(found.filter(|plan| *plan != Id::NONE))
}

/// The 32-bit number that the machine's part of the registry holds as
/// `name` in `key`; `None` if either is not there.
fn number_at(key: &str, name: &str) -> Result<Option<u32>, Unread> {
    let (key, name) = (wide(key), wide(name));
    let mut value: u32 = 0;
    let mut bytes = layout::NUMBER_BYTES;
    // SAFETY: the two names end with a NUL, `value` is valid for a write
    // of `bytes` bytes, and only a value of that size is asked for. The
    // function opens the key for reading a value and closes it again.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut value).cast::<c_void>(),
            &raw mut bytes,
        )
    };
    layout::number(code, value, bytes)
}

/// The plan that the machine's part of the registry names as `name` in
/// `key`; `None` if either is not there.
fn plan_at(key: &str, name: &str) -> Result<Option<Id>, Unread> {
    /// More than an identifier takes, in braces and with its NUL.
    const UNITS: usize = 64;
    #[expect(clippy::cast_possible_truncation, reason = "a few bytes")]
    const BYTES: u32 = (UNITS * size_of::<u16>()) as u32;

    let (key, name) = (wide(key), wide(name));
    let mut text = [0u16; UNITS];
    let mut bytes = BYTES;
    // SAFETY: the two names end with a NUL, `text` is valid for a write of
    // `bytes` bytes, and Windows writes no more than that: text that does
    // not fit is an error. The function opens the key for reading a value
    // and closes it again.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            text.as_mut_ptr().cast::<c_void>(),
            &raw mut bytes,
        )
    };
    // No more of the buffer than Windows says it wrote, which is never
    // more than it was given.
    let written = (bytes as usize / size_of::<u16>()).min(UNITS);
    layout::plan_named(code, &text[..written])
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_UNSUPPORTED_TYPE};

    use super::*;

    /// A key every Windows has, with a number and with text in it.
    const VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

    #[test]
    fn the_codes_and_sizes_are_the_ones_windows_has() {
        assert_eq!(layout::SUCCESS, ERROR_SUCCESS);
        assert_eq!(layout::NOT_FOUND, ERROR_FILE_NOT_FOUND);
        assert_eq!(layout::NUMBER_BYTES as usize, size_of::<u32>());
    }

    #[test]
    fn an_identifier_is_what_windows_takes_it_for() {
        let made = guid(Id::GAME_MODE);
        assert_eq!(made.data1, 0xd414_0c81);
        assert_eq!(made.data2, 0xebba);
        assert_eq!(made.data3, 0x4e60);
        assert_eq!(made.data4, [0x85, 0x61, 0x69, 0x18, 0x29, 0x03, 0x59, 0xcd]);
    }

    #[test]
    fn the_registry_gives_a_number_or_nothing_or_why_not() {
        // Windows 10 and 11 both have 10 here.
        assert_eq!(
            number_at(VERSION, "CurrentMajorVersionNumber"),
            Ok(Some(10))
        );
        assert_eq!(number_at(VERSION, "corelane-no-such-value"), Ok(None));
        assert_eq!(
            number_at(
                r"SOFTWARE\corelane-no-such-key",
                "CurrentMajorVersionNumber"
            ),
            Ok(None)
        );
        // Text is not taken for a number, nor for no number.
        assert_eq!(
            number_at(VERSION, "CurrentBuild"),
            Err(Unread::Os(ERROR_UNSUPPORTED_TYPE))
        );
    }

    #[test]
    fn the_registry_names_a_plan_or_nothing_or_why_not() {
        assert_eq!(plan_at(VERSION, "corelane-no-such-value"), Ok(None));
        assert_eq!(
            plan_at(r"SOFTWARE\corelane-no-such-key", "CurrentBuild"),
            Ok(None)
        );
        // Text that names no plan, and a number, are neither a plan nor
        // the lack of one.
        assert_eq!(plan_at(VERSION, "CurrentBuild"), Err(Unread::NotAPlan));
        assert_eq!(
            plan_at(VERSION, "CurrentMajorVersionNumber"),
            Err(Unread::Os(ERROR_UNSUPPORTED_TYPE))
        );
    }

    #[test]
    fn this_machine_can_be_asked() {
        // What it answers is up to the machine, and so is whether it
        // answers at all: asking must not be what fails.
        let parking = core_parking();
        let _ = parking.in_every_case(|shares| shares.own.is_ok());
        for supply in [Supply::Ac, Supply::Battery] {
            // A plan Windows knows nothing of has no share, and none is
            // made up for it; nor is one for the profile under it.
            let unknown = shares(Id(0x1111_1111_2222_3333_4444_5555_5555_5555), supply);
            assert!(matches!(unknown.own, Err(Unread::Os(_))), "{unknown:?}");
            assert_eq!(unknown.game_mode, Ok(None));
        }
    }
}
