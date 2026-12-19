//! Where Windows keeps what is read of its power configuration, and what
//! its answers come to.
//!
//! Windows documents the setting and the functions that read a plan's own
//! value of it. It does not document where a processor power profile's
//! value is kept, nor where the plan laid over the active one is. Those
//! were read from the registry of Windows 11 build 26300 and, where a
//! comment says so, from the code of its power service (`umpo.dll`); they
//! are what this file holds, so that a Windows that keeps them elsewhere
//! needs a change here and nowhere else.
//!
//! One thing the service goes by cannot be read from here at all: a table
//! of values it holds in memory, which it looks in when the registry has
//! no value for a profile under the two names read here. So a value found
//! under one of the two is what the service goes by, and finding none says
//! nothing about what it goes by. `powercfg /queryprofile scheme_current
//! profile_gamemode CPMINCORES` asks the service itself, which is how to
//! check a reading against Windows; Microsoft's page of `powercfg`'s
//! options has the command, and `powercfg /?` does not list it.

use std::fmt;

use super::{Supply, Unread};

/// Windows' code for a call that worked.
pub(super) const SUCCESS: u32 = 0;

/// Windows' code for a key or a value that is not there.
pub(super) const NOT_FOUND: u32 = 2;

/// How many bytes a 32-bit number takes.
pub(super) const NUMBER_BYTES: u32 = 4;

/// What Windows names a power plan, a setting or a profile by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Id(pub(super) u128);

impl Id {
    /// The settings of a plan that are about the processor.
    pub(super) const PROCESSOR: Self = Self(0x5453_3251_82be_4824_96c1_47b6_0b74_0d00);

    /// The setting for the share of the logical processors that stays
    /// unparked, which `powercfg` calls `CPMINCORES`.
    pub(super) const MINIMUM: Self = Self(0x0cc5_b647_c1df_4637_891a_dec3_5c31_8583);

    /// Windows' processor power profile named `GameMode`.
    pub(super) const GAME_MODE: Self = Self(0xd414_0c81_ebba_4e60_8561_6918_2903_59cd);

    /// What Windows writes where a plan could be named and none is.
    pub(super) const NONE: Self = Self(0);

    /// Reads an identifier as Windows writes one, with or without braces
    /// around it.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let text = text
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
            .unwrap_or(text);
        let mut value: u128 = 0;
        let mut digits = 0;
        for (at, character) in text.chars().enumerate() {
            if matches!(at, 8 | 13 | 18 | 23) {
                if character != '-' {
                    return None;
                }
                continue;
            }
            value = value << 4 | u128::from(character.to_digit(16)?);
            digits += 1;
        }
        (digits == 32).then_some(Self(value))
    }
}

impl fmt::Display for Id {
    /// As the registry has it in the names of its keys: in lower case,
    /// without braces.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = self.0;
        write!(
            f,
            "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
            value >> 96,
            (value >> 80) & 0xffff,
            (value >> 64) & 0xffff,
            (value >> 48) & 0xffff,
            value & 0xffff_ffff_ffff
        )
    }
}

/// The key Windows keeps its power configuration under, among what the
/// registry holds for the machine.
const POWER: &str = r"SYSTEM\CurrentControlSet\Control\Power";

/// The key under it that holds the plans, and says which one is active.
const PLANS: &str = r"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes";

/// The key that holds what the profile named `GameMode` puts in the place
/// of `plan`'s share of unparked logical processors, where the registry
/// holds that.
pub(super) fn profile_key(plan: Id) -> String {
    format!(
        r"{POWER}\PowerSettings\{}\{}\{}\{plan}",
        Id::PROCESSOR,
        Id::MINIMUM,
        Id::GAME_MODE
    )
}

/// The names that key can hold the share for `supply` under, in the order
/// the power service looks for them: one the service writes over what the
/// machine was provisioned with when a profile is given a value, and what
/// the machine was provisioned with.
///
/// The provisioned one is what the machine this was written on has, and
/// what `powercfg /queryprofile` shows there. The other one, and the
/// order, are from the code of the service, which was read and not watched
/// at work. By that code the service looks next in a table it holds in
/// memory, and only then for a third name in this key. The table cannot be
/// read from here, so a value under the third name is not known to be the
/// one the service goes by, and the name is not looked for.
pub(super) fn profile_values(supply: Supply) -> [&'static str; 2] {
    match supply {
        Supply::Ac => ["OverrideACSettingIndex", "ProvAcSettingIndex"],
        Supply::Battery => ["OverrideDCSettingIndex", "ProvDcSettingIndex"],
    }
}

/// Where the plan that is laid over the active one on `supply` is named,
/// each a key and a value in it, in the order the power service looks: the
/// one chosen for that supply, the one chosen for both, then what the
/// machine was set up with, again for that supply and for both. It is
/// through such a plan that Windows keeps the power mode chosen in
/// Settings; Microsoft used to call it an overlay.
///
/// From the code of the service, which was read and not watched at work:
/// the machine this was written on has none of the four. What is named
/// there is what is on record. Whether Windows has it in force just now
/// is not in the registry.
///
/// Microsoft documents `PowerGetUserConfiguredACPowerMode` and its like
/// for battery power for the mode the user chose, with the identifiers
/// that are found here. They are not used: `windows-sys` does not have
/// them, and a program that imports a function is not started at all by
/// a Windows that lacks it, which not every Windows 11 is known to have.
pub(super) fn overlay_places(supply: Supply) -> [(&'static str, &'static str); 4] {
    match supply {
        Supply::Ac => [
            (PLANS, "ActiveOverlayAcPowerScheme"),
            (PLANS, "ActiveOverlayPowerScheme"),
            (POWER, "DefaultOverlayAcPowerScheme"),
            (POWER, "DefaultOverlayPowerScheme"),
        ],
        Supply::Battery => [
            (PLANS, "ActiveOverlayDcPowerScheme"),
            (PLANS, "ActiveOverlayPowerScheme"),
            (POWER, "DefaultOverlayDcPowerScheme"),
            (POWER, "DefaultOverlayPowerScheme"),
        ],
    }
}

/// What Windows' answer about a number in the registry comes to: the code
/// it gave when it was asked for a value that is a 32-bit number, what it
/// left where the value goes, and how many bytes it says it wrote there. A
/// value that is not there is `None`; one of another type is among what
/// Windows gives a code for.
pub(super) fn number(code: u32, value: u32, bytes: u32) -> Result<Option<u32>, Unread> {
    match code {
        SUCCESS if bytes == NUMBER_BYTES => Ok(Some(value)),
        // Fewer bytes leave some of what was there before the call, and
        // that is not a number Windows gave.
        SUCCESS => Err(Unread::NotFourBytes(bytes)),
        NOT_FOUND => Ok(None),
        code => Err(Unread::Os(code)),
    }
}

/// A share of the logical processors, in percent, out of a number Windows
/// gave for one.
pub(super) fn percent(value: u32) -> Result<u8, Unread> {
    u8::try_from(value)
        .ok()
        .filter(|share| *share <= 100)
        .ok_or(Unread::NotAPercentage(value))
}

/// What Windows' answer about a plan named in the registry comes to: the
/// code it gave when it was asked for a value that is text, and the text
/// it left, which ends at its first NUL. A value that is not there is
/// `None`.
pub(super) fn plan_named(code: u32, text: &[u16]) -> Result<Option<Id>, Unread> {
    match code {
        SUCCESS => {
            let end = text.iter().position(|unit| *unit == 0);
            let text = String::from_utf16(&text[..end.unwrap_or(text.len())])
                .map_err(|_| Unread::NotAPlan)?;
            Id::parse(&text).map(Some).ok_or(Unread::NotAPlan)
        }
        NOT_FOUND => Ok(None),
        code => Err(Unread::Os(code)),
    }
}

/// What the first of `places` that holds something holds, going through
/// them in order. A place that could not be read ends the search: what is
/// in it is not known, so neither is whether a later one counts.
pub(super) fn first<P: Copy, T>(
    places: &[P],
    mut read: impl FnMut(P) -> Result<Option<T>, Unread>,
) -> Result<Option<T>, Unread> {
    for place in places {
        if let Some(found) = read(*place)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// The supply Windows names by `line`, as it reports the state of the AC
/// line: 0 for off, 1 for on. Anything else, which is 255 where Windows
/// does not know, is `None`.
pub(super) fn supply(line: u8) -> Option<Supply> {
    match line {
        0 => Some(Supply::Battery),
        1 => Some(Supply::Ac),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BALANCED: Id = Id(0x381b_4222_f694_41f0_9685_ff5b_b260_df2e);

    #[test]
    fn an_identifier_is_read_as_windows_writes_it() {
        let text = "381b4222-f694-41f0-9685-ff5bb260df2e";
        assert_eq!(Id::parse(text), Some(BALANCED));
        assert_eq!(BALANCED.to_string(), text);
        // In capitals and in braces, as some places have it.
        assert_eq!(
            Id::parse("{381B4222-F694-41F0-9685-FF5BB260DF2E}"),
            Some(BALANCED)
        );
        // Leading zeros are kept when it is written.
        assert_eq!(
            Id::MINIMUM.to_string(),
            "0cc5b647-c1df-4637-891a-dec35c318583"
        );
        assert_eq!(
            Id::parse("00000000-0000-0000-0000-000000000000"),
            Some(Id::NONE)
        );
        assert_eq!(Id::NONE.to_string(), "00000000-0000-0000-0000-000000000000");

        for wrong in [
            "",
            "381b4222",
            "381b4222-f694-41f0-9685-ff5bb260df2",
            "381b4222-f694-41f0-9685-ff5bb260df2e0",
            "381b4222f694-41f0-9685-ff5bb260df2e0",
            "381b4222-f694-41f0-9685-ff5bb260dg2e",
            "{381b4222-f694-41f0-9685-ff5bb260df2e",
            "381b4222-f694-41f0-9685-ff5bb260df2e}",
            " 381b4222-f694-41f0-9685-ff5bb260df2e",
            "381b4222-f694-41f0-9685-ff5bb260df2\u{e9}",
        ] {
            assert_eq!(Id::parse(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn the_profile_is_looked_for_where_windows_keeps_it() {
        // As the registry of the machine this was written on has it.
        assert_eq!(
            profile_key(BALANCED),
            "SYSTEM\\CurrentControlSet\\Control\\Power\\PowerSettings\\\
             54533251-82be-4824-96c1-47b60b740d00\\\
             0cc5b647-c1df-4637-891a-dec35c318583\\\
             d4140c81-ebba-4e60-8561-6918290359cd\\\
             381b4222-f694-41f0-9685-ff5bb260df2e"
        );
        // What was written over the provisioned value comes first. What
        // the service looks for only after a table that cannot be read
        // from here is not looked for: it may not be what counts.
        assert_eq!(
            profile_values(Supply::Ac),
            ["OverrideACSettingIndex", "ProvAcSettingIndex"]
        );
        assert_eq!(
            profile_values(Supply::Battery),
            ["OverrideDCSettingIndex", "ProvDcSettingIndex"]
        );
    }

    #[test]
    fn the_plan_laid_over_the_active_one_is_looked_for_in_windows_order() {
        let plans = r"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes";
        let power = r"SYSTEM\CurrentControlSet\Control\Power";
        assert_eq!(
            overlay_places(Supply::Ac),
            [
                (plans, "ActiveOverlayAcPowerScheme"),
                (plans, "ActiveOverlayPowerScheme"),
                (power, "DefaultOverlayAcPowerScheme"),
                (power, "DefaultOverlayPowerScheme"),
            ]
        );
        assert_eq!(
            overlay_places(Supply::Battery),
            [
                (plans, "ActiveOverlayDcPowerScheme"),
                (plans, "ActiveOverlayPowerScheme"),
                (power, "DefaultOverlayDcPowerScheme"),
                (power, "DefaultOverlayPowerScheme"),
            ]
        );
    }

    #[test]
    fn a_number_is_there_or_not_or_not_known() {
        assert_eq!(number(SUCCESS, 50, 4), Ok(Some(50)));
        assert_eq!(number(SUCCESS, 0, 4), Ok(Some(0)));
        // Not there, whatever was in the place for the value.
        assert_eq!(number(NOT_FOUND, 0, 4), Ok(None));
        assert_eq!(number(NOT_FOUND, 50, 0), Ok(None));
        // One that may not be read, or is not a number, is not known: it
        // is neither there nor missing, and no number is made up for it.
        for code in [5, 1630] {
            assert_eq!(number(code, 0, 4), Err(Unread::Os(code)));
            assert_eq!(number(code, 50, 4), Err(Unread::Os(code)));
        }
    }

    #[test]
    fn a_number_windows_did_not_write_all_of_is_not_one() {
        // What is in the place for the value is then partly what was
        // there before, however much like a percentage it looks.
        for bytes in [0, 1, 2, 3, 5, 8] {
            assert_eq!(
                number(SUCCESS, 50, bytes),
                Err(Unread::NotFourBytes(bytes)),
                "{bytes}"
            );
        }
    }

    #[test]
    fn a_share_is_a_percentage_or_nothing() {
        assert_eq!(percent(0), Ok(0));
        assert_eq!(percent(50), Ok(50));
        assert_eq!(percent(100), Ok(100));
        for nonsense in [101, 255, 256, 356, u32::MAX] {
            assert_eq!(percent(nonsense), Err(Unread::NotAPercentage(nonsense)));
        }
    }

    #[test]
    fn a_plan_is_named_or_not_or_not_known() {
        let wide = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        let named = wide("381b4222-f694-41f0-9685-ff5bb260df2e");
        assert_eq!(plan_named(SUCCESS, &named), Ok(Some(BALANCED)));
        // The text ends at its first NUL, whatever follows in the buffer.
        let mut buffer = named.clone();
        buffer.extend([0, u16::from(b'x'), 0]);
        assert_eq!(plan_named(SUCCESS, &buffer), Ok(Some(BALANCED)));
        // No plan, said in so many words, is still an answer.
        let none = wide("00000000-0000-0000-0000-000000000000");
        assert_eq!(plan_named(SUCCESS, &none), Ok(Some(Id::NONE)));

        assert_eq!(plan_named(NOT_FOUND, &named), Ok(None));
        assert_eq!(plan_named(NOT_FOUND, &[]), Ok(None));
        for code in [5, 234, 1630] {
            assert_eq!(plan_named(code, &named), Err(Unread::Os(code)));
        }
        // Text that names no plan is not taken for "none".
        assert_eq!(plan_named(SUCCESS, &[]), Err(Unread::NotAPlan));
        assert_eq!(plan_named(SUCCESS, &[0]), Err(Unread::NotAPlan));
        assert_eq!(
            plan_named(SUCCESS, &wide("balanced")),
            Err(Unread::NotAPlan)
        );
        // Half a character is not text.
        assert_eq!(plan_named(SUCCESS, &[0xd800]), Err(Unread::NotAPlan));
    }

    #[test]
    fn the_first_place_that_holds_something_is_taken() {
        let places = ["a", "b", "c"];
        let mut asked = Vec::new();
        let found = first(&places, |place| {
            asked.push(place);
            Ok((place == "b").then_some(7))
        });
        assert_eq!(found, Ok(Some(7)));
        // Nothing after it is looked at.
        assert_eq!(asked, ["a", "b"]);

        assert_eq!(first(&places, |_| Ok(None::<u32>)), Ok(None));
        assert_eq!(first(&[] as &[&str], |_| Ok(Some(1))), Ok(None));
    }

    #[test]
    fn a_place_that_could_not_be_read_is_not_passed_over() {
        let places = ["a", "b", "c"];
        let mut asked = Vec::new();
        let found = first(&places, |place| {
            asked.push(place);
            match place {
                "a" => Ok(None),
                "b" => Err(Unread::Os(5)),
                _ => Ok(Some(7)),
            }
        });
        assert_eq!(found, Err(Unread::Os(5)));
        assert_eq!(asked, ["a", "b"]);
    }

    #[test]
    fn the_supply_is_what_windows_says_of_the_ac_line() {
        assert_eq!(supply(0), Some(Supply::Battery));
        assert_eq!(supply(1), Some(Supply::Ac));
        // Windows does not know, or says something it does not document.
        assert_eq!(supply(255), None);
        assert_eq!(supply(2), None);
    }
}
