use super::{Alert, Finding, Home, Reading, Split, judge};
use crate::process::Image;

/// Local time at the end of an alert.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    /// Hour of the day, starting at midnight.
    pub hour: u8,
    /// Minute of the hour.
    pub minute: u8,
}

/// The last resolved alert on one bank.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Past {
    /// What happened, with the largest value seen.
    pub alert: Alert,
    /// The game at the time.
    pub game: String,
    /// Where it belonged.
    pub home: Home,
    /// When it ended.
    pub at: Clock,
}

/// Waits for three matching samples and keeps one resolved alert per bank.
#[derive(Clone, Debug, Default)]
pub struct Monitor {
    shown: Finding,
    game: String,
    candidate: Finding,
    count: u8,
    past: [Option<Past>; 2],
    latest: Option<usize>,
    reviewed: bool,
    split: Option<Split>,
    home: Home,
    program: Option<Image>,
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

    fn peak(&self) -> usize {
        match self {
            Self::Alert(Alert::Parked { cores }) => *cores,
            Self::Alert(Alert::Spill { percent } | Alert::Contention { percent, .. }) => {
                usize::from(*percent)
            }
            _ => 0,
        }
    }

    fn refresh(&mut self, new: Self) {
        // Keep the source with the evidence for it.
        if new.peak() >= self.peak() {
            *self = new;
        }
    }
}

impl Monitor {
    /// Counts an interval unless a missing game delta leaves it undecided.
    pub fn take(&mut self, reading: &Reading, now: Clock) {
        self.split = reading.split.or(self.split);
        let Some(game) = &reading.game else {
            self.fixed(now);
            return;
        };
        if game.home != self.home || game.root != self.program {
            // Another program, or one that belongs elsewhere now: what was
            // found before says nothing about it.
            self.fixed(now);
            self.home = game.home;
            self.program.clone_from(&game.root);
        }
        let next = judge(reading);
        if game.g.is_none() && !matches!(next, Finding::Alert(Alert::Parked { .. })) {
            return;
        }
        if self.shown.same_kind(&next) {
            self.count = 0;
            if next.peak() >= self.shown.peak() {
                self.game = game.title();
            }
            self.shown.refresh(next);
            return;
        }
        if self.count == 0 || !self.candidate.same_kind(&next) {
            self.count = 1;
            self.candidate = next;
            return;
        }
        self.candidate.refresh(next);
        self.count = self.count.saturating_add(1);
        if self.count >= 3 {
            self.resolve(now);
            self.shown = std::mem::take(&mut self.candidate);
            self.game = game.title();
            self.count = 0;
        }
    }

    /// The finding to display.
    pub fn shown(&self) -> &Finding {
        &self.shown
    }

    /// What told the banks apart that the alerts are about.
    pub fn split(&self) -> Option<Split> {
        self.split
    }

    /// Latest resolved alert of this bank, including one under review.
    pub fn past(&self, bank: usize) -> Option<&Past> {
        self.past.get(bank)?.as_ref()
    }

    /// Bank of the most recently resolved alert, even across midnight.
    pub fn latest(&self) -> Option<usize> {
        self.latest
    }

    /// Whether this bank still needs detached dashes.
    pub fn unreviewed(&self, bank: usize) -> bool {
        !self.reviewed && self.past(bank).is_some()
    }

    fn resolve(&mut self, now: Clock) {
        if let Finding::Alert(alert) = std::mem::take(&mut self.shown) {
            let bank = alert.bank(self.home);
            if let Some(slot) = self.past.get_mut(bank) {
                *slot = Some(Past {
                    alert,
                    game: std::mem::take(&mut self.game),
                    home: self.home,
                    at: now,
                });
                self.latest = Some(bank);
                self.reviewed = false;
            }
        }
    }

    /// A verified fix or game exit ends the live alert at once.
    pub fn fixed(&mut self, now: Clock) {
        self.resolve(now);
        self.count = 0;
        self.candidate = Finding::None;
        self.game.clear();
    }

    /// Both banks were opened for review.
    pub fn review(&mut self) {
        self.reviewed = self.latest.is_some();
    }

    /// Forget the history only after it has been read.
    pub fn dismiss(&mut self) {
        if self.reviewed {
            self.past = Default::default();
            self.latest = None;
            self.reviewed = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::judge::interval;
    use super::*;

    const NOW: Clock = Clock {
        hour: 23,
        minute: 59,
    };

    fn three(m: &mut Monitor, r: &Reading) {
        for _ in 0..3 {
            m.take(r, NOW);
        }
    }

    #[test]
    fn three_to_raise_and_three_to_end_missing_time_does_not_count() {
        let mut m = Monitor::default();
        let spill = interval(80, 40, Some(100));
        let clean = interval(100, 0, Some(100));
        m.take(&spill, NOW);
        m.take(&interval(70, 40, Some(100)), NOW);
        m.take(&interval(70, 40, None), NOW);
        assert_eq!(m.shown(), &Finding::None);
        m.take(&spill, NOW);
        m.take(&interval(60, 40, Some(100)), NOW);
        m.take(&spill, NOW);
        m.take(&clean, NOW);
        m.take(&clean, NOW);
        assert_eq!(m.shown(), &Finding::Alert(Alert::Spill { percent: 40 }));
        m.take(&clean, Clock::default());
        assert_eq!(m.shown(), &Finding::Kept);
        assert_eq!(
            m.past(1),
            Some(&Past {
                alert: Alert::Spill { percent: 40 },
                game: "game".into(),
                home: Home::Upper,
                at: Clock::default()
            })
        );
        assert!(m.unreviewed(1));
    }

    #[test]
    fn one_history_per_bank_survives_exit_until_reviewed_and_dismissed() {
        let mut m = Monitor::default();
        three(&mut m, &interval(80, 40, Some(100)));
        three(&mut m, &interval(140, 0, Some(100)));
        three(&mut m, &interval(75, 40, Some(100)));
        assert_eq!(m.latest(), Some(0));
        assert_eq!(m.past(1).unwrap().alert, Alert::Spill { percent: 20 });
        let mut gone = interval(100, 0, None);
        gone.game = None;
        m.take(&gone, Clock::default());
        assert_eq!(m.shown(), &Finding::None);
        assert_eq!(m.latest(), Some(1));
        assert_eq!(m.past(1).unwrap().alert, Alert::Spill { percent: 25 });
        m.dismiss();
        assert!(m.unreviewed(0) && m.unreviewed(1));
        m.review();
        assert!(!m.unreviewed(0) && !m.unreviewed(1));
        assert!(m.past(0).is_some());
        m.dismiss();
        assert_eq!(m.past(0), None);
        assert_eq!(m.past(1), None);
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
        m.take(&on(Home::Lower), NOW);
        assert_eq!(m.shown(), &Finding::None);
        assert_eq!(m.past(1).unwrap().home, Home::Upper);
        three(&mut m, &on(Home::Lower));
        assert_eq!(m.shown(), &Finding::Alert(Alert::Spill { percent: 20 }));
        // Its trouble is on the other bank.
        three(&mut m, &on(Home::Both));
        assert_eq!(m.shown(), &Finding::None);
        assert_eq!(m.past(0).unwrap().home, Home::Lower);
        assert_eq!(m.latest(), Some(0));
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
        m.take(&both, NOW);
        assert_eq!(m.shown(), &Finding::Alert(Alert::Spill { percent: 50 }));
        m.take(&spill("Second", 50, None), NOW);
        assert_eq!(m.shown(), &Finding::None);
        assert_eq!(m.past(1).unwrap().game, "game +1");
        // Nor do its samples count for the next.
        m.take(&spill("Editor", 50, Some(100)), NOW);
        m.take(&spill("Editor", 50, Some(100)), NOW);
        m.take(&spill("Second", 10, Some(100)), NOW);
        assert_eq!(m.shown(), &Finding::None);
        three(&mut m, &spill("Second", 10, Some(100)));
        assert_eq!(m.shown(), &Finding::Alert(Alert::Spill { percent: 10 }));
    }

    #[test]
    fn fixed_resets_both_the_alert_and_pending_change() {
        let mut m = Monitor::default();
        three(&mut m, &interval(80, 40, Some(100)));
        let good = interval(100, 0, Some(100));
        m.take(&good, NOW);
        m.take(&good, NOW);
        m.fixed(NOW);
        m.take(&good, NOW);
        assert_eq!(m.shown(), &Finding::None);
        assert!(m.unreviewed(1));
    }
}
