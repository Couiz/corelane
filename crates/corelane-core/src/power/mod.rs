//! What Windows' power configuration says of parking cores.
//!
//! A power plan says what share of the logical processors Windows keeps
//! unparked, in percent. At 100 its core parking is switched off; below
//! that it may park the rest. Windows also has processor power profiles,
//! which put values of their own in the place of the plan's while they are
//! in force. One of them is named `GameMode`, and Microsoft documents it
//! as enabled when Game Mode is switched on and a game is being played. So
//! a plan that parks nothing can still have cores parked for a game.
//! Whether it does is read here from the power configuration itself, and
//! is not taken from which services run.
//!
//! What is read, and what is not:
//!
//! - One setting, the one `powercfg` calls `CPMINCORES`. For a processor
//!   whose cores differ in efficiency class Microsoft documents a second
//!   one, for the cores of class 1, and that one is not read.
//! - The plan's own share, the way Windows documents.
//! - The profile's share, from the registry, under the names the power
//!   service looks at first. After those the service looks in a table it
//!   holds in memory, which cannot be read from here. So a share that is
//!   found is the one the service goes by, and finding none does not say
//!   that the profile has none: nothing is made of that here, and the
//!   plan's own share is never taken for the profile's. `powercfg
//!   /queryprofile scheme_current profile_gamemode CPMINCORES` asks the
//!   service itself.
//! - The plan on record as laid over the active one, which is how Windows
//!   keeps the power mode chosen in Settings. Whether it is in force, and
//!   which of the two plans a profile goes by, is not known here, so
//!   neither plan is put before the other.
//!
//! corelane changes none of it. It is looked at so that someone whose
//! programs do not get to run where corelane puts them can be told why.
//!
//! What the readings come to is decided here, where no operating system is
//! needed; asking Windows is in `windows`.

use std::fmt;

// Only the half that asks Windows uses it. It is built everywhere so that
// it is tested everywhere.
#[cfg_attr(
    all(not(windows), not(test)),
    expect(dead_code, reason = "used by the half that asks Windows")
)]
mod layout;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::core_parking;

/// What a machine draws its power from. A power plan has a value of every
/// setting for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Supply {
    /// AC power.
    Ac,
    /// Its battery.
    Battery,
}

/// Why something in the power configuration is not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    /// Windows would not give it, with the code it gave. That includes a
    /// value that is there and is not a number, for which Windows has a
    /// code.
    Os(u32),
    /// Windows gave this many bytes for a number, which takes four.
    NotFourBytes(u32),
    /// It is this number, which is above 100 and so no percentage.
    NotAPercentage(u32),
    /// What is on record where a plan is named does not name one.
    NotAPlan,
}

impl fmt::Display for Unread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Os(code) => write!(f, "Windows error {code}"),
            Self::NotFourBytes(bytes) => {
                write!(f, "Windows gave {bytes} bytes for a number of four")
            }
            Self::NotAPercentage(value) => write!(f, "{value} is not a percentage"),
            Self::NotAPlan => f.write_str("what is on record names no plan"),
        }
    }
}

impl std::error::Error for Unread {}

/// What one power plan says on one supply: two shares of the logical
/// processors to keep unparked, in percent. They are read apart, and one
/// that could not be read does not take the other with it.
///
/// A share of 100 switches core parking off. Below that Windows may park
/// the rest when it sees fit, which is not to say that it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shares {
    /// The plan's own share.
    pub own: Result<u8, Unread>,
    /// What Windows' processor power profile named `GameMode` puts in its
    /// place while that profile is in force. `None` if the registry holds
    /// no such share under the plan, which does not say that Windows has
    /// none: see the [module](self).
    pub game_mode: Result<Option<u8>, Unread>,
}

/// What was read about one supply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    /// What the active power plan says. Where Windows would not say which
    /// plan that is, neither share could be read.
    pub plan: Shares,
    /// What the plan says that is on record as laid over the active one;
    /// `None` if none is on record.
    pub overlay: Result<Option<Shares>, Unread>,
}

/// What Windows' power configuration says of parking cores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreParking {
    /// What the machine runs on; `Ok(None)` where Windows does not know,
    /// and the code Windows gave where it would not say.
    pub supply: Result<Option<Supply>, u32>,
    /// What was read for AC power.
    pub ac: Reading,
    /// What was read for battery power.
    pub battery: Reading,
}

impl CoreParking {
    /// What was read for `supply`.
    pub fn on(&self, supply: Supply) -> &Reading {
        match supply {
            Supply::Ac => &self.ac,
            Supply::Battery => &self.battery,
        }
    }

    /// The supplies the machine may be running on: the one Windows names,
    /// or both where it names none.
    pub fn supplies(&self) -> &'static [Supply] {
        match self.supply {
            Ok(Some(Supply::Ac)) => &[Supply::Ac],
            Ok(Some(Supply::Battery)) => &[Supply::Battery],
            Ok(None) | Err(_) => &[Supply::Ac, Supply::Battery],
        }
    }

    /// Whether `holds` of what every plan says that may be the one in
    /// force now: on every supply the machine may be running on, the
    /// active plan and, where one is on record, the plan laid over it.
    ///
    /// So something that holds here holds whichever of them Windows goes
    /// by, and each thing to be said can be decided by what it needs
    /// alone. Where it could not be read whether a plan is on record,
    /// nothing holds: that plan might be the one that counts.
    pub fn in_every_case(&self, holds: impl Fn(&Shares) -> bool) -> bool {
        self.supplies().iter().all(|supply| {
            let reading = self.on(*supply);
            let overlay = reading.overlay.as_ref();
            holds(&reading.plan) && overlay.is_ok_and(|overlay| overlay.as_ref().is_none_or(&holds))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shares(own: u8, game_mode: Option<u8>) -> Shares {
        Shares {
            own: Ok(own),
            game_mode: Ok(game_mode),
        }
    }

    /// A reading of the active plan with no plan on record over it.
    fn alone(plan: Shares) -> Reading {
        Reading {
            plan,
            overlay: Ok(None),
        }
    }

    fn on(supply: Supply, ac: Reading, battery: Reading) -> CoreParking {
        CoreParking {
            supply: Ok(Some(supply)),
            ac,
            battery,
        }
    }

    /// Whether the plan's own share allows core parking.
    fn own_below_100(shares: &Shares) -> bool {
        matches!(shares.own, Ok(share) if share < 100)
    }

    /// Whether the profile's share is known to allow core parking.
    fn profile_below_100(shares: &Shares) -> bool {
        matches!(shares.game_mode, Ok(Some(share)) if share < 100)
    }

    #[test]
    fn what_holds_is_asked_of_the_supply_in_use() {
        let ac = alone(shares(100, Some(50)));
        let battery = alone(shares(10, None));
        let plugged = on(Supply::Ac, ac, battery);
        assert!(plugged.in_every_case(profile_below_100));
        assert!(!plugged.in_every_case(own_below_100));
        let unplugged = on(Supply::Battery, ac, battery);
        assert!(!unplugged.in_every_case(profile_below_100));
        assert!(unplugged.in_every_case(own_below_100));
        assert_eq!(plugged.on(Supply::Battery), &battery);
        assert_eq!(plugged.supplies(), [Supply::Ac]);
        assert_eq!(unplugged.supplies(), [Supply::Battery]);
    }

    #[test]
    fn a_supply_that_is_not_known_asks_it_of_both() {
        // What the machine this was written on has: the plan's own shares
        // differ, and the profile's is the same on both.
        let ac = alone(shares(100, Some(50)));
        let battery = alone(shares(10, Some(50)));
        for supply in [Ok(None), Err(31)] {
            let unknown = CoreParking {
                supply,
                ac,
                battery,
            };
            assert_eq!(unknown.supplies(), [Supply::Ac, Supply::Battery]);
            // What both agree on holds, although they differ elsewhere.
            assert!(unknown.in_every_case(profile_below_100));
            assert!(!unknown.in_every_case(own_below_100));
        }
    }

    #[test]
    fn a_plan_on_record_over_the_active_one_is_asked_as_well() {
        let over = |plan, overlay| {
            let reading = Reading {
                plan,
                overlay: Ok(Some(overlay)),
            };
            on(Supply::Ac, reading, alone(shares(100, None)))
        };
        // Neither is put before the other: it holds if it holds of both,
        // whatever else they differ in.
        let both = over(shares(100, Some(50)), shares(10, Some(25)));
        assert!(both.in_every_case(profile_below_100));
        assert!(!both.in_every_case(own_below_100));
        let one = over(shares(100, Some(50)), shares(100, None));
        assert!(!one.in_every_case(profile_below_100));
        let other = over(shares(100, None), shares(100, Some(50)));
        assert!(!other.in_every_case(profile_below_100));
    }

    #[test]
    fn nothing_holds_where_a_plan_on_record_could_not_be_told() {
        let reading = Reading {
            plan: shares(10, Some(50)),
            overlay: Err(Unread::NotAPlan),
        };
        let parking = on(Supply::Ac, reading, alone(shares(10, Some(50))));
        assert!(!parking.in_every_case(own_below_100));
        assert!(!parking.in_every_case(profile_below_100));
        assert!(!parking.in_every_case(|_| true));
        // On the other supply it is known that there is none.
        let unplugged = CoreParking {
            supply: Ok(Some(Supply::Battery)),
            ..parking
        };
        assert!(unplugged.in_every_case(own_below_100));
    }

    #[test]
    fn a_share_that_could_not_be_read_takes_only_what_needs_it() {
        let own_unread = Shares {
            own: Err(Unread::Os(5)),
            game_mode: Ok(Some(50)),
        };
        let parking = on(Supply::Ac, alone(own_unread), alone(own_unread));
        assert!(parking.in_every_case(profile_below_100));
        assert!(!parking.in_every_case(own_below_100));

        let profile_unread = Shares {
            own: Ok(10),
            game_mode: Err(Unread::NotFourBytes(2)),
        };
        let parking = on(Supply::Ac, alone(profile_unread), alone(profile_unread));
        assert!(parking.in_every_case(own_below_100));
        assert!(!parking.in_every_case(profile_below_100));
    }

    #[test]
    fn why_something_is_not_known_is_said_in_words() {
        assert_eq!(Unread::Os(5).to_string(), "Windows error 5");
        assert_eq!(
            Unread::NotFourBytes(2).to_string(),
            "Windows gave 2 bytes for a number of four"
        );
        assert_eq!(
            Unread::NotAPercentage(250).to_string(),
            "250 is not a percentage"
        );
        assert_eq!(
            Unread::NotAPlan.to_string(),
            "what is on record names no plan"
        );
    }
}
