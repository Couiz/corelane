//! One thread reads the counters. It never keeps a process handle or
//! holds the lock while it talks to Windows.

use std::ptr::null_mut;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use corelane_core::engine::Roster;
use corelane_core::meter::{Clock, CoreMap, CpuTimes, Reading, Sampler, Tick, processor_times};
use corelane_core::process::System;
use corelane_core::topology;
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor, SYS_COLOR_INDEX,
};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SystemParametersInfoW,
};
use windows_sys::core::w;

use super::Shared;
use crate::palette::{Appearance, Colour, Contrast};
use crate::scene::{BenchView, Pulse};

/// How often the cores are looked at for the moving bars.
const BEAT: Duration = Duration::from_millis(100);

fn colour(index: SYS_COLOR_INDEX) -> Colour {
    // SAFETY: the index is a system colour, no pointers are passed.
    let [red, green, blue, _] = unsafe { GetSysColor(index) }.to_le_bytes();
    u32::from_be_bytes([0, red, green, blue])
}

impl Appearance {
    fn probe() -> Self {
        let mut light = 0u32;
        let mut length = 4u32;
        // SAFETY: both names are terminated and the output holds a DWORD.
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("SystemUsesLightTheme"),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&raw mut light).cast(),
                &raw mut length,
            )
        };
        let mut theme = HIGHCONTRASTW {
            cbSize: u32::try_from(size_of::<HIGHCONTRASTW>()).unwrap_or_default(),
            ..Default::default()
        };
        // SAFETY: theme is writable and its size is set in both places.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                theme.cbSize,
                (&raw mut theme).cast(),
                0,
            )
        };
        let contrast = (ok != 0 && theme.dwFlags & HCF_HIGHCONTRASTON != 0).then(|| Contrast {
            canvas: colour(COLOR_WINDOW),
            text: colour(COLOR_WINDOWTEXT),
            highlight: colour(COLOR_HIGHLIGHT),
        });
        let mut moving = 1i32;
        // SAFETY: the output holds a BOOL, which this setting is.
        let ok = unsafe {
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut moving).cast(), 0)
        };
        Self {
            light: result == 0 && light != 0,
            contrast,
            still: ok != 0 && moving == 0,
        }
    }
}

pub(super) fn clock() -> Clock {
    let mut time = SYSTEMTIME::default();
    // SAFETY: the output is valid for a write.
    unsafe { GetLocalTime(&raw mut time) };
    Clock {
        hour: u8::try_from(time.wHour).unwrap_or_default(),
        minute: u8::try_from(time.wMinute).unwrap_or_default(),
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Idle,
    Running,
    Stop,
}

/// What the bars on the screen are doing.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Bars {
    #[default]
    Still,
    Moving,
}

#[derive(Default)]
pub(super) struct Bench {
    pub(super) view: BenchView,
    pub(super) roster: Roster,
    pub(super) map: Option<CoreMap>,
    pub(super) mode: Mode,
    pub(super) reset: bool,
    /// Sample again soon.
    pub(super) poke: bool,
    /// The sample being taken is from before something it has to show.
    pub(super) stale: bool,
    /// Whether to look at the cores between two samples.
    pub(super) bars: Bars,
}

impl Bench {
    /// Starts a pass with what is known now. Returns whether it was asked
    /// for.
    fn begin(&mut self) -> bool {
        self.stale = false;
        std::mem::take(&mut self.poke)
    }

    /// Has the sample being taken thrown away and another taken soon.
    pub(super) fn overtake(&mut self) {
        self.stale = true;
        self.poke = true;
    }

    /// Whether quick looks have a use now.
    fn beats(&self) -> bool {
        self.bars == Bars::Moving && self.mode == Mode::Running && !self.reset
    }

    /// Whether a sample begun in this mode still stands. A pause, a new
    /// engine or a repair can overtake it. A newer roster only asks for
    /// the next one: a game that starts or ends changes the roster several
    /// times a second, and dropping those samples left the map without
    /// cores.
    fn keeps(&self, mode: Mode) -> bool {
        !self.reset && !self.stale && self.mode == mode
    }
}

impl Shared {
    pub(super) fn bench(&self) -> MutexGuard<'_, Bench> {
        self.bench.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn poke(&self) {
        self.bench().poke = true;
        self.bench_wake.notify_one();
    }

    /// Waits for the next sample, or for a quick look in between. Returns
    /// whether it is the sample's turn.
    fn wait(&self, last: Option<Instant>, beat: Option<Instant>) -> (MutexGuard<'_, Bench>, bool) {
        let mut bench = self.bench();
        while bench.mode != Mode::Stop {
            let Some(last) = last else {
                break;
            };
            let interval = if bench.poke {
                Duration::from_millis(250)
            } else if bench.mode == Mode::Running {
                Duration::from_secs(1)
            } else {
                Duration::from_secs(5)
            };
            let mut left = interval.saturating_sub(last.elapsed());
            if left.is_zero() {
                break;
            }
            if bench.beats() {
                let next = beat.map_or(Duration::ZERO, |b| BEAT.saturating_sub(b.elapsed()));
                if next.is_zero() {
                    return (bench, false);
                }
                left = left.min(next);
            }
            (bench, _) = self
                .bench_wake
                .wait_timeout(bench, left)
                .unwrap_or_else(PoisonError::into_inner);
        }
        (bench, true)
    }

    /// Takes a quick look at the cores. The window finds it by itself when
    /// it draws the next frame. If it cannot be had, the bars follow the
    /// samples, and those say what is wrong.
    fn beat(&self, map: Option<&CoreMap>, glance: &mut Option<Glance>) {
        let taken = Instant::now();
        let times = processor_times().ok();
        let next = times.map(|times| Glance { taken, times });
        // After a break there is nothing recent to compare with.
        let earlier = std::mem::replace(glance, next)
            .filter(|g| taken.saturating_duration_since(g.taken) < 4 * BEAT);
        let loads = map
            .zip(earlier)
            .zip(glance.as_ref())
            .and_then(|((map, old), new)| map.loads(&old.times, &new.times));
        let mut bench = self.bench();
        if bench.beats() {
            bench.view.pulse = loads.map(|loads| Pulse { taken, loads });
        }
    }
}

/// The counters as they were at the last quick look.
struct Glance {
    taken: Instant,
    times: Vec<CpuTimes>,
}

fn measure(sampler: &mut Sampler, roster: &Roster, poke: bool) -> Result<Option<Reading>, String> {
    let keys = sampler.requests(roster, poke);
    let before = processor_times().map_err(|e| e.to_string())?;
    let measured = keys.into_iter().map(|k| (k, System.measure(k))).collect();
    let after = processor_times().map_err(|e| e.to_string())?;
    let parked = topology::parked().map_err(|e| e.to_string())?;
    Ok(sampler.tick(Tick {
        before: &before,
        after: &after,
        parked: &parked,
        roster,
        measured: &measured,
    }))
}

fn run(shared: &Shared) {
    let mut sampler = None;
    let mut last = None;
    let mut problem = None;
    let mut map = None;
    let mut glance: Option<Glance> = None;
    let mut beat = None;
    loop {
        let (mut bench, sample) = shared.wait(last, beat);
        if bench.mode == Mode::Stop {
            return;
        }
        if !sample {
            drop(bench);
            beat = Some(Instant::now());
            shared.beat(map.as_ref(), &mut glance);
            continue;
        }
        let poke = bench.begin();
        if std::mem::take(&mut bench.reset) {
            map.clone_from(&bench.map);
            sampler = map.clone().map(Sampler::new);
        }
        let mode = bench.mode;
        let roster = bench.roster.clone();
        drop(bench);
        last = Some(Instant::now());
        let appearance = Appearance::probe();
        let reading = match (&mut sampler, mode == Mode::Running) {
            (Some(s), true) => match measure(s, &roster, poke) {
                Ok(reading) => {
                    problem = None;
                    reading
                }
                Err(why) => {
                    s.forget();
                    if problem.as_ref() != Some(&why) {
                        shared.say(&format!("could not measure core load: {why}"));
                        problem = Some(why);
                    }
                    None
                }
            },
            (Some(s), false) => {
                s.forget();
                None
            }
            (None, _) => None,
        };
        let now = clock();
        let finished = Instant::now();
        let mut bench = shared.bench();
        let mut changed = bench.view.appearance != appearance;
        bench.view.appearance = appearance;
        let failure = bench.view.expire(finished);
        if bench.keeps(mode) {
            changed |= reading.is_some() || bench.view.reading.is_some();
            if let Some(r) = &reading {
                bench.view.monitor.take(r, now);
            }
            bench.view.reading = reading;
        }
        drop(bench);
        if let Some(why) = failure {
            shared.say(&format!("Not confirmed: {why}"));
        }
        if changed || failure.is_some() {
            shared.wake();
        }
    }
}

pub(super) fn start(shared: &Arc<Shared>) -> Option<JoinHandle<()>> {
    let owner = Arc::clone(shared);
    match thread::Builder::new()
        .name("corelane-meter".into())
        .spawn(move || run(&owner))
    {
        Ok(thread) => Some(thread),
        Err(error) => {
            shared.say(&format!("could not start the core meter: {error}"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_roster_keeps_the_sample_and_a_repair_does_not() {
        let mut bench = Bench {
            mode: Mode::Running,
            poke: true,
            ..Bench::default()
        };
        assert!(bench.begin());
        // What a new roster does.
        bench.roster = Roster::default();
        bench.poke = true;
        assert!(bench.keeps(Mode::Running));
        // What the answer to a repair does.
        bench.overtake();
        assert!(!bench.keeps(Mode::Running));
        assert!(bench.begin());
        assert!(bench.keeps(Mode::Running));
        assert!(!bench.keeps(Mode::Idle));
        bench.reset = true;
        assert!(!bench.keeps(Mode::Running));
        assert!(!bench.begin());
    }

    #[test]
    fn quick_looks_are_for_moving_bars_only() {
        let mut bench = Bench {
            mode: Mode::Running,
            ..Bench::default()
        };
        assert!(!bench.beats());
        bench.bars = Bars::Moving;
        assert!(bench.beats());
        bench.reset = true;
        assert!(!bench.beats());
        bench.reset = false;
        bench.mode = Mode::Idle;
        assert!(!bench.beats());
    }

    #[test]
    fn the_taskbar_theme_and_local_time_can_be_read() {
        let _ = Appearance::probe();
        let time = clock();
        assert!(time.hour < 24 && time.minute < 60);
    }
}
