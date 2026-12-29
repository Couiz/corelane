//! Winamp's spectrum analyser with core load in place of music. The icon
//! and the core map draw the same rows, so they always agree.
//!
//! The numbers are those of a fresh Winamp: a bar jumps up at once and
//! falls by three quarters of a row a frame, and the cap it leaves behind
//! falls ten percent faster every frame.

use std::time::{Duration, Instant};

use corelane_core::meter::Load;

/// Rows of the display. The highest bar leaves the last one to its cap.
pub const ROWS: u8 = 16;
const TOP: u8 = ROWS - 1;
/// How long a frame lasts.
const FRAME: Duration = Duration::from_millis(33);
/// More frames than it takes everything to come down.
const SETTLED: u32 = 64;
/// Parts of a row.
const ROW: u32 = 256;
const FALL: u32 = ROW * 12 / 16;
/// Parts of a part, for the speed of a cap.
const FINE: u32 = 1024;
const SLOW: u32 = 3 * FINE;

/// What one bar shows, in rows from the bottom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Level {
    /// Lit rows. The lowest is always lit: it says that the core is there.
    pub bar: u8,
    /// The row of the cap, or zero for none.
    pub cap: u8,
}

impl Level {
    /// A bar at rest, without a cap.
    pub fn of(load: Load) -> Self {
        Self::at(height(load), 0)
    }

    fn at(bar: u32, cap: u32) -> Self {
        let row = |parts: u32| {
            u8::try_from((parts + ROW / 2) / ROW)
                .unwrap_or(TOP)
                .min(TOP)
        };
        let cap = row(cap);
        Self {
            bar: row(bar).max(1),
            // One on the floor would only double the lowest row.
            cap: if cap > 1 { cap + 1 } else { 0 },
        }
    }

    /// One bar in place of several.
    pub fn mean(levels: &[Self]) -> Self {
        let count = u32::try_from(levels.len()).unwrap_or(u32::MAX).max(1);
        let mean = |of: fn(&Self) -> u8| {
            let sum: u32 = levels.iter().map(|l| u32::from(of(l))).sum();
            u8::try_from((sum + count / 2) / count).unwrap_or(ROWS)
        };
        let bar = mean(|l| l.bar);
        let cap = mean(|l| l.cap.max(l.bar));
        Self {
            bar,
            cap: if cap > bar { cap } else { 0 },
        }
    }
}

fn height(load: Load) -> u32 {
    load.pixels(u32::from(TOP) * ROW)
}

#[derive(Clone, Copy, Debug)]
struct Bar {
    height: u32,
    cap: u32,
    speed: u32,
}

impl Bar {
    fn at(height: u32) -> Self {
        Self {
            height,
            cap: height,
            speed: SLOW,
        }
    }

    fn step(&mut self, aim: u32) {
        self.height = self.height.saturating_sub(FALL).max(aim);
        self.cap = self.cap.saturating_sub(self.speed / FINE);
        self.speed = self.speed.saturating_mul(11) / 10;
        if self.cap <= self.height {
            *self = Self::at(self.height);
        }
    }
}

/// The bars in motion, bank by bank.
#[derive(Debug, Default)]
pub struct Spectrum {
    banks: Vec<Vec<Bar>>,
    last: Option<Instant>,
}

impl Spectrum {
    /// Whether the next frame can be drawn.
    pub fn due(&self, now: Instant) -> bool {
        self.last
            .is_none_or(|last| now.saturating_duration_since(last) >= FRAME)
    }

    /// Forgets the motion. The next frame starts at rest.
    pub fn rest(&mut self) {
        *self = Self::default();
    }

    /// Moves every bar towards its load and returns what to show.
    pub fn follow(&mut self, loads: &[Vec<Load>], now: Instant) -> Vec<Vec<Level>> {
        let same = self.banks.len() == loads.len()
            && self
                .banks
                .iter()
                .zip(loads)
                .all(|(a, b)| a.len() == b.len());
        let last = self.last.filter(|_| same).unwrap_or_else(|| {
            let start = |bank: &Vec<Load>| bank.iter().map(|l| Bar::at(height(*l))).collect();
            self.banks = loads.iter().map(start).collect();
            now
        });
        let frames = now.saturating_duration_since(last).as_millis() / FRAME.as_millis();
        let frames = u32::try_from(frames).unwrap_or(u32::MAX);
        self.last = Some(if frames > SETTLED {
            now
        } else {
            last + FRAME * frames
        });
        self.banks
            .iter_mut()
            .zip(loads)
            .map(|(bars, loads)| {
                bars.iter_mut()
                    .zip(loads)
                    .map(|(bar, load)| {
                        for _ in 0..frames.min(SETTLED) {
                            bar.step(height(*load));
                        }
                        Level::at(bar.height, bar.cap)
                    })
                    .collect()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(percent: u64) -> Load {
        Load {
            busy: percent,
            total: 100,
        }
    }

    fn show(spectrum: &mut Spectrum, percent: u64, now: Instant) -> Level {
        *spectrum
            .follow(&[vec![load(percent)]], now)
            .first()
            .unwrap()
            .first()
            .unwrap()
    }

    #[test]
    fn a_bar_at_rest_keeps_its_lowest_row_and_leaves_one_for_the_cap() {
        for (percent, bar) in [(0, 1), (3, 1), (10, 2), (50, 8), (100, 15)] {
            assert_eq!(Level::of(load(percent)), Level { bar, cap: 0 });
        }
        assert_eq!(Level::of(Load::default()).bar, 1);
    }

    #[test]
    fn a_bar_jumps_up_falls_evenly_and_its_cap_follows_ever_faster() {
        let mut spectrum = Spectrum::default();
        let start = Instant::now();
        assert_eq!(show(&mut spectrum, 0, start), Level { bar: 1, cap: 0 });
        assert_eq!(
            show(&mut spectrum, 100, start + FRAME),
            Level { bar: 15, cap: 16 }
        );
        let mut shown = Vec::new();
        for i in 2..80 {
            shown.push(show(&mut spectrum, 0, start + FRAME * i));
        }
        assert_eq!(shown.get(3), Some(&Level { bar: 12, cap: 16 }));
        let down = shown.iter().position(|l| l.bar == 1).unwrap();
        assert!((17..=20).contains(&down), "{down}");
        let gone = shown.iter().position(|l| l.cap == 0).unwrap();
        assert!((45..=52).contains(&gone), "{gone}");
        let half = shown.iter().position(|l| l.cap <= 9).unwrap();
        assert!(half > gone * 3 / 4, "{half} of {gone}");
        assert!(shown.is_sorted_by(|a, b| a.bar >= b.bar && a.cap >= b.cap));
    }

    #[test]
    fn a_steady_bar_wears_its_cap() {
        let mut spectrum = Spectrum::default();
        let start = Instant::now();
        for i in 0..100 {
            let level = show(&mut spectrum, 50, start + FRAME * i);
            assert_eq!(level, Level { bar: 8, cap: 9 });
        }
    }

    #[test]
    fn motion_depends_on_time_and_not_on_how_often_it_is_drawn() {
        let start = Instant::now();
        let mut often = Spectrum::default();
        let mut seldom = Spectrum::default();
        for spectrum in [&mut often, &mut seldom] {
            show(spectrum, 100, start);
        }
        assert!(!often.due(start + Duration::from_millis(32)));
        assert!(often.due(start + FRAME));
        for ms in (0..400).step_by(7) {
            show(&mut often, 0, start + Duration::from_millis(ms));
        }
        let end = start + Duration::from_millis(400);
        assert_eq!(show(&mut often, 0, end), show(&mut seldom, 0, end));
        // An hour in standby is not worked off frame by frame.
        let later = end + Duration::from_secs(3600);
        assert_eq!(show(&mut often, 0, later), Level { bar: 1, cap: 0 });
        assert!(!often.due(later));
    }

    #[test]
    fn other_cores_or_a_rest_start_again_without_motion() {
        let mut spectrum = Spectrum::default();
        let now = Instant::now();
        show(&mut spectrum, 100, now);
        let wider = spectrum.follow(&[vec![load(0); 2]], now + FRAME);
        assert_eq!(wider, [[Level { bar: 1, cap: 0 }; 2]]);
        show(&mut spectrum, 100, now);
        spectrum.rest();
        assert_eq!(show(&mut spectrum, 0, now), Level { bar: 1, cap: 0 });
    }

    #[test]
    fn several_bars_become_their_mean() {
        let level = |bar, cap| Level { bar, cap };
        assert_eq!(Level::mean(&[level(15, 16), level(1, 0)]), level(8, 9));
        assert_eq!(Level::mean(&[level(4, 0), level(6, 0)]), level(5, 0));
        assert_eq!(Level::mean(&[level(7, 12)]), level(7, 12));
        assert_eq!(Level::mean(&[]), Level::default());
    }
}
