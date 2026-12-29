use super::{Assignment, Home, Reading};

/// A fraction for the game stripe, before rounding to pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share {
    /// Time known to belong to the game on its own bank.
    pub on: u64,
    /// Game time, or all busy time if the game has no bank of its own.
    pub of: u64,
}

impl Reading {
    /// The minimum game share. A game without a delta has no share yet.
    pub fn share(&self) -> Option<Share> {
        let game = self.game.as_ref()?;
        let g = game.g?;
        Some(if game.home == Home::Both {
            Share {
                on: g.min(game.a.max),
                of: game.a.max,
            }
        } else {
            Share {
                on: g.saturating_sub(game.b.max),
                of: g,
            }
        })
    }
}

/// Evidence of a placement problem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Alert {
    /// The other bank has parked cores.
    Parked {
        /// Number of parked physical cores.
        cores: usize,
    },
    /// Game time that could not have fit on its own bank.
    Spill {
        /// Minimum percent of game time on the other bank.
        percent: u8,
    },
    /// Work other than the game on the game's bank.
    Contention {
        /// Who provably contributed, if known.
        source: Option<String>,
        /// Minimum percent of busy time attributable to that work.
        percent: u8,
    },
}

impl Alert {
    /// The bank it is about, for games that belong on `home`: upper bank
    /// zero, lower bank one.
    pub fn bank(&self, home: Home) -> usize {
        let own = home.bank().unwrap_or_default();
        if matches!(self, Self::Contention { .. }) {
            own
        } else {
            1 - own.min(1)
        }
    }
}

/// Why a check cannot be given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// At least one game process has lost its restriction.
    GameUnrestricted,
    /// A managed app could not be read.
    AppsUnknown,
    /// The placement or time could not be established.
    Inconclusive,
    /// Everything is where it should be, but the other cores were busy
    /// enough that the game's time cannot be shown to have stayed apart.
    OthersBusy,
}

/// What one interval proves.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Finding {
    /// No game, no split, or no bank the game belongs on.
    #[default]
    None,
    /// Assignments agree and at least nine tenths stayed on the game's bank.
    Kept,
    /// Evidence of trouble.
    Alert(Alert),
    /// Too little evidence.
    Unclear(Why),
}

fn percent(part: u64, total: u64) -> u8 {
    let n = (100 * u128::from(part.min(total)))
        .checked_div(u128::from(total))
        .unwrap_or_default();
    u8::try_from(n).unwrap_or_default()
}

fn matches_bank(sets: &Assignment) -> bool {
    matches!(sets,Assignment::Known{extra,..} if !extra.contains(&true))
}

/// Uses the outer bounds for time subtracted from a process and the inner
/// bounds for time a process is subtracted from. Neither can overstate proof.
pub fn judge(reading: &Reading) -> Finding {
    let (Some(_), Some(game)) = (reading.split, &reading.game) else {
        return Finding::None;
    };
    let others = match game.home {
        Home::Upper => &reading.lower,
        Home::Lower => &reading.upper,
        Home::Both => return Finding::None,
    };
    if game.game_sets == Assignment::Unrestricted {
        return Finding::Unclear(Why::GameUnrestricted);
    }
    let cores = others.iter().filter(|c| c.parked).count();
    if cores > 0 {
        return Finding::Alert(Alert::Parked { cores });
    }
    let Some(g) = game.g.filter(|g| *g > 0) else {
        return Finding::Unclear(Why::Inconclusive);
    };
    if game.inconsistent || !matches!(game.game_sets, Assignment::Known { .. }) {
        return Finding::Unclear(Why::Inconclusive);
    }
    let spilled = g.saturating_sub(game.a.max);
    if 10 * u128::from(spilled) >= u128::from(g) {
        return Finding::Alert(Alert::Spill {
            percent: percent(spilled, g),
        });
    }
    let crowd = game.a.min.saturating_sub(g);
    let proven = game.x.unwrap_or_default().saturating_sub(game.b.max);
    let source = game.app_sets.source().filter(|_| proven > 0);
    // Work that is allowed there is no trouble, unless it is shown to come
    // from a program that is not.
    let wrong = !game.shared || source.is_some();
    if wrong && game.a.min > 0 && 5 * u128::from(crowd) >= u128::from(game.a.min) {
        let percent = if source.is_some() {
            percent(proven, game.a.max)
        } else {
            percent(crowd, game.a.min)
        };
        return Finding::Alert(Alert::Contention { source, percent });
    }
    if game.app_sets == Assignment::Unknown {
        return Finding::Unclear(Why::AppsUnknown);
    }
    let kept = g.saturating_sub(game.b.max);
    let placed = matches_bank(&game.game_sets)
        && (game.app_sets == Assignment::Absent || matches_bank(&game.app_sets));
    if !placed {
        Finding::Unclear(Why::Inconclusive)
    } else if 10 * u128::from(kept) >= 9 * u128::from(g) {
        Finding::Kept
    } else {
        Finding::Unclear(Why::OthersBusy)
    }
}

#[cfg(test)]
pub(super) fn interval(a: u64, b: u64, g: Option<u64>) -> Reading {
    use super::{Bounds, GameReading, Split};
    let exact = |n| Bounds { min: n, max: n };
    Reading {
        taken: std::time::Instant::now(),
        split: Some(Split::Cache),
        upper: vec![],
        lower: vec![],
        game: Some(GameReading {
            a: exact(a),
            b: exact(b),
            home: Home::Upper,
            shared: false,
            aside: Home::Lower,
            root: None,
            name: "game".into(),
            more: 0,
            since: 0,
            g,
            usage: None,
            x: None,
            inconsistent: false,
            game_sets: Assignment::Known {
                assigned: vec![true],
                extra: vec![false],
                offenders: vec![],
            },
            app_sets: Assignment::Absent,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meter::{CoreReading, Offender};
    use crate::process::ProcessKey;

    fn sample(a: &[u64], b: &[u64], g: u64) -> Reading {
        let time = |v: &[u64]| v.iter().sum::<u64>() * 100_000;
        interval(time(a), time(b), Some(g * 100_000))
    }

    #[test]
    fn examples_from_the_core_map() {
        let mut good = sample(
            &[142, 86, 129, 117, 91, 136, 107, 128],
            &[2, 23, 3, 7, 5, 35, 3, 6],
            900,
        );
        assert_eq!(judge(&good), Finding::Kept);
        assert_eq!(
            good.share(),
            Some(Share {
                on: 81_600_000,
                of: 90_000_000
            })
        );
        good.lower = vec![
            CoreReading {
                parked: true,
                ..Default::default()
            };
            4
        ];
        assert_eq!(judge(&good), Finding::Alert(Alert::Parked { cores: 4 }));
        let spill = sample(
            &[103, 66, 121, 84, 92, 114, 78, 102],
            &[48, 75, 84, 63, 45, 65, 56, 44],
            1000,
        );
        assert_eq!(judge(&spill), Finding::Alert(Alert::Spill { percent: 24 }));
        let mut shared = sample(
            &[161, 113, 179, 128, 171, 122, 147, 99],
            &[13, 35, 18, 9, 25, 11, 30, 19],
            760,
        );
        assert_eq!(
            judge(&shared),
            Finding::Alert(Alert::Contention {
                source: None,
                percent: 32
            })
        );
        let game = shared.game.as_mut().unwrap();
        game.x = Some(40_000_000);
        game.app_sets = Assignment::Known {
            assigned: vec![true],
            extra: vec![true],
            offenders: vec![Offender {
                process: ProcessKey { pid: 1, created: 1 },
                name: "Render".into(),
            }],
        };
        assert_eq!(
            judge(&shared),
            Finding::Alert(Alert::Contention {
                source: Some("Render".into()),
                percent: 21
            })
        );
        let uncertain = sample(
            &[96, 127, 110, 93, 76, 88, 102, 108],
            &[80, 45, 49, 99, 44, 47, 63, 53],
            790,
        );
        assert_eq!(judge(&uncertain), Finding::Unclear(Why::OthersBusy));
    }

    #[test]
    fn thresholds_include_equality_and_use_the_conservative_end() {
        let unclear = Finding::Unclear(Why::OthersBusy);
        let check = |a, b, g| judge(&interval(a, b, Some(g)));
        assert_eq!(
            check(90, 20, 100),
            Finding::Alert(Alert::Spill { percent: 10 })
        );
        assert_eq!(check(91, 20, 100), unclear);
        assert_eq!(
            check(100, 20, 80),
            Finding::Alert(Alert::Contention {
                source: None,
                percent: 20
            })
        );
        assert_eq!(check(100, 20, 81), unclear);
        assert_eq!(check(100, 10, 100), Finding::Kept);
        assert_eq!(check(100, 11, 100), unclear);
        assert_eq!(check(u64::MAX, 0, u64::MAX), Finding::Kept);
        assert_eq!(
            check(0, 100, 100),
            Finding::Alert(Alert::Spill { percent: 100 })
        );
        let mut skew = interval(100, 9, Some(100));
        skew.game.as_mut().unwrap().b.max = 11;
        assert_eq!(judge(&skew), unclear);
        skew.game.as_mut().unwrap().a.min = 0;
        assert_eq!(judge(&skew), unclear);
    }

    #[test]
    fn the_groups_change_places_for_a_program_on_the_lower_one() {
        let mut r = interval(100, 1, Some(100));
        r.upper.push(CoreReading {
            parked: true,
            ..Default::default()
        });
        assert_eq!(judge(&r), Finding::Kept);
        r.game.as_mut().unwrap().home = Home::Lower;
        assert_eq!(judge(&r), Finding::Alert(Alert::Parked { cores: 1 }));
        r.lower.append(&mut r.upper);
        assert_eq!(judge(&r), Finding::Kept);
        // Without a bank of its own nothing can be out of place.
        r.game.as_mut().unwrap().home = Home::Both;
        r.game.as_mut().unwrap().g = Some(10);
        assert_eq!(judge(&r), Finding::None);
        assert_eq!(r.share(), Some(Share { on: 10, of: 100 }));
        let contention = Alert::Contention {
            source: None,
            percent: 20,
        };
        let spill = Alert::Spill { percent: 20 };
        for (home, own, other) in [(Home::Upper, 0, 1), (Home::Lower, 1, 0)] {
            assert_eq!(contention.bank(home), own);
            assert_eq!(spill.bank(home), other);
            assert_eq!(Alert::Parked { cores: 1 }.bank(home), other);
        }
    }

    #[test]
    fn work_that_may_be_there_is_no_contention() {
        let mut r = interval(150, 5, Some(100));
        r.game.as_mut().unwrap().shared = true;
        assert_eq!(judge(&r), Finding::Kept);
        // A program that may not is one all the same.
        let game = r.game.as_mut().unwrap();
        game.x = Some(35);
        game.app_sets = Assignment::Known {
            assigned: vec![true],
            extra: vec![true],
            offenders: vec![Offender {
                process: ProcessKey { pid: 1, created: 1 },
                name: "Render".into(),
            }],
        };
        assert_eq!(
            judge(&r),
            Finding::Alert(Alert::Contention {
                source: Some("Render".into()),
                percent: 20
            })
        );
    }

    #[test]
    fn restrictions_parking_and_missing_time() {
        let mut r = interval(100, 1, None);
        assert_eq!(judge(&r), Finding::Unclear(Why::Inconclusive));
        assert_eq!(r.share(), None);
        r.game.as_mut().unwrap().g = Some(0);
        assert_eq!(judge(&r), Finding::Unclear(Why::Inconclusive));
        r.lower.push(CoreReading {
            parked: true,
            ..Default::default()
        });
        assert_eq!(judge(&r), Finding::Alert(Alert::Parked { cores: 1 }));
        r.game.as_mut().unwrap().game_sets = Assignment::Unrestricted;
        assert_eq!(judge(&r), Finding::Unclear(Why::GameUnrestricted));
        r.split = None;
        r.game.as_mut().unwrap().home = Home::Both;
        r.game.as_mut().unwrap().g = Some(110);
        assert_eq!(judge(&r), Finding::None);
        assert_eq!(r.share(), Some(Share { on: 100, of: 100 }));
        let mut r = interval(100, 1, Some(100));
        r.game.as_mut().unwrap().app_sets = Assignment::Unknown;
        assert_eq!(judge(&r), Finding::Unclear(Why::AppsUnknown));
        r.game.as_mut().unwrap().inconsistent = true;
        assert_eq!(judge(&r), Finding::Unclear(Why::Inconclusive));
    }
}
