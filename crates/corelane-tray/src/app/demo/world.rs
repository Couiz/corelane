//! The made-up computer: a processor, a few programs, and what those do.
//!
//! What a core does is a function of the time, and the counters add it up
//! whenever somebody looks at them. So they agree with each other like those
//! of Windows, and it is the meter of the app that finds out what goes on.

// Loads are fractions, and counters whole numbers of moderate size.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use corelane_core::apply::ApplyError;
use corelane_core::engine::{Member, Reasserted, Reassertion, Roster};
use corelane_core::meter::{
    Core, CoreMap, CoreReading, CpuTimes, Front, Load, Reading, program_file, program_name,
};
use corelane_core::process::{CpuSetIds, Image, Listed, Measured, ProcessError, ProcessKey};
use corelane_core::topology::{CpuSetId, Topology};

use super::situations::{PROCESSORS, STATES, State, WORK, Work};
use crate::scene::{Past, since_1601};

/// The units Windows counts in, in a second.
const TICKS: f64 = 10_000_000.;
/// The most a processor works: the counters are read one after the other, and
/// a little is always idle.
const MOST: f64 = 0.999;

/// Where the work of a program is: how hard it is on each core, by its place
/// in [`World::cores`].
type Weights = Vec<f64>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Main,
    Front,
    Background,
}

struct Program {
    role: Role,
    process: ProcessKey,
    file: &'static str,
    about: Option<&'static str>,
    /// The cores the configuration says, if it says any.
    target: Option<Vec<usize>>,
    /// The cores it may use, or nothing if it may use all.
    allowed: Option<Vec<usize>>,
    weights: Weights,
    /// Whether it lets anybody look at it.
    answers: bool,
    /// Its time so far, in ticks.
    spent: f64,
}

impl Program {
    fn image(&self) -> Image {
        Image::Path(format!(r"C:\Demo\{}", self.file).into())
    }
}

/// How hard cores work at a moment.
struct Moment {
    /// The part of each core that is busy.
    cores: Vec<f64>,
    /// What each program does, in whole processors.
    programs: Vec<f64>,
}

pub(super) struct World {
    processor: usize,
    state: State,
    work: Work,
    topology: Topology,
    /// The physical cores, the upper group and then the lower one.
    cores: Vec<Core>,
    /// How many of them are in the upper group, if there are two.
    upper: Option<usize>,
    /// Which ones are parked, by their place.
    parked: Vec<usize>,
    programs: Vec<Program>,
    began: Instant,
    looked: Instant,
    /// Busy time of each logical processor, in ticks. They go on when another
    /// processor is chosen.
    busy: [f64; 64],
    /// The number of the last process. All are odd, which none of Windows is.
    last: u32,
}

static WORLD: LazyLock<Mutex<World>> = LazyLock::new(|| Mutex::new(World::new()));

pub(super) fn world() -> MutexGuard<'static, World> {
    WORLD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A number from 0 to 1 that looks like chance and is always the same.
fn chance(seed: u64, at: i64) -> f64 {
    let mut mixed = seed
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .wrapping_add(at.cast_unsigned().wrapping_mul(0xd1b5_4a32_d192_ed03));
    for (shift, factor) in [(30, 0xbf58_476d_1ce4_e5b9), (27, 0x94d0_49bb_1331_11eb)] {
        mixed = (mixed ^ (mixed >> shift)).wrapping_mul(factor);
    }
    ((mixed ^ (mixed >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
}

/// The same for a time, without jumps.
fn drift(seed: u64, time: f64) -> f64 {
    let at = time.floor();
    let part = time - at;
    let smooth = part * part * (3. - 2. * part);
    let [from, to] = [0, 1].map(|next| chance(seed, at as i64 + next));
    from + (to - from) * smooth
}

impl Work {
    /// How much of a program's work there is at a time.
    fn level(self, time: f64) -> f64 {
        match self {
            Self::Changing => 0.3 + 0.7 * drift(7, time / 5.),
            Self::Hardly => 0.03,
            Self::Little => 0.2,
            Self::Much => 0.9,
            Self::Full => 1.,
        }
    }

    /// How far a core falls behind that for a moment.
    fn dips(self) -> f64 {
        match self {
            Self::Full => 0.,
            Self::Much => 0.3,
            _ => 0.5,
        }
    }
}

/// Work for all of these cores, not the same on each.
fn uneven(count: usize, on: &[usize], most: f64) -> Weights {
    let mut weights = vec![0.; count];
    for (nth, at) in (0..).zip(on) {
        let part = if nth == 0 { 1. } else { chance(3, nth) };
        weights[*at] = most * (0.4 + 0.6 * part);
    }
    weights
}

/// Work that adds up to this much, most of it on a few of these cores.
fn sparse(count: usize, on: &[usize], sum: f64) -> Weights {
    let mut weights = vec![0.; count];
    let parts = on.iter().map(|at| chance(11, *at as i64).powi(4));
    let all: f64 = parts.clone().sum();
    for (at, part) in on.iter().zip(parts) {
        weights[*at] = (sum * part / all).min(1.);
    }
    weights
}

impl World {
    fn new() -> Self {
        let now = Instant::now();
        let mut world = Self {
            processor: 0,
            state: State::Main,
            work: Work::Changing,
            topology: PROCESSORS[0].topology(),
            cores: Vec::new(),
            upper: None,
            parked: Vec::new(),
            programs: Vec::new(),
            began: now,
            looked: now,
            busy: [0.; 64],
            last: 1,
        };
        world.build();
        world
    }

    pub(super) fn state(&self) -> State {
        self.state
    }

    pub(super) fn topology(&self) -> &Topology {
        &self.topology
    }

    /// Whether the processor has two groups of cores.
    pub(super) fn is_split(&self) -> bool {
        self.upper.is_some()
    }

    /// Whether there are cores to show.
    pub(super) fn is_measured(&self) -> bool {
        !self.cores.is_empty()
    }

    /// Changes to another processor or situation, by their places on the
    /// lists.
    pub(super) fn choose(&mut self, processor: Option<usize>, state: Option<usize>) {
        self.advance();
        if let Some(at) = processor.filter(|at| *at < PROCESSORS.len()) {
            self.processor = at;
            self.topology = PROCESSORS[at].topology();
        }
        if let Some((state, _)) = state.and_then(|at| STATES.get(at)) {
            self.state = *state;
        }
        self.build();
    }

    pub(super) fn load(&mut self, at: usize) {
        self.advance();
        if let Some((work, _)) = WORK.get(at) {
            self.work = *work;
        }
    }

    fn key(&mut self, age: Duration) -> ProcessKey {
        self.last += 2;
        let created = since_1601(SystemTime::now()).and_then(|now| now.checked_sub(age));
        let ticks = created.unwrap_or_default().as_nanos() / 100;
        ProcessKey {
            pid: self.last,
            created: u64::try_from(ticks).unwrap_or_default(),
        }
    }

    fn add(
        &mut self,
        role: Role,
        file: &'static str,
        cores: Option<Vec<usize>>,
        weights: Weights,
    ) -> &mut Program {
        let age = match (role, self.state) {
            (Role::Main, State::MainForHours) => Duration::from_mins(5 * 60 + 12),
            (Role::Main, _) => Duration::from_secs(23 * 60 + 41),
            (Role::Front, _) => Duration::from_secs(48 * 60 + 5),
            (Role::Background, _) => Duration::from_hours(3),
        };
        let process = self.key(age);
        self.programs.push(Program {
            role,
            process,
            file,
            about: None,
            allowed: cores.clone(),
            target: cores,
            weights,
            answers: true,
            spent: 0.,
        });
        let last = self.programs.len() - 1;
        &mut self.programs[last]
    }

    /// Puts together the cores and the programs of the situation.
    fn build(&mut self) {
        let map = CoreMap::of(&self.topology);
        self.upper = match &map {
            Some(CoreMap::Two { upper, .. }) => Some(upper.cores.len()),
            _ => None,
        };
        let banks = map.iter().flat_map(CoreMap::banks);
        self.cores = banks.flat_map(|bank| bank.cores.clone()).collect();
        self.programs.clear();
        self.parked.clear();
        if self.cores.is_empty() {
            return;
        }
        match self.state {
            State::Front
            | State::FrontHeld
            | State::FrontLongName
            | State::FrontPolish
            | State::FrontJapanese
            | State::FrontFileOnly => self.build_front(),
            State::Nothing | State::NothingParked => self.build_nothing(),
            _ => self.build_main(),
        }
    }

    fn build_nothing(&mut self) {
        let count = self.cores.len();
        let all: Vec<_> = (0..count).collect();
        let weights = sparse(count, &all, 0.12 * count as f64);
        self.add(Role::Background, "backup.exe", None, weights);
        let weights = sparse(count, &all, 0.05 * count as f64);
        self.add(Role::Background, "browser.exe", None, weights);
        if self.state == State::NothingParked {
            let from = self.upper.unwrap_or(count / 2);
            self.parked = (from + 1..count).collect();
        }
    }

    fn build_front(&mut self) {
        let count = self.cores.len();
        let all: Vec<_> = (0..count).collect();
        let (file, about) = match self.state {
            State::FrontLongName => (
                "a-photo-editor-with-a-name-that-is-too-long.exe",
                Some("A Photo Editor With a Name That Is Too Long for Any Display 2026"),
            ),
            State::FrontPolish => ("edytor-zdjęć.exe", Some("Żółty Edytor Zdjęć")),
            State::FrontJapanese => ("shashin.exe", Some("写真エディター")),
            State::FrontFileOnly => ("photoedit.exe", None),
            _ => ("photoedit.exe", Some("Photo Editor")),
        };
        let held = match (self.state, self.upper) {
            (State::FrontHeld, Some(upper)) => Some((upper..count).collect::<Vec<_>>()),
            (State::FrontHeld, None) => Some((0..count.div_ceil(2)).collect()),
            _ => None,
        };
        let weights = uneven(count, held.as_ref().unwrap_or(&all), 0.7);
        self.add(Role::Front, file, held, weights).about = about;
        let weights = sparse(count, &all, 0.06 * count as f64);
        self.add(Role::Background, "browser.exe", None, weights);
        let weights = sparse(count, &all, 0.03 * count as f64);
        self.add(Role::Background, "music.exe", None, weights);
    }

    fn build_main(&mut self) {
        let state = self.state;
        let count = self.cores.len();
        let all: Vec<_> = (0..count).collect();
        // Where the main program belongs, and the rest.
        let (home, aside) = match (self.upper, state) {
            (Some(upper), State::MainOnParts) => {
                let some = |at: &usize| *at < upper / 2 || (upper..count - 2).contains(at);
                all.iter().partition(|at| some(at))
            }
            (None, State::MainOnParts) => all.iter().partition(|at| **at < 2 * count / 3),
            (Some(upper), State::MainOnLower) => all.iter().partition(|at| **at >= upper),
            (Some(upper), _) => all.iter().partition(|at| **at < upper),
            (None, _) => (all.clone(), Vec::new()),
        };
        let held = !aside.is_empty();
        let crowded = held && matches!(state, State::Intruder | State::Intruders);
        let file = match state {
            State::MainLongName => {
                "The-Long-Chronicle-of-the-Last-Lighthouse-Keeper-Complete-Edition.exe"
            }
            State::MainCyrillic => "Звёздный путь.exe",
            _ => "Starfall.exe",
        };
        let home_target = held.then(|| home.clone());
        let weights = uneven(count, &home, if crowded { 0.65 } else { 1. });
        let sum: f64 = weights.iter().sum();
        let main = self.add(Role::Main, file, home_target.clone(), weights);
        match state {
            State::Astray if held => {
                let there = uneven(count, &aside, 0.55);
                let both = main.weights.iter().zip(there);
                main.weights = both.map(|(here, there)| here + there).collect();
                main.allowed = Some(all.clone());
            }
            State::MainNotHeld => {
                // It has a rule, and does without.
                main.target = Some(home.clone());
                main.allowed = None;
            }
            State::TwoMain => {
                let weights = sparse(count, &home, 0.2 * sum);
                self.add(Role::Main, "Harbor.exe", home_target, weights);
            }
            _ => {}
        }
        let aside_target = held.then(|| aside.clone());
        let there = if held { &aside } else { &all };
        // As much as leaves no doubt that the main program is not there, also
        // if the cores there have more threads.
        let threads = |on: &[usize]| self.cores[on[0]].processors.len() as f64;
        let sum = sum * threads(&home) / threads(there);
        let some = if state == State::MainAndMuchElse {
            uneven(count, there, 0.8)
        } else {
            sparse(count, there, 0.04 * sum)
        };
        let browser = self.add(Role::Background, "browser.exe", aside_target.clone(), some);
        browser.answers = state != State::AppsUnknown;
        let some = sparse(count, there, 0.015 * sum);
        self.add(Role::Background, "music.exe", aside_target.clone(), some);
        if crowded {
            let others: &[_] = if state == State::Intruder {
                &["render.exe"]
            } else {
                &["render.exe", "encoder.exe", "indexer.exe"]
            };
            for file in others {
                let weights = uneven(count, &home, 0.4 / others.len() as f64);
                let other = self.add(Role::Background, file, aside_target.clone(), weights);
                other.allowed = Some(all.clone());
            }
        }
        if state == State::OthersParked {
            self.parked = aside.iter().skip(1).copied().collect();
        }
    }

    /// What goes on this many seconds after the demo was started.
    fn moment(&self, time: f64) -> Moment {
        let level = self.work.level(time);
        let dips = self.work.dips();
        let mut cores = Vec::new();
        let mut programs = vec![0.; self.programs.len()];
        // Near the top everything there is works.
        let fill = ((level - 0.93) / 0.07).max(0.);
        for (at, core) in self.cores.iter().enumerate() {
            if self.parked.contains(&at) {
                cores.push(0.);
                continue;
            }
            // What belongs to nobody, such as Windows itself.
            let rest = 0.001 + 0.006 * level * drift(50 + at as u64, time);
            let wants = self.programs.iter().zip(0_u64..).map(|(program, nth)| {
                let weight = program.weights[at];
                if weight == 0. {
                    return 0.;
                }
                let seed = 1000 * (nth + 1) + at as u64;
                let dip = 0.6 * drift(seed, time / 1.7) + 0.4 * drift(seed + 500, time / 0.35);
                level * (weight + (1. - weight).max(0.) * fill) * (1. - dips * dip)
            });
            let wants: Vec<_> = wants.collect();
            let sum = rest + wants.iter().sum::<f64>();
            let fit = (MOST / sum).min(1.);
            cores.push(sum * fit);
            for (taken, want) in programs.iter_mut().zip(wants) {
                *taken += want * fit * core.processors.len() as f64;
            }
        }
        Moment { cores, programs }
    }

    fn advance(&mut self) {
        let now = Instant::now();
        let passed = now.saturating_duration_since(self.looked).as_secs_f64();
        let time = self.looked.saturating_duration_since(self.began);
        self.looked = now;
        let moment = self.moment(time.as_secs_f64() + passed / 2.);
        for (core, load) in self.cores.iter().zip(moment.cores) {
            // The first of two siblings has more to do.
            let first = match core.processors.len() {
                2 => (1.3 * load).min(MOST),
                _ => load,
            };
            let mut part = first;
            for index in &core.processors {
                self.busy[usize::from(*index) % 64] += part * passed * TICKS;
                part = 2. * load - first;
            }
        }
        for (program, taken) in self.programs.iter_mut().zip(moment.programs) {
            program.spent += taken * passed * TICKS;
        }
    }

    /// The counters of the logical processors now.
    pub(super) fn times(&mut self) -> Vec<CpuTimes> {
        self.advance();
        let all = self.looked.saturating_duration_since(self.began);
        let all = u64::try_from(all.as_nanos() / 100).unwrap_or_default();
        let times = self.busy.iter().map(|busy| {
            let busy = (*busy as u64).min(all);
            let user = busy / 5 * 4;
            CpuTimes {
                idle: all - busy,
                kernel: all - user,
                user,
            }
        });
        times.collect()
    }

    pub(super) fn parked(&self) -> Vec<CpuSetId> {
        let cores = self.parked.iter().map(|at| &self.cores[*at]);
        cores.flat_map(|core| core.ids.clone()).collect()
    }

    fn sets(&self, cores: &[usize]) -> CpuSetIds {
        let ids = cores.iter().flat_map(|at| &self.cores[*at].ids);
        CpuSetIds::new(ids.map(|id| id.0))
    }

    /// The process with this number.
    pub(super) fn process(&self, pid: u32) -> Option<ProcessKey> {
        let mut processes = self.programs.iter().map(|program| program.process);
        processes.find(|process| process.pid == pid)
    }

    fn read(&self, program: &Program) -> Measured {
        let allowed = program.allowed.as_deref().unwrap_or_default();
        Measured {
            cpu_time: program.spent as u64,
            cpu_sets: self.sets(allowed),
            affinity: Some(u64::MAX),
        }
    }

    pub(super) fn measure(&self, process: ProcessKey) -> Result<Measured, ProcessError> {
        let mut programs = self.programs.iter();
        let program = programs.find(|program| program.process == process);
        let program = program.ok_or(ProcessError::Gone)?;
        if program.answers {
            Ok(self.read(program))
        } else {
            Err(ProcessError::Denied)
        }
    }

    pub(super) fn listed(&mut self) -> Vec<Listed> {
        self.advance();
        let programs = self.programs.iter().map(|program| Listed {
            process: program.process,
            name: program.file.to_owned(),
            cpu_time: program.spent as u64,
        });
        programs.collect()
    }

    /// The program in front, without how much it uses, and what Windows would
    /// say of its process.
    pub(super) fn front(&self) -> Option<(ProcessKey, Front, Measured)> {
        let mut programs = self.programs.iter();
        let program = programs.find(|program| program.role == Role::Front)?;
        let image = program.image();
        let front = Front {
            name: program_name(Some(&image)),
            file: program_file(Some(&image)),
            about: program.about.map(ToOwned::to_owned),
            since: program.process.created,
            usage: None,
        };
        Some((program.process, front, self.read(program)))
    }

    /// Who the engine would have counted and placed.
    pub(super) fn roster(&self) -> Roster {
        let members = |role| {
            let programs = (0..).zip(&self.programs);
            let of = programs.filter(move |(_, program)| program.role == role);
            of.map(move |(nth, program)| Member {
                process: program.process,
                image: Some(program.image()),
                sequence: Some(nth),
                root: (role == Role::Main).then(|| program.image()),
                target: program.target.as_ref().map(|cores| self.sets(cores)),
            })
        };
        let placed = members(Role::Background).filter(|member| member.target.is_some());
        Roster {
            games: members(Role::Main).collect(),
            apps: placed.collect(),
        }
    }

    /// Places these again, as far as the situation lets that be.
    pub(super) fn place_again(&mut self, processes: &[ProcessKey]) -> Vec<Reasserted> {
        self.advance();
        let count = self.cores.len();
        let mut refusals = if self.state == State::Intruders { 2 } else { 0 };
        let mut place = |process: ProcessKey| {
            let mut programs = self.programs.iter_mut();
            let found = programs.find(|program| program.process == process);
            let Some((program, target)) =
                found.and_then(|program| program.target.clone().map(|to| (program, to)))
            else {
                return Reassertion::NoTarget;
            };
            if refusals > 0 {
                refusals -= 1;
                return Reassertion::Failed(ApplyError::Process(ProcessError::Denied));
            }
            // All it does is there now, and little enough for no other alert.
            program.weights = if program.role == Role::Main {
                uneven(count, &target, 1.)
            } else {
                sparse(count, &target, 0.004 * count as f64)
            };
            program.allowed = Some(target);
            Reassertion::Verified
        };
        let answers = processes.iter().map(|process| Reasserted {
            process: *process,
            outcome: place(*process),
        });
        answers.collect()
    }

    /// The last minute, as if the situation had been there all along.
    pub(super) fn past(&self) -> Past {
        let mut past = Past::default();
        let now = Instant::now();
        let time = now.saturating_duration_since(self.began).as_secs_f64();
        for ago in (1..=70).rev() {
            let Some(taken) = now.checked_sub(Duration::from_secs(ago)) else {
                continue;
            };
            let loads = self.moment(time - ago as f64).cores;
            let mut upper: Vec<_> = loads
                .into_iter()
                .map(|load| CoreReading {
                    load: Load {
                        busy: (1000. * load) as u64,
                        total: 1000,
                    },
                    ..CoreReading::default()
                })
                .collect();
            let lower = upper.split_off(self.upper.unwrap_or(upper.len()));
            past.take(&Reading {
                taken,
                split: None,
                upper,
                lower,
                game: None,
            });
        }
        past
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use corelane_core::meter::{Alert, Finding, Monitor, Sampler, Tick, Why};

    use super::super::situations::Processor;
    use super::*;

    /// What the meter of the app finds in a situation with so much to do.
    fn found(processor: usize, state: State, work: usize) -> (Finding, Option<Reading>) {
        let mut world = World::new();
        let at = STATES.iter().position(|(other, _)| *other == state);
        world.choose(Some(processor), at);
        world.load(work);
        watched(&mut world)
    }

    /// What it finds in the next few seconds.
    fn watched(world: &mut World) -> (Finding, Option<Reading>) {
        let Some(map) = CoreMap::of(&world.topology) else {
            return (Finding::None, None);
        };
        let (mut sampler, mut monitor) = (Sampler::new(map), Monitor::default());
        let mut last = None;
        for _ in 0..5 {
            // As if a second had passed.
            world.looked -= Duration::from_secs(1);
            world.began -= Duration::from_secs(1);
            let roster = world.roster();
            let before = world.times();
            let keys = sampler.requests(&roster, true, true).into_iter();
            let measured: BTreeMap<_, _> = keys.map(|key| (key, world.measure(key))).collect();
            let after = world.times();
            let reading = sampler.tick(Tick {
                before: &before,
                after: &after,
                parked: &world.parked(),
                roster: &roster,
                measured: &measured,
            });
            if let Some(reading) = reading {
                monitor.take(&reading);
                last = Some(reading);
            }
        }
        (monitor.shown(), last)
    }

    #[test]
    fn every_situation_can_be_measured_on_every_processor() {
        for (at, processor) in PROCESSORS.iter().enumerate() {
            let measured = CoreMap::of(&processor.topology()).is_some();
            assert_eq!(measured, at + 1 < PROCESSORS.len(), "{}", processor.label);
            for (state, label) in STATES {
                let (_, reading) = found(at, *state, 0);
                assert_eq!(reading.is_some(), measured, "{} {label}", processor.label);
            }
        }
    }

    #[test]
    fn the_meter_finds_what_the_situation_says() {
        for (processor, Processor { label, .. }) in PROCESSORS.iter().enumerate().take(6) {
            for (state, finding) in [
                (State::Main, Finding::Kept),
                (State::MainOnLower, Finding::Kept),
                (State::MainAndMuchElse, Finding::Unclear(Why::OthersBusy)),
                (State::Intruder, Finding::Alert(Alert::Contention)),
                (State::Intruders, Finding::Alert(Alert::Contention)),
                (State::Astray, Finding::Alert(Alert::Spill)),
                (State::OthersParked, Finding::Alert(Alert::Parked)),
                (State::MainNotHeld, Finding::Unclear(Why::GameUnrestricted)),
                (State::AppsUnknown, Finding::Unclear(Why::AppsUnknown)),
                (State::Nothing, Finding::None),
            ] {
                // Not while there is hardly any, or while every core is full.
                for work in [0, 2, 3] {
                    let found = found(processor, state, work).0;
                    assert_eq!(found, finding, "{label} {state:?} {:?}", WORK[work].0);
                }
            }
        }
    }

    #[test]
    fn placing_again_ends_the_alert_unless_it_is_refused() {
        for (state, left) in [(State::Intruder, 0), (State::Intruders, 2)] {
            let mut world = World::new();
            let at = STATES.iter().position(|(other, _)| *other == state);
            world.choose(None, at);
            let apps = world.roster().apps.into_iter();
            let wrong: Vec<_> = apps
                .filter(|app| {
                    let read = world.measure(app.process).unwrap();
                    Some(read.cpu_sets) != app.target
                })
                .map(|app| app.process)
                .collect();
            let answers = world.place_again(&wrong);
            let refused = answers
                .iter()
                .filter(|answer| answer.outcome != Reassertion::Verified);
            assert_eq!(refused.count(), left);
            let after = match state {
                State::Intruder => Finding::Kept,
                _ => Finding::Alert(Alert::Contention),
            };
            assert_eq!(watched(&mut world).0, after);
        }
    }

    #[test]
    fn the_last_minute_has_been_there_all_along() {
        let past = World::new().past();
        assert!(past.loads().len() > 60);
        assert!(past.loads().any(|[upper, _]| upper > 20));
    }
}
