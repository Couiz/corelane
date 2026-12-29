use super::{Alert, Finding, GameReading, Home, Reading, judge};
use crate::process::Image;

/// After how many samples without the time of the program nothing is left of
/// what the ones before said.
const SILENT: u8 = 10;

/// Waits for three matching samples before it changes what it says.
#[derive(Clone, Debug, Default)]
pub struct Monitor {
    shown: Finding,
    candidate: Finding,
    count: u8,
    /// Samples in a row that could not decide.
    silent: u8,
    home: Home,
    program: Option<Image>,
    since: u64,
}

impl Finding {
    fn same_kind(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Alert(a), Self::Alert(b)) => {
                std::mem::discriminant(a) == std::mem::discriminant(b)
            }
            _ => self == other,
        }
    }

    fn parked(&self) -> bool {
        matches!(self, Self::Alert(Alert::Parked { .. }))
    }

    /// Takes the newest evidence of the same kind. A program once shown to
    /// be the source stays it while it is still the one with wrong cores:
    /// the proof comes and goes from one second to the next.
    fn refresh(&mut self, mut new: Self, game: &GameReading) {
        if let (
            Self::Alert(Alert::Contention { source: known, .. }),
            Self::Alert(Alert::Contention { source, .. }),
        ) = (&*self, &mut new)
            && source.is_none()
            && *known == game.app_sets.source()
        {
            source.clone_from(known);
        }
        *self = new;
    }
}

impl Monitor {
    /// Counts an interval unless a missing game delta leaves it undecided.
    /// Whether cores are parked is known without one.
    pub fn take(&mut self, reading: &Reading) {
        let Some(game) = &reading.game else {
            self.fixed();
            return;
        };
        if game.home != self.home || game.root != self.program || game.since != self.since {
            // Another program, the same one started again, or one that
            // belongs elsewhere now: what was found before says nothing
            // about it.
            self.fixed();
            self.home = game.home;
            self.program.clone_from(&game.root);
            self.since = game.since;
        }
        let next = judge(reading);
        let parking = [&next, &self.shown, &self.candidate];
        if game.g.is_none() && !parking.iter().any(|finding| finding.parked()) {
            self.silent = self.silent.saturating_add(1);
            if self.silent >= SILENT {
                self.fixed();
            }
            return;
        }
        self.silent = 0;
        if self.shown.same_kind(&next) {
            self.count = 0;
            self.shown.refresh(next, game);
            return;
        }
        if self.count == 0 || !self.candidate.same_kind(&next) {
            self.count = 1;
            self.candidate = next;
            return;
        }
        self.candidate.refresh(next, game);
        self.count = self.count.saturating_add(1);
        if self.count >= 3 {
            self.shown = std::mem::take(&mut self.candidate);
            self.count = 0;
        }
    }

    /// The finding to display.
    pub fn shown(&self) -> &Finding {
        &self.shown
    }

    /// A verified fix or game exit ends the live alert at once.
    pub fn fixed(&mut self) {
        self.shown = Finding::None;
        self.candidate = Finding::None;
        self.count = 0;
        self.silent = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::super::judge::interval;
    use super::*;

    fn three(m: &mut Monitor, r: &Reading) {
        for _ in 0..3 {
            m.take(r);
        }
    }

    #[test]
    fn three_to_raise_and_three_to_end_missing_time_does_not_count() {
        let mut m = Monitor::default();
        let spill = interval(80, 40, Some(100));
        let clean = interval(100, 0, Some(100));
        m.take(&spill);
        m.take(&interval(70, 40, Some(100)));
        m.take(&interval(70, 40, None));
        assert_eq!(m.shown(), &Finding::None);
        m.take(&spill);
        m.take(&interval(60, 40, Some(100)));
        assert_eq!(m.shown(), &Finding::Alert(Alert::Spill { percent: 40 }));
        // What it says is the newest.
        m.take(&spill);
        m.take(&clean);
        m.take(&clean);
        assert_eq!(m.shown(), &Finding::Alert(Alert::Spill { percent: 20 }));
        m.take(&clean);
        assert_eq!(m.shown(), &Finding::Kept);
    }

    #[test]
    fn a_source_is_named_only_while_its_cores_are_wrong() {
        use super::super::{Assignment, Offender};
        use crate::process::ProcessKey;
        let crowd = |a, x, name: &str| {
            let mut r = interval(a, 0, Some(100));
            let game = r.game.as_mut().unwrap();
            game.x = Some(x);
            game.app_sets = Assignment::Known {
                assigned: vec![true],
                extra: vec![true],
                offenders: vec![Offender {
                    process: ProcessKey { pid: 4, created: 1 },
                    name: name.into(),
                }],
            };
            r
        };
        let source = |m: &Monitor| match m.shown() {
            Finding::Alert(Alert::Contention { source, .. }) => source.clone(),
            other => panic!("{other:?}"),
        };
        let mut m = Monitor::default();
        three(&mut m, &crowd(200, 100, "Render"));
        assert_eq!(source(&m).as_deref(), Some("Render"));
        // Not shown again, but it still has the wrong cores.
        three(&mut m, &crowd(130, 0, "Render"));
        assert_eq!(source(&m).as_deref(), Some("Render"));
        // It is over. The next one has not been shown to be the source.
        m.take(&crowd(130, 0, "Encode"));
        assert_eq!(source(&m), None);
    }

    #[test]
    fn missing_time_neither_holds_up_parking_nor_keeps_an_alert_for_good() {
        use super::super::{CoreReading, Load};
        let parked = |parked, g| {
            let mut r = interval(100, 0, g);
            r.lower = vec![CoreReading {
                number: 8,
                load: Load::default(),
                siblings: 2,
                parked,
            }];
            r
        };
        let mut m = Monitor::default();
        three(&mut m, &parked(true, None));
        assert!(m.shown().parked());
        m.take(&parked(false, None));
        m.take(&parked(false, None));
        assert!(m.shown().parked());
        m.take(&parked(false, None));
        assert!(!m.shown().parked());
        // Three in a row, also without the time.
        let mut m = Monitor::default();
        for _ in 0..2 {
            m.take(&parked(true, None));
            m.take(&parked(true, None));
            m.take(&parked(false, None));
        }
        assert!(!m.shown().parked());

        let mut m = Monitor::default();
        let spill = interval(80, 40, Some(100));
        three(&mut m, &spill);
        for _ in 1..SILENT {
            m.take(&interval(80, 40, None));
        }
        assert_eq!(m.shown(), &Finding::Alert(Alert::Spill { percent: 20 }));
        m.take(&spill);
        for _ in 0..SILENT {
            assert_ne!(m.shown(), &Finding::None);
            m.take(&interval(80, 40, None));
        }
        assert_eq!(m.shown(), &Finding::None);
    }

    #[test]
    fn an_alert_ends_with_the_program() {
        let mut m = Monitor::default();
        three(&mut m, &interval(80, 40, Some(100)));
        assert_eq!(m.shown(), &Finding::Alert(Alert::Spill { percent: 20 }));
        let mut gone = interval(100, 0, None);
        gone.game = None;
        m.take(&gone);
        assert_eq!(m.shown(), &Finding::None);
    }

    #[test]
    fn a_program_that_belongs_elsewhere_starts_with_a_clean_slate() {
        let mut m = Monitor::default();
        three(&mut m, &interval(80, 40, Some(100)));
        let on = |home| {
            let mut r = interval(80, 40, Some(100));
            r.game.as_mut().unwrap().home = home;
            r
        };
        m.take(&on(Home::Lower));
        assert_eq!(m.shown(), &Finding::None);
        three(&mut m, &on(Home::Lower));
        assert_eq!(m.shown(), &Finding::Alert(Alert::Spill { percent: 20 }));
        // Its trouble is on the other bank.
        three(&mut m, &on(Home::Both));
        assert_eq!(m.shown(), &Finding::None);
    }

    #[test]
    fn what_was_found_about_one_program_is_not_said_of_the_next() {
        let mut m = Monitor::default();
        let spill = |name: &str, percent: u64, g| {
            let mut r = interval(100 - percent, 100, g);
            // Two programs may well have the same name.
            r.game.as_mut().unwrap().root = Some(Image::Path(format!(r"C:\{name}\a.exe").into()));
            r
        };
        three(&mut m, &spill("Editor", 50, Some(100)));
        // Another one started beside it. It is still about the first.
        let mut both = spill("Editor", 50, Some(100));
        both.game.as_mut().unwrap().more = 1;
        m.take(&both);
        assert_eq!(m.shown(), &Finding::Alert(Alert::Spill { percent: 50 }));
        m.take(&spill("Second", 50, None));
        assert_eq!(m.shown(), &Finding::None);
        // The same one started again is another one too.
        three(&mut m, &spill("Second", 50, Some(100)));
        let mut again = spill("Second", 50, None);
        again.game.as_mut().unwrap().since = 1;
        m.take(&again);
        assert_eq!(m.shown(), &Finding::None);
        // Nor do its samples count for the next.
        m.take(&spill("Editor", 50, Some(100)));
        m.take(&spill("Editor", 50, Some(100)));
        m.take(&spill("Second", 10, Some(100)));
        assert_eq!(m.shown(), &Finding::None);
        three(&mut m, &spill("Second", 10, Some(100)));
        assert_eq!(m.shown(), &Finding::Alert(Alert::Spill { percent: 10 }));
    }

    #[test]
    fn fixed_resets_both_the_alert_and_pending_change() {
        let mut m = Monitor::default();
        three(&mut m, &interval(80, 40, Some(100)));
        let good = interval(100, 0, Some(100));
        m.take(&good);
        m.take(&good);
        m.fixed();
        m.take(&good);
        assert_eq!(m.shown(), &Finding::None);
    }
}
