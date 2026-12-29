use super::{Alert, Finding, Home, Reading, judge};
use crate::process::Image;

/// After how many samples that say nothing about where the program ran nothing
/// is left of what the ones before said.
const SILENT: u8 = 10;

/// Something that has to be the same three times in a row to be believed,
/// and is not believed any more after three times something else.
#[derive(Clone, Copy, Debug, Default)]
struct Settled<T> {
    shown: T,
    next: T,
    /// How often in a row it was `next`.
    count: u8,
    /// How often in a row it was not what is shown.
    others: u8,
}

impl<T: Copy + Default + PartialEq> Settled<T> {
    fn take(&mut self, new: T) {
        if new == self.shown {
            self.count = 0;
            self.others = 0;
            return;
        }
        if new != self.next {
            self.count = 0;
        }
        self.next = new;
        self.count += 1;
        self.others += 1;
        if self.count == 3 {
            self.shown = new;
            self.count = 0;
            self.others = 0;
        } else if self.others == 3 {
            // They do not agree on anything else either.
            self.shown = T::default();
            self.others = 0;
        }
    }
}

/// Waits for three matching samples before it changes what it says.
#[derive(Clone, Debug, Default)]
pub struct Monitor {
    /// Whether cores are parked, which is known without the time of the
    /// program.
    parked: Settled<bool>,
    /// Everything else, which is not.
    placement: Settled<Finding>,
    /// Samples in a row that say nothing about the placement: without that
    /// time, or with parked cores.
    silent: u8,
    home: Home,
    program: Option<Image>,
    since: u64,
}

impl Monitor {
    /// Counts an interval. One without the time of the program only tells
    /// whether cores are parked.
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
        let parked = next == Finding::Alert(Alert::Parked);
        self.parked.take(parked);
        if parked && self.parked.shown {
            // Nothing else is looked at meanwhile.
            self.placement = Settled::default();
        } else if parked && matches!(self.placement.next, Finding::Alert(_)) {
            // What comes before and after is not three in a row. Cores that
            // park now and then do not hold up the end of an alert, though.
            self.placement.count = 0;
        }
        if game.g.is_some() && !parked {
            self.silent = 0;
            self.placement.take(next);
        } else {
            self.silent = self.silent.saturating_add(1);
            if self.silent >= SILENT {
                self.placement = Settled::default();
            }
        }
    }

    /// The finding to display.
    pub fn shown(&self) -> Finding {
        if self.parked.shown {
            Finding::Alert(Alert::Parked)
        } else {
            self.placement.shown
        }
    }

    /// A verified fix ends the alert it was for at once, and nothing that was
    /// found beside it.
    pub fn repaired(&mut self, alert: Alert) {
        let alert = Finding::Alert(alert);
        if self.placement.shown == alert {
            self.placement = Settled::default();
        } else if self.placement.next == alert {
            self.placement.count = 0;
        }
    }

    /// Forgets everything: what was found holds no more.
    pub fn fixed(&mut self) {
        self.parked = Settled::default();
        self.placement = Settled::default();
        self.silent = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::super::judge::interval;
    use super::*;

    fn parks(m: &Monitor) -> bool {
        m.shown() == Finding::Alert(Alert::Parked)
    }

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
        assert_eq!(m.shown(), Finding::None);
        m.take(&spill);
        m.take(&interval(60, 40, Some(100)));
        assert_eq!(m.shown(), Finding::Alert(Alert::Spill));
        m.take(&clean);
        m.take(&clean);
        assert_eq!(m.shown(), Finding::Alert(Alert::Spill));
        m.take(&clean);
        assert_eq!(m.shown(), Finding::Kept);
    }

    #[test]
    fn missing_time_neither_holds_up_parking_nor_keeps_an_alert_for_good() {
        use super::super::{CoreReading, Load};
        let parked = |parked, g| {
            let mut r = interval(100, 0, g);
            r.lower = vec![CoreReading {
                number: 8,
                load: Load::default(),
                parked,
            }];
            r
        };
        let mut m = Monitor::default();
        three(&mut m, &parked(true, None));
        assert!(parks(&m));
        m.take(&parked(false, None));
        m.take(&parked(false, None));
        assert!(parks(&m));
        m.take(&parked(false, None));
        assert!(!parks(&m));
        // Three in a row, also without the time.
        let mut m = Monitor::default();
        for _ in 0..2 {
            m.take(&parked(true, None));
            m.take(&parked(true, None));
            m.take(&parked(false, None));
        }
        assert!(!parks(&m));
        // Nor does it stay while the samples do not agree on anything else.
        let mut m = Monitor::default();
        three(&mut m, &parked(true, Some(100)));
        assert!(parks(&m));
        m.take(&parked(false, Some(100)));
        m.take(&parked(false, None));
        m.take(&parked(false, Some(100)));
        assert!(!parks(&m));

        // One core that comes and goes does not keep another alert.
        let mut m = Monitor::default();
        let spill = interval(80, 40, Some(100));
        three(&mut m, &spill);
        for on in [true, false].into_iter().cycle().take(usize::from(SILENT)) {
            assert_ne!(m.shown(), Finding::None);
            m.take(&parked(on, None));
        }
        assert_eq!(m.shown(), Finding::None);
        // Nor does it add up what is not in a row, and it can still end.
        let mut m = Monitor::default();
        for _ in 0..SILENT {
            m.take(&spill);
            m.take(&spill);
            m.take(&parked(true, Some(100)));
        }
        assert_eq!(m.shown(), Finding::None);
        three(&mut m, &spill);
        for _ in 0..3 {
            assert_eq!(m.shown(), Finding::Alert(Alert::Spill));
            m.take(&parked(true, Some(100)));
            m.take(&parked(false, Some(100)));
        }
        assert_eq!(m.shown(), Finding::Kept);

        let mut m = Monitor::default();
        three(&mut m, &spill);
        for _ in 1..SILENT {
            m.take(&interval(80, 40, None));
        }
        assert_eq!(m.shown(), Finding::Alert(Alert::Spill));
        m.take(&spill);
        for _ in 0..SILENT {
            assert_ne!(m.shown(), Finding::None);
            m.take(&interval(80, 40, None));
        }
        assert_eq!(m.shown(), Finding::None);
    }

    #[test]
    fn what_three_samples_contradict_is_not_said_any_more() {
        let good = interval(100, 0, Some(100));
        let spill = interval(80, 30, Some(100));
        let busy = interval(100, 30, Some(100));
        for settled in [&good, &spill] {
            let mut m = Monitor::default();
            three(&mut m, settled);
            let shown = m.shown();
            assert_ne!(shown, Finding::None);
            let other = if shown == Finding::Kept {
                &spill
            } else {
                &good
            };
            m.take(&busy);
            m.take(other);
            assert_eq!(m.shown(), shown);
            m.take(&busy);
            assert_eq!(m.shown(), Finding::None);
        }
    }

    #[test]
    fn cores_that_park_now_and_then_do_not_keep_what_is_over() {
        use super::super::{CoreReading, Load};
        let mut m = Monitor::default();
        three(&mut m, &interval(80, 40, Some(100)));
        assert_eq!(m.shown(), Finding::Alert(Alert::Spill));
        let busy = interval(150, 5, Some(100));
        let mut parked = busy.clone();
        parked.lower = vec![CoreReading {
            number: 8,
            load: Load::default(),
            parked: true,
        }];
        for reading in [&busy, &busy, &parked, &busy] {
            m.take(reading);
        }
        assert_eq!(m.shown(), Finding::None);
    }

    #[test]
    fn samples_that_say_nothing_in_turns_do_not_keep_an_alert() {
        use super::super::{CoreReading, Load};
        let mut m = Monitor::default();
        three(&mut m, &interval(80, 40, Some(100)));
        let mut parked = interval(80, 40, Some(100));
        parked.lower = vec![CoreReading {
            number: 8,
            load: Load::default(),
            parked: true,
        }];
        let silent = interval(80, 40, None);
        for _ in 0..SILENT / 2 {
            assert_eq!(m.shown(), Finding::Alert(Alert::Spill));
            m.take(&parked);
            m.take(&silent);
        }
        assert_eq!(m.shown(), Finding::None);
    }

    #[test]
    fn a_fix_ends_its_own_alert_only() {
        let mut m = Monitor::default();
        three(&mut m, &interval(80, 40, Some(100)));
        m.repaired(Alert::Contention);
        assert_eq!(m.shown(), Finding::Alert(Alert::Spill));
        m.repaired(Alert::Spill);
        assert_eq!(m.shown(), Finding::None);
    }

    #[test]
    fn an_alert_ends_with_the_program() {
        let mut m = Monitor::default();
        three(&mut m, &interval(80, 40, Some(100)));
        assert_eq!(m.shown(), Finding::Alert(Alert::Spill));
        let mut gone = interval(100, 0, None);
        gone.game = None;
        m.take(&gone);
        assert_eq!(m.shown(), Finding::None);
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
        assert_eq!(m.shown(), Finding::None);
        three(&mut m, &on(Home::Lower));
        assert_eq!(m.shown(), Finding::Alert(Alert::Spill));
        // Its trouble is on the other bank.
        three(&mut m, &on(Home::Both));
        assert_eq!(m.shown(), Finding::None);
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
        assert_eq!(m.shown(), Finding::Alert(Alert::Spill));
        m.take(&spill("Second", 50, None));
        assert_eq!(m.shown(), Finding::None);
        // The same one started again is another one too.
        three(&mut m, &spill("Second", 50, Some(100)));
        let mut again = spill("Second", 50, None);
        again.game.as_mut().unwrap().since = 1;
        m.take(&again);
        assert_eq!(m.shown(), Finding::None);
        // Nor do its samples count for the next.
        m.take(&spill("Editor", 50, Some(100)));
        m.take(&spill("Editor", 50, Some(100)));
        m.take(&spill("Second", 10, Some(100)));
        assert_eq!(m.shown(), Finding::None);
        three(&mut m, &spill("Second", 10, Some(100)));
        assert_eq!(m.shown(), Finding::Alert(Alert::Spill));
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
        assert_eq!(m.shown(), Finding::None);
    }
}
