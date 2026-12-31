use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use super::usage::shown;
use super::{Bank, Bounds, Core, CoreMap, Cores, CpuTimes, Home, Load, Split, Usage};
use super::{program_file, program_name};
use crate::engine::{Member, Roster};
use crate::process::{CpuSetIds, Image, Measured, ProcessError, ProcessKey};
use crate::topology::CpuSetId;

type Measurements = BTreeMap<ProcessKey, Result<Measured, ProcessError>>;

/// Processor snapshots around one pass over the processes.
#[derive(Clone, Copy)]
pub struct Tick<'a> {
    /// Just before reading the first process.
    pub before: &'a [CpuTimes],
    /// Just after the last.
    pub after: &'a [CpuTimes],
    /// Parked logical processors.
    pub parked: &'a [CpuSetId],
    /// Who the engine counted at the start of this pass.
    pub roster: &'a Roster,
    /// Only the processes asked this time.
    pub measured: &'a Measurements,
}

/// What one physical core did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoreReading {
    /// Counted from 0 over all physical cores of the processor.
    pub number: u8,
    /// Sum over siblings before rounding.
    pub load: Load,
    /// Every sibling reported parked.
    pub parked: bool,
}

/// A process whose defaults include cores of the other bank.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offender {
    /// Which process the engine can place again.
    pub process: ProcessKey,
    /// Its display name.
    pub name: String,
}

/// What the default CPU Sets permit, independent of where work ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Assignment {
    /// Nobody to measure.
    Absent,
    /// A game has no default CPU Sets, although its rule gives it some.
    Unrestricted,
    /// Some defaults could not be read.
    Unknown,
    /// All the defaults were read.
    Known {
        /// Cores selected in the expected bank.
        assigned: Vec<bool>,
        /// Cores selected outside a process's own target in the other bank.
        extra: Vec<bool>,
        /// Who contributed to the extra marks.
        offenders: Vec<Offender>,
    },
}

impl Assignment {
    /// Processes known to have defaults in the wrong bank.
    pub fn offenders(&self) -> &[Offender] {
        match self {
            Self::Known { offenders, .. } => offenders,
            _ => &[],
        }
    }

    /// The name for one offender, or a count for several.
    pub fn source(&self) -> Option<String> {
        match self.offenders() {
            [] => None,
            [one] => Some(one.name.clone()),
            many => Some(format!("{} apps", many.len())),
        }
    }
}

/// Process time and the limits the bank counters put on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameReading {
    /// Where all the games belong.
    pub home: Home,
    /// Whether the configuration has other programs on the games' own bank
    /// as well.
    pub shared: bool,
    /// Where the managed apps are: across from the games or, if those have no
    /// bank of their own, where they were moved to.
    pub aside: Home,
    /// The program of the oldest game.
    pub root: Option<Image>,
    /// Its name.
    pub name: String,
    /// Its file, without the folder.
    pub file: String,
    /// Other distinct games.
    pub more: usize,
    /// When the oldest game was started, in the 100-nanosecond ticks since
    /// 1601 in which Windows counts.
    pub since: u64,
    /// Time of all the games, including their children.
    pub g: Option<u64>,
    /// Where they run, and how much of that they take.
    pub usage: Option<Usage>,
    /// Time of managed apps with unexpected assignments.
    pub x: Option<u64>,
    /// Busy time on the games' own bank, or on all cores if they have none.
    pub a: Bounds,
    /// Busy time on the other bank, zero if they have none of their own.
    pub b: Bounds,
    /// What the game can use.
    pub game_sets: Assignment,
    /// What managed apps can use.
    pub app_sets: Assignment,
    /// The cores managed apps can use and the games cannot, on whichever bank
    /// they are. Only known of games without a bank of their own.
    pub apart: Option<Cores>,
}

impl GameReading {
    /// The title for all games running together.
    pub fn title(&self) -> String {
        self.counted(&self.name)
    }

    /// The same with the file in place of the name.
    pub fn files(&self) -> String {
        self.counted(&self.file)
    }

    fn counted(&self, name: &str) -> String {
        if self.more == 0 {
            name.to_owned()
        } else {
            format!("{name} +{}", self.more)
        }
    }
}

/// A complete interval between samples.
#[derive(Clone, Debug)]
pub struct Reading {
    /// When the last sample was taken.
    pub taken: Instant,
    /// How the two banks differ, if there are two.
    pub split: Option<Split>,
    /// Upper or only bank in physical order.
    pub upper: Vec<CoreReading>,
    /// Lower bank in physical order, empty on a single bank.
    pub lower: Vec<CoreReading>,
    /// Process measurements, only while playing.
    pub game: Option<GameReading>,
}

fn games(members: &[Member]) -> Option<(Option<&Image>, usize, u64)> {
    let oldest = members
        .iter()
        .min_by_key(|m| (m.sequence.unwrap_or(u64::MAX), m.process.created))?;
    let mut roots = Vec::new();
    for root in members.iter().filter_map(|m| m.root.as_ref()) {
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    Some((
        oldest.root.as_ref(),
        roots.len().saturating_sub(1),
        oldest.process.created,
    ))
}

impl Bank {
    fn contains(&self, target: &CpuSetIds) -> bool {
        !target.ids().is_empty()
            && target
                .ids()
                .iter()
                .all(|id| self.cores.iter().any(|c| c.ids.contains(&CpuSetId(*id))))
    }

    fn touches(&self, target: &CpuSetIds) -> bool {
        let mut ids = self.cores.iter().flat_map(|core| &core.ids);
        ids.any(|id| target.ids().contains(&id.0))
    }

    fn read(&self, previous: &Baseline, tick: &Tick<'_>) -> Option<(Vec<CoreReading>, Bounds)> {
        let mut bounds = Bounds::default();
        let mut readings = Vec::new();
        for core in &self.cores {
            let load = core.load(&previous.before, tick.before)?;
            let inner = core.busy(&previous.after, tick.before)?;
            let outer = core.busy(&previous.before, tick.after)?;
            // Reject busy time that goes back even inside a single pass.
            // Idle time does now and then, and is no reason to lose the
            // whole reading.
            core.busy(&previous.before, &previous.after)?;
            core.busy(tick.before, tick.after)?;
            bounds.min = bounds.min.checked_add(inner)?;
            bounds.max = bounds.max.checked_add(outer)?;
            readings.push(CoreReading {
                number: core.number,
                load,
                parked: core.ids.iter().all(|id| tick.parked.contains(id)),
            });
        }
        Some((readings, bounds))
    }
}

fn extra(id: CpuSetId, sets: &CpuSetIds, target: &CpuSetIds) -> bool {
    sets.ids().contains(&id.0) && !target.ids().contains(&id.0)
}

fn assignment<'a>(
    members: impl Iterator<Item = &'a Member>,
    own: &Bank,
    other: &Bank,
    game: bool,
    read: &Measurements,
) -> Assignment {
    // One that may use some cores of the other bank can work there without
    // anything being wrong, and no counter tells on which of them it did.
    let strays = |target: &CpuSetIds| !other.touches(target);
    let mut assigned = vec![false; own.cores.len()];
    let mut marks = vec![false; other.cores.len()];
    let mut offenders = Vec::new();
    let mut unknown = false;
    let mut present = false;
    for member in members {
        let found = read.get(&member.process);
        if matches!(found, Some(Err(ProcessError::Gone))) {
            continue;
        }
        present = true;
        let Some(target) = &member.target else {
            return Assignment::Unrestricted;
        };
        let Some(Ok(measurement)) = found else {
            unknown = true;
            continue;
        };
        let sets = &measurement.cpu_sets;
        if game && sets.ids().is_empty() {
            return Assignment::Unrestricted;
        }
        for (lit, core) in assigned.iter_mut().zip(&own.cores) {
            *lit |= core.ids.iter().any(|id| sets.ids().contains(&id.0));
        }
        let mut contributes = false;
        for (lit, core) in marks.iter_mut().zip(&other.cores) {
            // Hardly any has one of these, and only then is the rest asked.
            if core.ids.iter().any(|&id| extra(id, sets, target)) && strays(target) {
                *lit = true;
                contributes = true;
            }
        }
        if contributes {
            offenders.push(Offender {
                process: member.process,
                name: program_name(member.image.as_ref()),
            });
        }
    }
    if !present {
        Assignment::Absent
    } else if unknown {
        Assignment::Unknown
    } else {
        Assignment::Known {
            assigned,
            extra: marks,
            offenders,
        }
    }
}

/// The two banks as the games see them.
#[derive(Clone, Copy)]
struct Sides<'a> {
    /// Where they belong.
    own: &'a Bank,
    other: &'a Bank,
    /// Which one the other is.
    aside: Home,
}

struct Baseline {
    before: Vec<CpuTimes>,
    after: Vec<CpuTimes>,
    times: BTreeMap<ProcessKey, u64>,
    games: BTreeSet<ProcessKey>,
    home: Home,
    /// Where the games may run.
    usage: Option<Usage>,
}

impl Baseline {
    fn delta(&self, keys: impl Iterator<Item = ProcessKey>, now: &Measurements) -> Option<u64> {
        let mut total = None;
        for key in keys {
            let time = now.get(&key)?.as_ref().ok()?.cpu_time;
            let delta = time.checked_sub(*self.times.get(&key)?)?;
            total = Some(delta.checked_add(total.unwrap_or_default())?);
        }
        total
    }
}

/// Keeps one interval of counters and the latest app defaults.
pub struct Sampler {
    map: CoreMap,
    previous: Option<Baseline>,
    roster: Roster,
    latest: Measurements,
    cycle: u8,
}

impl Sampler {
    /// Starts without a baseline.
    pub fn new(map: CoreMap) -> Self {
        Self {
            map,
            previous: None,
            roster: Roster::default(),
            latest: BTreeMap::new(),
            cycle: 0,
        }
    }

    /// Start a fresh interval after a pause or failed read.
    pub fn forget(&mut self) {
        self.previous = None;
        self.cycle = 0;
        self.latest
            .retain(|_, r| matches!(r, Err(ProcessError::Denied)));
    }

    /// Starts the times of the processes anew and keeps those of the cores.
    /// Nothing was placed for a while, so what the programs did since the
    /// last sample says nothing about their cores.
    pub fn lapse(&mut self) {
        if let Some(previous) = &mut self.previous {
            previous.games.clear();
            previous.times.clear();
            previous.usage = None;
        }
        // What they may use has changed as well.
        self.cycle = 4;
    }

    /// The bank the games belong on and the one the managed apps are on, if
    /// there are two. Games on both have none of their own. Then it goes by
    /// the apps, so that what was moved out of the way can still be shown.
    fn sides(&self, home: Home, roster: &Roster) -> Option<Sides<'_>> {
        let CoreMap::Two { upper, lower, .. } = &self.map else {
            return None;
        };
        let on = |bank: &Bank| {
            let targets = roster.apps.iter().filter_map(|m| m.target.as_ref());
            targets.filter(|target| bank.touches(target)).count()
        };
        let below = match home {
            Home::Upper => true,
            Home::Lower => false,
            // Where most of them are: some may have rules of their own.
            Home::Both => on(lower) >= on(upper),
        };
        let (own, other, aside) = if below {
            (upper, lower, Home::Lower)
        } else {
            (lower, upper, Home::Upper)
        };
        Some(Sides { own, other, aside })
    }

    /// Where the games may run. Nothing if Windows does not say so of each:
    /// a rule only tells what was asked for.
    fn usage(&self, roster: &Roster) -> Option<Usage> {
        let mut limits = Vec::new();
        for member in &roster.games {
            match self.latest.get(&member.process) {
                Some(Ok(read)) => limits.push((&read.cpu_sets, read.affinity)),
                Some(Err(ProcessError::Gone)) => {}
                _ => return None,
            }
        }
        self.map.usage(limits)
    }

    fn home(&self, roster: &Roster) -> Home {
        let CoreMap::Two { upper, lower, .. } = &self.map else {
            return Home::Both;
        };
        let all_on = |bank: &Bank| {
            let mut targets = roster.games.iter().map(|m| m.target.as_ref());
            targets.all(|target| target.is_some_and(|t| bank.contains(t)))
        };
        if all_on(upper) {
            Home::Upper
        } else if all_on(lower) {
            Home::Lower
        } else {
            Home::Both
        }
    }

    /// What there is to say about the games, if there are any.
    fn playing(
        &self,
        (previous, current): (&Baseline, &Baseline),
        tick: &Tick<'_>,
        (a, b): (Bounds, Bounds),
    ) -> Option<GameReading> {
        let roster = tick.roster;
        let (root, more, since) = games(&roster.games)?;
        let home = current.home;
        // Time from before the games were moved to another bank says nothing
        // about the one they are on now.
        let g = if previous.games == current.games && previous.home == home {
            previous.delta(current.games.iter().copied(), tick.measured)
        } else {
            None
        };
        let then = previous.usage.map(|usage| usage.cpus);
        let usage = current.usage;
        let usage = usage.map(|usage| usage.measured(then, g, &previous.before, tick.before));
        let sides = self.sides(home, roster);
        let (mut game_sets, mut app_sets) = (Assignment::Absent, Assignment::Absent);
        let mut shared = false;
        if let Some(Sides { own, other, .. }) = sides {
            if home != Home::Both {
                game_sets = assignment(roster.games.iter(), own, other, true, &self.latest);
                let mut targets = roster.apps.iter().filter_map(|m| m.target.as_ref());
                shared = targets.any(|target| own.touches(target));
            }
            let apps = roster.apps.iter().filter(|m| {
                let target = m.target.as_ref();
                target.is_some_and(|target| other.touches(target))
            });
            app_sets = assignment(apps, other, own, false, &self.latest);
        }
        let offenders = app_sets.offenders().iter().map(|m| m.process);
        Some(GameReading {
            home,
            shared,
            aside: sides.map_or(Home::Lower, |sides| sides.aside),
            root: root.cloned(),
            name: program_name(root),
            file: shown(&program_file(root)),
            more,
            since,
            g,
            usage,
            x: previous.delta(offenders, tick.measured),
            a,
            b,
            game_sets,
            app_sets,
            apart: self.apart(home, roster, usage),
        })
    }

    /// The cores that managed apps were given and the games do without. None
    /// if the games have a bank of their own, or if Windows does not say.
    fn apart(&self, home: Home, roster: &Roster, usage: Option<Usage>) -> Option<Cores> {
        let theirs = usage?.cores.filter(|_| home == Home::Both)?;
        let mut sets = Vec::new();
        for app in Self::managed(roster, None) {
            match self.latest.get(&app.process) {
                Some(Ok(read)) => sets.push(&read.cpu_sets),
                Some(Err(ProcessError::Gone)) => {}
                _ => return None,
            }
        }
        let given = |core: &&Core| {
            let mut ids = core.ids.iter();
            ids.any(|id| sets.iter().any(|set| set.ids().contains(&id.0)))
        };
        let banks = match &self.map {
            CoreMap::Two { upper, lower, .. } => [Some(upper), Some(lower)],
            CoreMap::One(bank) => [Some(bank), None],
        };
        let cores = banks.into_iter().flatten().flat_map(|bank| &bank.cores);
        let numbers = cores.filter(given).map(|core| core.number);
        Some(Cores::of(numbers.filter(|number| !theirs.has(*number))))
    }

    /// The programs that were given cores: those on the other bank, or all
    /// of them if the games have no bank of their own. They may have some of
    /// the games' cores too, if the configuration says so.
    fn managed<'a>(
        roster: &'a Roster,
        sides: Option<Sides<'a>>,
    ) -> impl Iterator<Item = &'a Member> {
        roster.apps.iter().filter(move |m| {
            m.target
                .as_ref()
                .is_some_and(|target| sides.is_none_or(|sides| sides.other.touches(target)))
        })
    }

    /// Which keys to open this pass. A poke forces fresh app defaults. On a
    /// single bank those are for the marks of the core map and nothing else,
    /// so they are only asked for while it is open.
    pub fn requests(&self, roster: &Roster, poke: bool, open: bool) -> Vec<ProcessKey> {
        if roster.games.is_empty() {
            return Vec::new();
        }
        let all = poke || self.previous.is_none() || self.roster != *roster || self.cycle == 4;
        let home = self.home(roster);
        let sides = self.sides(home, roster);
        let apps = Self::managed(roster, sides.filter(|_| home != Home::Both)).filter(|m| {
            if all {
                return open || sides.is_some();
            }
            let (Some(Sides { own, .. }), Some(target), Some(Ok(read))) =
                (sides, &m.target, self.latest.get(&m.process))
            else {
                return false;
            };
            // Only the time of one that can be held against it is needed.
            home != Home::Both && !own.touches(target) && own.touches(&read.cpu_sets)
        });
        roster
            .games
            .iter()
            .chain(apps)
            .map(|m| m.process)
            .filter(|key| !matches!(self.latest.get(key), Some(Err(ProcessError::Denied))))
            .collect()
    }

    /// Takes the next sample. The first one only establishes the baseline.
    pub fn tick(&mut self, tick: Tick<'_>) -> Option<Reading> {
        let games = tick
            .roster
            .games
            .iter()
            .map(|m| m.process)
            .collect::<BTreeSet<_>>();
        let mut current = Baseline {
            before: tick.before.to_vec(),
            after: tick.after.to_vec(),
            games,
            home: self.home(tick.roster),
            usage: None,
            times: tick
                .measured
                .iter()
                .filter_map(|(&k, r)| Some((k, r.as_ref().ok()?.cpu_time)))
                .collect(),
        };
        let changed = self.roster != *tick.roster;
        if changed {
            self.roster.clone_from(tick.roster);
            let keys = self
                .roster
                .games
                .iter()
                .chain(&self.roster.apps)
                .map(|m| m.process)
                .collect::<BTreeSet<_>>();
            self.latest
                .retain(|k, r| keys.contains(k) && matches!(r, Err(ProcessError::Denied)));
        }
        self.cycle = self.cycle.saturating_add(1) % 5;
        self.latest.retain(|key, value| {
            !current.games.contains(key) || matches!(value, Err(ProcessError::Denied))
        });
        self.latest.extend(tick.measured.clone());
        current.usage = self.usage(tick.roster);
        let previous = self.previous.replace(current)?;
        let current = self.previous.as_ref()?;
        let (upper, lower, split) = match &self.map {
            CoreMap::Two {
                upper,
                lower,
                split,
            } => (upper, Some(lower), Some(*split)),
            CoreMap::One(bank) => (bank, None, None),
        };
        let (top, a) = upper.read(&previous, &tick)?;
        let (bottom, b) = match lower {
            Some(bank) => bank.read(&previous, &tick)?,
            None => Default::default(),
        };
        let home = current.home;
        let (a, b) = match home {
            Home::Upper => (a, b),
            Home::Lower => (b, a),
            Home::Both => (a.and(b)?, Bounds::default()),
        };
        let game = self.playing((&previous, current), &tick, (a, b));
        Some(Reading {
            taken: Instant::now(),
            split,
            upper: top,
            lower: bottom,
            game,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meter::Core;

    fn bank(index: u8) -> Bank {
        Bank {
            cores: vec![Core {
                number: index / 2,
                processors: vec![index, index + 1],
                ids: vec![CpuSetId(u32::from(index)), CpuSetId(u32::from(index) + 1)],
            }],
        }
    }

    fn sampler() -> Sampler {
        Sampler::new(CoreMap::Two {
            split: Split::Cache,
            upper: bank(0),
            lower: bank(2),
        })
    }

    fn key(pid: u32) -> ProcessKey {
        ProcessKey {
            pid,
            created: u64::from(pid),
        }
    }

    fn member(pid: u32, game: bool) -> Member {
        let image = Image::Path(if game { "game.EXE" } else { "render.exe" }.into());
        Member {
            process: key(pid),
            root: game.then(|| image.clone()),
            image: Some(image),
            sequence: Some(u64::from(pid)),
            target: Some(CpuSetIds::new([if game { 0 } else { 2 }])),
        }
    }

    fn roster() -> Roster {
        Roster {
            games: vec![member(1, true)],
            apps: vec![member(2, false), member(3, false)],
        }
    }

    fn read(time: u64, ids: &[u32]) -> Measured {
        Measured {
            cpu_time: time,
            cpu_sets: CpuSetIds::new(ids.iter().copied()),
            affinity: Some(u64::MAX),
        }
    }

    fn tick(s: &mut Sampler, t: u64, r: &Roster, m: &Measurements) -> Option<Reading> {
        let times = |user| {
            [CpuTimes {
                user,
                ..CpuTimes::default()
            }; 4]
        };
        s.tick(Tick {
            before: &times(t),
            after: &times(t + 2),
            parked: &[CpuSetId(0), CpuSetId(2), CpuSetId(3)],
            roster: r,
            measured: m,
        })
    }

    #[test]
    fn bracketing_and_offenders_use_different_intervals() {
        let mut s = sampler();
        let r = roster();
        let measures = |t| {
            BTreeMap::from([
                (key(1), Ok(read(t, &[0, 2]))),
                (key(2), Ok(read(2 * t, &[1, 2]))),
                (key(3), Ok(read(3 * t, &[3]))),
            ])
        };
        assert!(tick(&mut s, 0, &r, &measures(0)).is_none());
        assert_eq!(s.requests(&r, false, true), [key(1), key(2)]);
        let reading = tick(&mut s, 10, &r, &measures(10)).unwrap();
        assert!(!reading.upper.first().unwrap().parked);
        assert!(reading.lower.first().unwrap().parked);
        assert_eq!(reading.upper.first().unwrap().load.busy, 20);
        let game = reading.game.unwrap();
        assert_eq!(game.g, Some(10));
        let usage = game.usage.unwrap();
        assert_eq!(usage.cpus.to_string(), "0,2");
        assert_eq!(
            usage.load,
            Some(Load {
                busy: 10,
                total: 20
            })
        );
        assert_eq!(game.x, Some(20));
        assert_eq!(game.a, Bounds { min: 16, max: 24 });
        assert_eq!(game.b, game.a);
        assert_eq!(game.app_sets.source().as_deref(), Some("render"));
        assert!(
            matches!(game.game_sets,Assignment::Known{assigned,extra,..} if assigned==[true] && extra==[true])
        );
        s.forget();
        assert!(tick(&mut s, 20, &r, &measures(20)).is_none());
    }

    #[test]
    fn idle_time_taken_back_inside_a_pass_keeps_the_reading() {
        let mut s = sampler();
        let mut look = |before: (u64, u64), after: (u64, u64)| {
            let times = |(idle, user)| {
                [CpuTimes {
                    idle,
                    kernel: idle,
                    user,
                }; 4]
            };
            s.tick(Tick {
                before: &times(before),
                after: &times(after),
                parked: &[],
                roster: &Roster::default(),
                measured: &BTreeMap::new(),
            })
        };
        assert!(look((100, 0), (80, 1)).is_none());
        // Taken back in the pass before, then in this one.
        for (before, after) in [((190, 10), (170, 11)), ((280, 20), (281, 20))] {
            let reading = look(before, after).unwrap();
            let load = Load {
                busy: 20,
                total: 200,
            };
            assert_eq!(reading.upper.first().unwrap().load, load);
            assert_eq!(reading.lower.first().unwrap().load, load);
        }
        // Busy time never goes back.
        assert!(look((380, 30), (380, 29)).is_none());
    }

    #[test]
    fn a_share_needs_an_interval_on_the_same_processors() {
        let mut s = sampler();
        let r = roster();
        let mut show = |t, affinity| {
            let read = Measured {
                affinity,
                ..read(t, &[])
            };
            let measured = BTreeMap::from([(key(1), Ok(read))]);
            let usage = tick(&mut s, t, &r, &measured)?.game?.usage?;
            Some((usage.cpus.to_string(), usage.load.map(|load| load.busy)))
        };
        let any = Some(u64::MAX);
        assert_eq!(show(0, any), None);
        assert_eq!(show(10, any), Some(("0-3".into(), Some(10))));
        assert_eq!(show(20, Some(1)), Some(("0".into(), None)));
        assert_eq!(show(30, Some(1)), Some(("0".into(), Some(10))));
        assert_eq!(show(35, None), None);
        // What a rule asks for is not what Windows says.
        let denied = BTreeMap::from([(key(1), Err(ProcessError::Denied))]);
        let reading = tick(&mut s, 40, &r, &denied).unwrap();
        assert_eq!(reading.game.unwrap().usage, None);
    }

    #[test]
    fn beside_a_program_on_both_banks_the_rest_has_what_it_leaves() {
        let core = |number: u8| {
            let first = 2 * number;
            Core {
                number,
                processors: vec![first, first + 1],
                ids: [first, first + 1].map(|id| CpuSetId(id.into())).into(),
            }
        };
        let bank = |numbers: [u8; 2]| Bank {
            cores: numbers.map(core).into(),
        };
        let two = CoreMap::Two {
            split: Split::Cache,
            upper: bank([0, 1]),
            lower: bank([2, 3]),
        };
        let mut one = bank([0, 1]);
        one.cores.extend(bank([2, 3]).cores);
        let on = |of: Member, ids: &[u32]| Member {
            target: Some(CpuSetIds::new(ids.iter().copied())),
            ..of
        };
        let r = Roster {
            games: vec![on(member(1, true), &[2, 3, 4, 5])],
            apps: vec![on(member(2, false), &[0, 1, 6, 7])],
        };
        let m = |t, apps: &[u32]| {
            BTreeMap::from([
                (key(1), Ok(read(t, &[2, 3, 4, 5]))),
                (key(2), Ok(read(t, apps))),
            ])
        };
        for map in [two, CoreMap::One(one)] {
            let mut s = Sampler::new(map);
            assert_eq!(s.requests(&r, false, true), [key(1), key(2)]);
            let closed = s.requests(&r, false, false);
            assert_eq!(
                closed.len(),
                if s.sides(Home::Both, &r).is_some() {
                    2
                } else {
                    1
                }
            );
            let mut look = |t: u64, m: &Measurements| {
                let times = |user| {
                    [CpuTimes {
                        user,
                        ..CpuTimes::default()
                    }; 8]
                };
                let reading = s.tick(Tick {
                    before: &times(t),
                    after: &times(t + 2),
                    parked: &[],
                    roster: &r,
                    measured: m,
                });
                reading.and_then(|reading| reading.game?.apart)
            };
            look(0, &m(0, &[]));
            let apart = look(10, &m(10, &[0, 1, 6, 7]));
            assert_eq!(apart, Some(Cores::of([0, 3])));
            // Not those that both have.
            let apart = look(20, &m(20, &[0, 1, 2, 3]));
            assert_eq!(apart, Some(Cores::of([0])));
            let mut denied = m(30, &[]);
            denied.insert(key(2), Err(ProcessError::Denied));
            assert_eq!(look(30, &denied), None);
        }
    }

    #[test]
    fn a_lapse_keeps_the_load_and_starts_the_times_anew() {
        let mut s = sampler();
        let r = roster();
        let m = |t| BTreeMap::from([(key(1), Ok(read(t, &[0]))), (key(2), Ok(read(t, &[2])))]);
        tick(&mut s, 0, &r, &m(0));
        tick(&mut s, 10, &r, &m(10));
        assert_eq!(s.requests(&r, false, true), [key(1)]);
        s.lapse();
        // The apps are asked again too.
        assert_eq!(s.requests(&r, false, true), [key(1), key(2), key(3)]);
        let reading = tick(&mut s, 20, &r, &m(20)).unwrap();
        assert_eq!(reading.upper.first().unwrap().load.busy, 20);
        let game = reading.game.unwrap();
        assert_eq!((game.g, game.usage.unwrap().load), (None, None));
        let game = tick(&mut s, 30, &r, &m(30)).unwrap().game.unwrap();
        assert_eq!(game.g, Some(10));
    }

    #[test]
    fn a_changed_or_unreadable_game_has_no_delta() {
        let mut s = sampler();
        let mut r = roster();
        let mut m = BTreeMap::from([(key(1), Ok(read(1, &[0])))]);
        tick(&mut s, 0, &r, &m);
        r.games.push(member(4, true));
        m.insert(key(4), Ok(read(3, &[1])));
        let mut next =
            |t, r: &Roster, m: &Measurements| tick(&mut s, t, r, m).unwrap().game.unwrap();
        assert_eq!(next(10, &r, &m).g, None);
        assert_eq!(next(20, &r, &m).g, Some(0));
        m.insert(key(4), Ok(read(100, &[1])));
        // More than the machine did, which is for the judge to see.
        let more = next(30, &r, &m);
        assert!(more.g.unwrap() > more.a.max + more.b.max);
        m.insert(key(4), Ok(read(1, &[1])));
        assert_eq!(next(40, &r, &m).g, None);
        m.insert(key(4), Err(ProcessError::Gone));
        assert_eq!(next(50, &r, &m).g, None);
        r.games.pop();
        assert_eq!(next(60, &r, &m).g, None);
    }

    #[test]
    fn defaults_are_compared_with_each_members_own_target() {
        let mut one = member(1, true);
        let class = |m: &Member, ids: &[u32], game| {
            assignment(
                std::iter::once(m),
                &bank(0),
                &bank(2),
                game,
                &BTreeMap::from([(key(1), Ok(read(0, ids)))]),
            )
        };
        assert_eq!(class(&one, &[], true), Assignment::Unrestricted);
        one.target = Some(CpuSetIds::new([0, 2]));
        assert!(matches!(class(&one,&[0,2],false),Assignment::Known{extra,..} if extra==[false]));
        // It may be on that bank, so being there proves nothing.
        let more = class(&one, &[0, 3], false);
        assert_eq!(more.offenders(), []);
        assert!(matches!(more, Assignment::Known { extra, .. } if extra == [false]));
        one.target = Some(CpuSetIds::new([0]));
        assert_eq!(class(&one, &[0, 3], false).offenders().len(), 1);
        let mut s = sampler();
        let mut r = Roster {
            games: vec![member(1, true)],
            apps: vec![Member {
                target: Some(CpuSetIds::new([0])),
                ..one
            }],
        };
        let m = BTreeMap::new();
        tick(&mut s, 0, &r, &m);
        let game = tick(&mut s, 10, &r, &m).unwrap().game.unwrap();
        assert_eq!(game.game_sets, Assignment::Unknown);
        assert_eq!(game.app_sets, Assignment::Absent);
        r.apps = vec![member(2, false)];
        assert_eq!(
            tick(&mut s, 20, &r, &m).unwrap().game.unwrap().app_sets,
            Assignment::Unknown
        );
    }

    #[test]
    fn home_is_where_every_rule_puts_the_games() {
        let mut s = sampler();
        let on = |ids: &[&[u32]]| Roster {
            games: (10..)
                .zip(ids)
                .map(|(pid, ids)| Member {
                    target: (!ids.is_empty()).then(|| CpuSetIds::new(ids.iter().copied())),
                    ..member(pid, true)
                })
                .collect(),
            apps: vec![
                Member {
                    target: Some(CpuSetIds::new([1])),
                    ..member(2, false)
                },
                member(3, false),
            ],
        };
        for (ids, home) in [
            (&[&[0][..], &[0, 1]][..], Home::Upper),
            (&[&[2], &[2, 3]], Home::Lower),
            (&[&[0, 2]], Home::Both),
            // One on each side, and one that is not restricted.
            (&[&[0], &[2]], Home::Both),
            (&[&[0], &[]], Home::Both),
        ] {
            assert_eq!(s.home(&on(ids)), home, "{ids:?}");
        }

        // On the lower bank everything is the other way round.
        let r = on(&[&[2]]);
        let measures = |t| {
            BTreeMap::from([
                (key(10), Ok(read(t, &[0, 2]))),
                (key(2), Ok(read(2 * t, &[1, 2]))),
            ])
        };
        assert!(tick(&mut s, 0, &r, &measures(0)).is_none());
        assert_eq!(s.requests(&r, false, true), [key(10), key(2)]);
        let game = tick(&mut s, 10, &r, &measures(10)).unwrap().game.unwrap();
        // One app may use this bank, by a rule of its own.
        assert_eq!((game.home, game.shared), (Home::Lower, true));
        assert_eq!(game.aside, Home::Upper);
        assert_eq!(game.x, Some(20));
        for sets in [&game.game_sets, &game.app_sets] {
            assert!(matches!(sets, Assignment::Known { assigned, extra, .. }
                if assigned == &[true] && extra == &[true]));
        }

        // On both the time of all cores counts, and the lower ones still
        // show what was moved there.
        let r = on(&[&[]]);
        let m = BTreeMap::from([(key(10), Ok(read(1, &[]))), (key(3), Ok(read(1, &[2])))]);
        tick(&mut s, 20, &r, &m);
        let game = tick(&mut s, 30, &r, &m).unwrap().game.unwrap();
        assert_eq!(game.a, Bounds { min: 32, max: 48 });
        assert_eq!(game.b, Bounds::default());
        assert_eq!(game.game_sets, Assignment::Absent);
        assert!(matches!(game.app_sets, Assignment::Known { assigned, .. } if assigned == [true]));
        assert_eq!(game.aside, Home::Lower);
        // Nothing hangs on the time of the apps, whatever they were given.
        let m = BTreeMap::from([(key(10), Ok(read(1, &[]))), (key(3), Ok(read(1, &[0, 2])))]);
        tick(&mut s, 40, &r, &m);
        s.cycle = 0;
        assert_eq!(s.requests(&r, false, true), [key(10)]);

        // Or the upper ones, if it was moved there.
        let mut r = r;
        r.apps.pop();
        let m = BTreeMap::from([(key(10), Ok(read(1, &[]))), (key(2), Ok(read(1, &[1])))]);
        tick(&mut s, 50, &r, &m);
        let game = tick(&mut s, 60, &r, &m).unwrap().game.unwrap();
        assert_eq!(game.aside, Home::Upper);
        assert!(matches!(game.app_sets, Assignment::Known { assigned, .. } if assigned == [true]));
    }

    #[test]
    fn time_from_before_a_move_to_the_other_bank_does_not_count() {
        let mut s = sampler();
        let mut r = roster();
        let m = |time, id| BTreeMap::from([(key(1), Ok(read(time, &[id])))]);
        tick(&mut s, 0, &r, &m(0, 0));
        assert_eq!(
            tick(&mut s, 10, &r, &m(5, 0)).unwrap().game.unwrap().g,
            Some(5)
        );
        r.games[0].target = Some(CpuSetIds::new([2]));
        let moved = tick(&mut s, 20, &r, &m(9, 2)).unwrap().game.unwrap();
        assert_eq!((moved.home, moved.g), (Home::Lower, None));
        assert_eq!(
            tick(&mut s, 30, &r, &m(12, 2)).unwrap().game.unwrap().g,
            Some(3)
        );
    }

    #[test]
    fn apps_may_share_cores_with_the_game() {
        let mut s = sampler();
        let mut r = roster();
        r.apps.pop();
        r.apps[0].target = Some(CpuSetIds::new([1, 2, 3]));
        let m = BTreeMap::from([
            (key(1), Ok(read(1, &[0]))),
            (key(2), Ok(read(1, &[1, 2, 3]))),
        ]);
        tick(&mut s, 0, &r, &m);
        let game = tick(&mut s, 10, &r, &m).unwrap().game.unwrap();
        assert!(game.shared);
        assert_eq!(game.app_sets.offenders(), []);
    }

    #[test]
    fn app_defaults_last_until_the_fifth_pass_and_denial_until_exit() {
        let mut s = sampler();
        let r = roster();
        let m = BTreeMap::from([
            (key(1), Ok(read(0, &[0]))),
            (key(2), Ok(read(1, &[2]))),
            (key(3), Err(ProcessError::Denied)),
        ]);
        assert_eq!(s.requests(&r, false, true), [key(1), key(2), key(3)]);
        tick(&mut s, 0, &r, &m);
        assert_eq!(s.requests(&r, true, true), [key(1), key(2)]);
        for t in [10, 20, 30] {
            assert_eq!(s.requests(&r, false, true), [key(1)]);
            let game = tick(&mut s, t, &r, &BTreeMap::new()).unwrap().game.unwrap();
            assert_eq!(game.app_sets, Assignment::Unknown);
        }
        assert_eq!(s.requests(&r, false, true), [key(1), key(2)]);
        tick(&mut s, 40, &Roster::default(), &BTreeMap::new());
        assert_eq!(s.requests(&r, false, true), [key(1), key(2), key(3)]);
        assert_eq!(s.requests(&Roster::default(), false, true), []);
    }

    #[test]
    fn names_count_distinct_roots_and_keep_bare_names() {
        let mut first = member(10, true);
        first.root = Some(Image::Path(r"Games\first.EXE".into()));
        let mut second = member(11, true);
        second.root = Some(Image::Name("helper.exe".into()));
        let (first_root, second_root) = (first.root.clone(), second.root.clone());
        assert_eq!(program_name(first_root.as_ref()), "first");
        assert_eq!(program_name(second_root.as_ref()), "helper.exe");
        assert_eq!(program_file(first_root.as_ref()), "first.EXE");
        assert_eq!(program_file(second_root.as_ref()), "helper.exe");
        let mut group = vec![second.clone(), first.clone(), first];
        assert_eq!(games(&group), Some((first_root.as_ref(), 1, 10)));
        second.sequence = Some(1);
        group.push(second);
        assert_eq!(games(&group), Some((second_root.as_ref(), 1, 11)));
        let long = program_name(Some(&Image::Path("é".repeat(41).into())));
        assert_eq!(long.chars().count(), 40);
        assert!(long.ends_with('…'));
        // The menu of the title has a file in full.
        let file = program_file(Some(&Image::Path("é".repeat(255).into())));
        assert_eq!(file, "é".repeat(255));
    }
}
