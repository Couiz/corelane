//! Which logical processors run a program, and how much of them it takes.

use super::{CoreMap, CpuTimes, Load};
use crate::process::{CpuSetIds, Image};
use crate::text;
use crate::topology::Cpus;

/// Physical cores by their numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cores(u64);

impl Cores {
    /// These numbers. One above 63 is left out.
    pub fn of(numbers: impl IntoIterator<Item = u8>) -> Self {
        let bits = numbers.into_iter().filter_map(bit);
        Self(bits.fold(0, |mask, bit| mask | bit))
    }

    /// Whether the core with this number is among them.
    pub fn has(self, number: u8) -> bool {
        bit(number).is_some_and(|bit| self.0 & bit != 0)
    }
}

fn bit(number: u8) -> Option<u64> {
    1_u64.checked_shl(number.into())
}

/// A program on the logical processors Windows runs it on by default.
///
/// Windows counts the time of a program and the time of a processor, but not
/// the time of a program on each processor. So this is what the program took
/// of all of them together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    /// The processors its CPU Sets and its hard affinity allow, or all if
    /// it has neither.
    pub cpus: Cpus,
    /// The cores those are on, if the program is held to a part of the
    /// processors.
    pub cores: Option<Cores>,
    /// Its time out of the time of those processors, if both are known.
    pub load: Option<Load>,
}

/// The program somebody is working with, while there is no main program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Front {
    /// Its name.
    pub name: String,
    /// Its file, without the folder.
    pub file: String,
    /// What it calls itself, if it does.
    pub about: Option<String>,
    /// When the process with the window was started, in the 100-nanosecond
    /// ticks since 1601 in which Windows counts.
    pub since: u64,
    /// What it uses, with every process of the same file, if Windows says.
    pub usage: Option<Usage>,
}

/// What a program is called: its file without the folder and `.exe`.
pub fn program_name(image: Option<&Image>) -> String {
    match image {
        Some(Image::Name(name)) => shown(name),
        Some(Image::Path(path)) => file_name(path.rsplit(['\\', '/']).next().unwrap_or_default()),
        None => shown("Unknown"),
    }
}

/// The file of a program without the folder, such as `game.exe`, or the name
/// of a process that has none.
pub fn program_file(image: Option<&Image>) -> String {
    match image {
        Some(Image::Path(path)) => shown(path.rsplit(['\\', '/']).next().unwrap_or_default()),
        image => program_name(image),
    }
}

/// What a program is called by the name of its file.
pub(super) fn file_name(file: &str) -> String {
    let base = file.rsplit_once('.');
    let base = base.filter(|(_, ext)| ext.eq_ignore_ascii_case("exe"));
    shown(base.map_or(file, |(base, _)| base))
}

/// A name without what cannot be shown, and not too long.
fn shown(name: &str) -> String {
    let plain = text::plain(name);
    if plain.chars().count() > 40 {
        plain.chars().take(39).chain(['…']).collect()
    } else {
        plain
    }
}

impl CoreMap {
    /// Where processes with these CPU Sets and hard affinities may run.
    /// Nothing if there are no processes, or if the affinity of one is not
    /// known: it may be held to less than it seems. How much they take is not
    /// known yet: see [`Usage::measured`].
    pub fn usage<'a>(
        &self,
        limits: impl IntoIterator<Item = (&'a CpuSetIds, Option<u64>)>,
    ) -> Option<Usage> {
        let cores = || self.banks().flat_map(|bank| &bank.cores);
        let mask = |sets: Option<&CpuSetIds>| {
            let processors = cores().flat_map(|core| core.processors.iter().zip(&core.ids));
            processors
                .filter(|(_, id)| sets.is_none_or(|sets| sets.ids().contains(&id.0)))
                .filter_map(|(index, _)| bit(*index))
                .fold(0, |mask, bit| mask | bit)
        };
        let all = mask(None);
        let mut allowed = 0;
        for (sets, affinity) in limits {
            let hard = all & affinity?;
            let soft = mask(Some(sets).filter(|sets| !sets.ids().is_empty()));
            // Windows does not mind CPU Sets that leave nothing of the
            // affinity.
            allowed |= if hard & soft == 0 { hard } else { hard & soft };
        }
        let cpus = Cpus::from_bits(allowed)?;
        let on = cores().filter(|core| core.processors.iter().any(|index| cpus.has(*index)));
        let on = (allowed != all).then(|| Cores::of(on.map(|core| core.number)));
        Some(Usage {
            cpus,
            cores: on,
            load: None,
        })
    }
}

impl Usage {
    /// The same with its load: what it took between two snapshots, if that
    /// is known and it could run on the same processors `then`, at the first.
    /// Time spent elsewhere says nothing about where it is now.
    #[must_use]
    pub fn measured(
        mut self,
        then: Option<Cpus>,
        time: Option<u64>,
        before: &[CpuTimes],
        after: &[CpuTimes],
    ) -> Self {
        let time = time.filter(|_| then == Some(self.cpus));
        self.load = time.and_then(|time| self.cpus.load(time, before, after));
        self
    }
}

impl Cpus {
    /// How much of these processors a program took that ran for this long
    /// between two snapshots.
    fn load(self, time: u64, before: &[CpuTimes], after: &[CpuTimes]) -> Option<Load> {
        // Windows now and then takes some time back from a counter. About
        // as much went by on that processor as on the others.
        let mut spans = self.numbers().filter_map(|at| {
            let span = after.get(at)?.since(*before.get(at)?)?.total;
            (span > 0).then_some(span)
        });
        let (known, sum) = spans.try_fold((0_u64, 0_u64), |(known, sum), span| {
            Some((known + 1, sum.checked_add(span)?))
        })?;
        let all = u128::from(sum) * u128::try_from(self.count()).ok()?;
        let total = u64::try_from(all.checked_div(u128::from(known))?).ok()?;
        (total > 0).then_some(Load {
            busy: time.min(total),
            total,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::testing::ryzen_9950x3d;

    #[test]
    fn a_program_takes_a_part_of_the_processors_it_may_use() {
        let map = CoreMap::of(&ryzen_9950x3d()).unwrap();
        let ids = |cpus: &str| {
            let topology = ryzen_9950x3d();
            let found = topology.resolve(cpus.parse().unwrap()).unwrap().ids();
            CpuSetIds::new(found.into_iter().map(|id| id.0))
        };
        let before = [CpuTimes::default(); 32];
        let after = [CpuTimes {
            idle: 60,
            kernel: 70,
            user: 30,
        }; 32];
        let of = |sets: &[CpuSetIds], time| {
            let usage = map.usage(sets.iter().map(|s| (s, Some(u64::MAX))))?;
            assert_eq!(usage.load, None);
            let load = usage.cpus.load(time, &before, &after);
            let load = load.map(|load| (load.busy, load.total));
            Some((usage.cpus.to_string(), load))
        };
        let shown = |cpus: &str, load| Some((cpus.to_owned(), load));
        assert_eq!(of(&[ids("2-15")], 700), shown("2-15", Some((700, 1400))));
        // Several processes, and one that may be anywhere.
        let two = [ids("0-1"), ids("16-23")];
        assert_eq!(of(&two, 1), shown("0-1,16-23", Some((1, 1000))));
        let free = [ids("0-1"), CpuSetIds::default()];
        assert_eq!(of(&free, 1), shown("0-31", Some((1, 3200))));
        // Never more than there is, and no guess about what is not known.
        assert_eq!(of(&[ids("4")], 900), shown("4", Some((100, 100))));
        assert_eq!(of(&[], 1), None);
        let four = map.usage([(&ids("4"), Some(u64::MAX))]).unwrap().cpus;
        assert_eq!(four.load(1, &after, &before), None);
        assert_eq!(four.load(1, &before, &before), None);
        assert_eq!(four.load(1, &[], &[]), None);
    }

    #[test]
    fn only_the_processors_of_the_program_say_how_much_time_went_by() {
        let took = |user| CpuTimes {
            user,
            ..CpuTimes::default()
        };
        let before = [took(50); 4];
        let after = [took(130), took(150), took(0), took(150)];
        let of = |cpus: &[u8], time| {
            let cpus = Cpus::of(cpus.iter().copied()).unwrap();
            let load = cpus.load(time, &before, &after)?;
            Some((load.busy, load.total))
        };
        assert_eq!(of(&[1], 90), Some((90, 100)));
        assert_eq!(of(&[0, 1], 90), Some((90, 180)));
        // One went back. The others stand for it.
        assert_eq!(of(&[1, 2, 3], 90), Some((90, 300)));
        assert_eq!(of(&[2], 90), None);
    }

    #[test]
    fn a_hard_affinity_counts_as_well() {
        let topology = ryzen_9950x3d();
        let map = CoreMap::of(&topology).unwrap();
        let ids = |cpus: &str| {
            let found = topology.resolve(cpus.parse().unwrap()).unwrap().ids();
            CpuSetIds::new(found.into_iter().map(|id| id.0))
        };
        let free = CpuSetIds::default();
        let of = |limits: &[(&CpuSetIds, Option<u64>)]| {
            let usage = map.usage(limits.iter().copied()).unwrap();
            let on = |cores: Cores| (0..16).filter(|n| cores.has(*n)).collect::<Vec<u8>>();
            (usage.cpus.to_string(), usage.cores.map(on))
        };
        let shown = |cpus: &str, cores: Option<Vec<u8>>| (cpus.to_owned(), cores);
        let half = Some(0xffff);
        let any = Some(u64::MAX);
        assert_eq!(of(&[(&free, any)]), shown("0-31", None));
        assert_eq!(of(&[(&free, half)]), shown("0-15", Some((0..8).collect())));
        // Both at once: what is in both, or else the affinity.
        let some = ids("2-19");
        assert_eq!(of(&[(&some, half)]), shown("2-15", Some((1..8).collect())));
        let other = ids("16-31");
        assert_eq!(of(&[(&other, half)]), shown("0-15", Some((0..8).collect())));
        // One of several processes may be anywhere.
        assert_eq!(of(&[(&free, half), (&free, any)]), shown("0-31", None));
        // A core with one of its two threads counts.
        let apart = ids("0-1,17");
        assert_eq!(of(&[(&apart, any)]), shown("0-1,17", Some(vec![0, 8])));
        // One of which it is not known makes it unknown for all.
        assert_eq!(map.usage([(&free, half), (&free, None)]), None);
        assert!(!Cores::of([1, 200]).has(200));
    }
}
