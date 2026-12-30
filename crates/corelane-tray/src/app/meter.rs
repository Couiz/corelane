//! One thread reads the counters. It never keeps a process handle or
//! holds the lock while it talks to Windows.

use std::collections::{BTreeMap, BTreeSet};
use std::ptr::null_mut;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use corelane_core::config::Config;
use corelane_core::engine::{Member, Roster};
use corelane_core::meter::{
    Busiest, Busy, CoreMap, CpuTimes, Front, Load, Reading, Sampler, Tick, processor_times,
};
use corelane_core::process::{ProcessError, ProcessKey, System};
use corelane_core::topology;
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor, SYS_COLOR_INDEX,
};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW};
use windows_sys::core::w;

use super::Shared;
use super::front::Watch;
use crate::model::Status;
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
        Self {
            light: result == 0 && light != 0,
            contrast,
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Idle,
    Running,
    /// Nothing is placed. The cores are still measured, without a game.
    Paused,
    Stop,
}

impl Mode {
    fn measures(self) -> bool {
        matches!(self, Self::Running | Self::Paused)
    }
}

/// What the bars on the screen are doing.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Bars {
    #[default]
    Still,
    Moving,
}

#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // Each is a request of its own.
pub(super) struct Bench {
    pub(super) view: BenchView,
    pub(super) roster: Roster,
    /// The configuration in use.
    pub(super) rules: Option<Arc<Config>>,
    /// The roster that came in during a pause, for when it is over.
    held: Option<Roster>,
    pub(super) map: Option<CoreMap>,
    pub(super) mode: Mode,
    pub(super) reset: bool,
    /// Sample again soon.
    pub(super) poke: bool,
    /// The sample being taken is from before something it has to show.
    pub(super) stale: bool,
    /// There was a pause since the last sample was begun.
    lapsed: bool,
    /// There was a pause, and the engine has not placed every program again.
    resuming: bool,
    /// Whether to look at the cores between two samples.
    pub(super) bars: Bars,
    /// The core map was opened, and nobody has looked for the program in
    /// front since.
    unseen: bool,
    /// Whether the core map says which other program takes the most. Windows
    /// writes down every thread to tell, so it is not asked for nothing.
    others: bool,
}

impl Bench {
    /// Follows a new status. Going into a pause and out of it keeps the
    /// cores on the map. Any other status that is not running starts the
    /// meter over.
    pub(super) fn enter(&mut self, status: &Status) {
        if self.mode != Mode::Stop {
            self.mode = match status {
                Status::Running => Mode::Running,
                Status::Paused => Mode::Paused,
                Status::Starting | Status::Stopped(_) => Mode::Idle,
            };
        }
        match status {
            // The games of before the pause are kept until the engine has
            // looked who is there: a pinned map must not take their clicks
            // meanwhile. The empty roster of the pause is no news.
            Status::Running => self.held = None,
            Status::Paused => {
                self.view.pause();
                // Also if it is over before the sample is.
                self.stale = true;
                self.lapsed = true;
                self.resuming = true;
            }
            Status::Starting | Status::Stopped(_) => {
                self.reset = true;
                self.resuming = false;
                self.view.rest();
            }
        }
        if *status != Status::Paused
            && let Some(roster) = self.held.take()
        {
            self.roster = roster;
        }
    }

    /// Follows whether the core map is open. Returns whether that is new.
    pub(super) fn follow(&mut self, bars: Bars) -> bool {
        if std::mem::replace(&mut self.bars, bars) == bars {
            return false;
        }
        // What is in front now may not be when it is opened again, and the
        // first picture is drawn before that is known.
        self.view.front = None;
        self.view.busiest = None;
        if bars == Bars::Moving {
            self.unseen = true;
            self.poke = true;
        }
        true
    }

    /// Follows whether the busiest of the other programs is to be found.
    /// Returns whether there is to be another sample soon.
    pub(super) fn seek(&mut self, others: bool) -> bool {
        let before = std::mem::replace(&mut self.others, others);
        let new = others && !before;
        self.poke |= new;
        new
    }

    /// Takes a new roster. The engine lets go of every process when it
    /// pauses, but the games are still there, and a pinned map has to stay
    /// above them.
    pub(super) fn enrol(&mut self, roster: Roster) {
        if self.mode == Mode::Paused {
            self.held = Some(roster);
            return;
        }
        // What was found about a program that belongs elsewhere now does not
        // hold, and a repair would not do what its key says.
        if moved(&self.roster, &roster) {
            self.view.monitor.fixed();
        }
        // The samples since the pause ended are from before that.
        if std::mem::take(&mut self.resuming) {
            self.stale = true;
            self.lapsed = true;
        }
        self.roster = roster;
    }

    /// Starts a pass with what is known now. Returns whether it was asked
    /// for.
    fn begin(&mut self) -> bool {
        self.stale = false;
        std::mem::take(&mut self.poke)
    }

    /// Has the sampler begin anew if there is another engine, or if there was
    /// a pause since the last sample.
    fn prepare(&mut self, map: &mut Option<CoreMap>, sampler: &mut Option<Sampler>) {
        if std::mem::take(&mut self.reset) {
            map.clone_from(&self.map);
            *sampler = map.clone().map(Sampler::new);
        }
        if std::mem::take(&mut self.lapsed) {
            sampler.iter_mut().for_each(Sampler::lapse);
        }
    }

    /// The games of before a pause, while there is one: nobody tells when
    /// one of them ends.
    fn kept(&self) -> Vec<ProcessKey> {
        let games = self.roster.games.iter().map(|game| game.process);
        games.filter(|_| self.mode == Mode::Paused).collect()
    }

    /// Has the sample being taken thrown away and another taken soon.
    pub(super) fn overtake(&mut self) {
        self.stale = true;
        self.poke = true;
    }

    /// Whether quick looks have a use now.
    fn beats(&self) -> bool {
        self.bars == Bars::Moving && self.mode.measures() && !self.reset
    }

    /// Whether a sample begun in this mode still stands. A pause, a new
    /// engine or a repair can overtake it. A newer roster only asks for
    /// the next one: a game that starts or ends changes the roster several
    /// times a second, and dropping those samples left the map without
    /// cores.
    ///
    /// Nor is one kept from after a pause until every program is back on its
    /// cores, which the first roster tells.
    fn keeps(&self, mode: Mode) -> bool {
        let resuming = self.resuming && mode == Mode::Running;
        !self.reset && !self.stale && !resuming && self.mode == mode
    }

    /// Shows what a pass found. One without a result, because the counters
    /// disagreed or have only just started, leaves the last reading, which
    /// is shown until it is too old. A failed one takes it away. Returns
    /// whether there is something to draw.
    fn settle(&mut self, found: Result<Option<Reading>, ()>) -> bool {
        let had = self.view.reading.is_some();
        match found {
            Ok(Some(reading)) => {
                self.view.monitor.take(&reading);
                self.view.past.take(&reading);
                self.view.reading = Some(reading);
            }
            Ok(None) => {}
            Err(()) => self.view.reading = None,
        }
        had || self.view.reading.is_some()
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
            } else if bench.mode.measures() {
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
    /// it draws the next frame. While none can be had, the last one stands
    /// for half a second and then the bars follow the samples, which say
    /// what is wrong.
    fn beat(&self, map: &CoreMap, glance: &mut Option<Glance>) {
        let taken = Instant::now();
        let Ok(times) = processor_times() else {
            return;
        };
        let Some(loads) = Glance::look(glance, map, taken, times) else {
            return;
        };
        let mut bench = self.bench();
        if bench.beats() {
            bench.view.pulse = Some(Pulse { taken, loads });
        }
    }
}

/// The counters as they were at a quick look.
struct Glance {
    taken: Instant,
    times: Vec<CpuTimes>,
}

impl Glance {
    /// Compares the counters with the last ones and keeps them for the next
    /// look. Windows now and then takes a few ticks of idle time back. Such
    /// counters are passed over: the next look compares with the ones
    /// before, unless those are too old by then.
    fn look(
        last: &mut Option<Self>,
        map: &CoreMap,
        taken: Instant,
        times: Vec<CpuTimes>,
    ) -> Option<Vec<Vec<Load>>> {
        let recent = last
            .as_ref()
            .filter(|g| taken.saturating_duration_since(g.taken) < 4 * BEAT);
        let loads = recent.and_then(|g| map.loads(&g.times, &times));
        if recent.is_none() || loads.is_some() {
            *last = Some(Self { taken, times });
        }
        loads
    }
}

/// Whether a process that is in both belongs on other cores now.
fn moved(old: &Roster, new: &Roster) -> bool {
    fn all(roster: &Roster) -> impl Iterator<Item = &Member> {
        roster.games.iter().chain(&roster.apps)
    }
    let targets: BTreeMap<_, _> = all(new).map(|m| (m.process, &m.target)).collect();
    all(old).any(|m| targets.get(&m.process).is_some_and(|now| **now != m.target))
}

/// Whether a process is still there. One that will not say is.
fn is_there(process: ProcessKey) -> bool {
    // Not just its key, which one that ended has while somebody holds on to it.
    match System.details(process.pid) {
        Ok(now) => now.process == process,
        Err(error) => error != ProcessError::Gone,
    }
}

fn measure(
    sampler: &mut Sampler,
    roster: &Roster,
    (poke, open): (bool, bool),
) -> Result<Option<Reading>, String> {
    let keys = sampler.requests(roster, poke, open);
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

/// What is told of single programs, only while the core map is open.
#[derive(Default)]
struct Programs {
    watch: Watch,
    busiest: Busiest,
    /// Why the busiest one could not be looked for the last time.
    problem: Option<ProcessError>,
}

impl Programs {
    /// Forgets everything: nobody looks.
    fn rest(&mut self) {
        self.watch.rest();
        self.busiest.rest();
    }

    /// The program in front, if no main program runs, and if asked for the
    /// busiest one of the others: neither that nor a main one with its
    /// children. Also whether the next look can say more than this one.
    fn look(
        &mut self,
        map: &CoreMap,
        roster: &Roster,
        others: bool,
        rules: impl Fn() -> Option<Arc<Config>>,
        say: impl Fn(&str),
    ) -> (Option<Front>, Option<Busy>, bool) {
        let front = if roster.games.is_empty() {
            self.watch.look(map, rules)
        } else {
            self.watch.rest();
            None
        };
        let (front, first) = front.map_or((None, false), |(front, first)| (Some(front), first));
        let taken = Instant::now();
        let listed = match others.then(|| System.times()).transpose() {
            Ok(listed) => listed,
            Err(error) => {
                if self.problem.replace(error) != Some(error) {
                    say(&format!("could not find the busiest program: {error}"));
                }
                self.busiest.rest();
                return (front, None, first);
            }
        };
        let Some(listed) = listed else {
            self.busiest.rest();
            return (front, None, first);
        };
        self.problem = None;
        let cores = map.banks().flat_map(|bank| &bank.cores);
        let threads = cores.map(|core| core.processors.len()).sum();
        let games: BTreeSet<_> = roster.games.iter().map(|m| m.process).collect();
        let busy = self.busiest.look(taken, threads, &listed, |process| {
            let titled = front.is_some() && self.watch.found(&process.name);
            titled || games.contains(&process.process)
        });
        (front, busy, first || self.busiest.is_new())
    }
}

fn run(shared: &Shared) {
    let mut sampler = None;
    let mut last = None;
    let mut problem = None;
    let mut map = None;
    let mut glance: Option<Glance> = None;
    let mut beat = None;
    let mut programs = Programs::default();
    loop {
        let (mut bench, sample) = shared.wait(last, beat);
        if bench.mode == Mode::Stop {
            return;
        }
        if !sample {
            drop(bench);
            beat = Some(Instant::now());
            if let Some(map) = &map {
                shared.beat(map, &mut glance);
            }
            continue;
        }
        let poke = bench.begin();
        bench.prepare(&mut map, &mut sampler);
        let mode = bench.mode;
        let mut gone = bench.kept();
        let open = bench.bars == Bars::Moving;
        let others = bench.others;
        if std::mem::take(&mut bench.unseen) {
            programs.rest();
        }
        let roster = if mode == Mode::Running {
            bench.roster.clone()
        } else {
            Roster::default()
        };
        drop(bench);
        last = Some(Instant::now());
        gone.retain(|process| !is_there(*process));
        let appearance = Appearance::probe();
        let found = match (&mut sampler, mode.measures()) {
            (Some(s), true) => match measure(s, &roster, (poke, open)) {
                Ok(reading) => {
                    problem = None;
                    Ok(reading)
                }
                Err(why) => {
                    s.forget();
                    if problem.as_ref() != Some(&why) {
                        shared.trouble(&format!("could not measure core load: {why}"));
                        problem = Some(why);
                    }
                    Err(())
                }
            },
            (Some(s), false) => {
                s.forget();
                Err(())
            }
            (None, _) => Err(()),
        };
        let (front, busy, first) = match &map {
            Some(map) if open && mode == Mode::Running => {
                let rules = || shared.bench().rules.clone();
                programs.look(map, &roster, others, rules, |what| shared.trouble(what))
            }
            _ => {
                programs.rest();
                (None, None, false)
            }
        };
        let finished = Instant::now();
        let mut bench = shared.bench();
        let mut changed = bench.view.appearance != appearance;
        bench.view.appearance = appearance;
        let failure = bench.view.expire(finished);
        bench.roster.games.retain(|m| !gone.contains(&m.process));
        if bench.keeps(mode) {
            changed |= bench.settle(found);
            // How much they use takes a second look, which need not wait.
            bench.poke |= first;
            // Closed in the meantime, or opened again: the next look finds it.
            let current = bench.bars == Bars::Moving && !bench.unseen;
            let (front, busy) = (front.filter(|_| current), busy.filter(|_| current));
            changed |= bench.view.front != front || bench.view.busiest != busy;
            bench.view.front = front;
            bench.view.busiest = busy;
        }
        drop(bench);
        if let Some(why) = failure {
            shared.trouble(&format!("Not confirmed: {why}"));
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
            shared.trouble(&format!("could not start the core meter: {error}"));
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
    fn a_pass_without_a_result_leaves_the_cores_on_the_map() {
        let mut bench = Bench::default();
        assert!(!bench.settle(Ok(None)));
        let reading = crate::scene::tests::reading();
        let taken = reading.taken;
        assert!(bench.settle(Ok(Some(reading))));
        // Drawn again all the same: it may have become too old.
        assert!(bench.settle(Ok(None)));
        assert_eq!(bench.view.reading.as_ref().map(|r| r.taken), Some(taken));
        assert!(bench.settle(Err(())));
        assert!(bench.view.reading.is_none());
        assert!(!bench.settle(Err(())));
    }

    #[test]
    fn a_map_opened_again_starts_with_nobody_in_front() {
        let mut bench = Bench::default();
        assert!(!bench.follow(Bars::Still));
        assert!(bench.follow(Bars::Moving) && bench.unseen && bench.poke);
        assert!(!bench.follow(Bars::Moving));
        bench.unseen = false;
        bench.view.front = Some(crate::scene::tests::front());
        assert!(bench.follow(Bars::Still) && !bench.unseen);
        // Before it is opened again, for its first picture.
        assert_eq!(bench.view.front, None);
        assert!(bench.follow(Bars::Moving) && bench.unseen);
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
        bench.mode = Mode::Paused;
        assert!(bench.beats());
        bench.mode = Mode::Idle;
        assert!(!bench.beats());
    }

    #[test]
    fn a_pause_keeps_the_cores_and_the_games_but_a_stop_does_not() {
        use corelane_core::process::ProcessKey;
        let game = Roster {
            games: vec![Member {
                process: ProcessKey { pid: 4, created: 2 },
                image: None,
                sequence: None,
                root: None,
                target: None,
            }],
            ..Roster::default()
        };
        let mut bench = Bench::default();
        bench.enter(&Status::Running);
        bench.enrol(game.clone());
        assert!(bench.settle(Ok(Some(crate::scene::tests::reading()))));
        bench.enter(&Status::Paused);
        assert!(bench.mode == Mode::Paused && !bench.reset);
        assert!(bench.view.reading.is_some());
        // The sample being taken still has the game in it.
        assert!(!bench.keeps(Mode::Running));
        // Gone on so soon that the engine has no new roster to tell.
        bench.enter(&Status::Running);
        assert_eq!(bench.roster, game);
        bench.enter(&Status::Paused);
        bench.enrol(Roster::default());
        assert_eq!(bench.roster, game);
        // It is still there until the engine has looked.
        bench.enter(&Status::Running);
        assert_eq!(bench.roster, game);
        bench.enrol(Roster::default());
        assert_eq!(bench.roster, Roster::default());
        assert!(bench.view.reading.is_some() && !bench.reset);
        bench.enter(&Status::Stopped("why".into()));
        assert!(bench.mode == Mode::Idle && bench.reset);
        assert!(bench.view.reading.is_none());
        bench.mode = Mode::Stop;
        bench.enter(&Status::Paused);
        assert!(bench.mode == Mode::Stop);
    }

    #[test]
    fn a_program_that_belongs_elsewhere_now_is_judged_anew() {
        use corelane_core::process::CpuSetIds;
        let app = |target: u32| Roster {
            apps: vec![Member {
                process: ProcessKey { pid: 8, created: 2 },
                image: None,
                sequence: None,
                root: None,
                target: Some(CpuSetIds::new([target])),
            }],
            ..Roster::default()
        };
        let mut bench = Bench {
            mode: Mode::Running,
            ..Bench::default()
        };
        bench.enrol(app(1));
        for _ in 0..3 {
            bench.settle(Ok(Some(crate::scene::tests::reading())));
        }
        let found = bench.view.monitor.shown();
        assert_ne!(found, corelane_core::meter::Finding::None);
        bench.enrol(app(1));
        assert_eq!(bench.view.monitor.shown(), found);
        bench.enrol(app(2));
        let found = bench.view.monitor.shown();
        assert_eq!(found, corelane_core::meter::Finding::None);
    }

    #[test]
    fn a_pause_that_is_over_soon_leaves_its_mark_on_the_samples() {
        let mut bench = Bench::default();
        bench.enter(&Status::Running);
        bench.begin();
        assert!(bench.keeps(Mode::Running));
        bench.enter(&Status::Paused);
        bench.enter(&Status::Running);
        assert!(!bench.keeps(Mode::Running));
        bench.begin();
        assert!(bench.lapsed);
        bench.prepare(&mut None, &mut None);
        // However many are taken before every program is where it belongs.
        assert!(!bench.lapsed && !bench.keeps(Mode::Running));
        bench.enrol(Roster::default());
        assert!(bench.lapsed && !bench.keeps(Mode::Running));
        bench.begin();
        bench.prepare(&mut None, &mut None);
        bench.enrol(Roster::default());
        assert!(!bench.lapsed && bench.keeps(Mode::Running));
    }

    #[test]
    fn a_process_that_ended_is_not_there_whoever_has_its_id() {
        let own = System.key(std::process::id()).unwrap();
        assert!(is_there(own));
        assert!(!is_there(ProcessKey { created: 1, ..own }));
    }

    #[test]
    fn a_counter_that_goes_back_costs_one_look_and_no_more() {
        use corelane_core::meter::{Bank, Core};
        let core = Core {
            processors: vec![0],
            ..Core::default()
        };
        let map = CoreMap::One(Bank { cores: vec![core] });
        let start = Instant::now();
        let mut last = None;
        let mut look = |beat, idle, user| {
            let times = CpuTimes {
                idle,
                kernel: idle,
                user,
            };
            Glance::look(&mut last, &map, start + BEAT * beat, vec![times])
        };
        let load = |busy, total| Some(vec![vec![Load { busy, total }]]);
        assert_eq!(look(0, 100, 0), None);
        assert_eq!(look(1, 150, 50), load(50, 100));
        assert_eq!(look(2, 140, 60), None);
        // Compared with the look before the bad one.
        assert_eq!(look(3, 200, 100), load(50, 100));
        // After a break the counters only start again.
        assert_eq!(look(7, 600, 100), None);
        assert_eq!(look(8, 600, 200), load(100, 100));
        // Counters that stay behind are taken as they are in the end.
        assert_eq!(look(9, 0, 200), None);
        assert_eq!(look(12, 0, 300), None);
        assert_eq!(look(13, 0, 400), load(100, 100));
    }

    #[test]
    fn the_taskbar_theme_can_be_read() {
        let _ = Appearance::probe();
    }

    #[test]
    fn the_busiest_program_is_known_from_the_second_look_on() {
        let Some(map) = CoreMap::of(&topology::detect().unwrap()) else {
            return;
        };
        let own = Member {
            process: System.key(std::process::id()).unwrap(),
            image: None,
            sequence: None,
            root: None,
            target: None,
        };
        let roster = Roster {
            games: vec![own],
            ..Roster::default()
        };
        let mut programs = Programs::default();
        let never = |what: &str| panic!("{what}");
        let (front, busy, again) = programs.look(&map, &roster, true, || None, never);
        assert!(front.is_none() && busy.is_none() && again);
        thread::sleep(Duration::from_millis(100));
        let (_, busy, again) = programs.look(&map, &roster, true, || None, never);
        let load = busy.unwrap().load;
        assert!(load.busy <= load.total && !again, "{load:?}");
        // Nobody wants to know, and then somebody does again.
        assert!(
            programs
                .look(&map, &roster, false, || None, never)
                .1
                .is_none()
        );
        assert!(programs.look(&map, &roster, true, || None, never).2);
    }

    #[test]
    fn the_other_programs_are_looked_at_soon_after_somebody_asks() {
        let mut bench = Bench::default();
        assert!(!bench.seek(false) && !bench.poke);
        assert!(bench.seek(true) && bench.poke);
        bench.poke = false;
        assert!(!bench.seek(true) && !bench.poke);
        assert!(!bench.seek(false) && !bench.poke);
        assert!(bench.seek(true));
    }
}
