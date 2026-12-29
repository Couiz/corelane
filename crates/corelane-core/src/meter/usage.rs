//! Which logical processors run a program, and how much of them it takes.

use super::{CoreMap, CpuTimes, Load};
use crate::process::{CpuSetIds, Image};
use crate::topology::Cpus;

/// A program on the logical processors Windows runs it on by default.
///
/// Windows counts the time of a program and the time of a processor, but not
/// the time of a program on each processor. So this is what the program took
/// of all of them together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    /// The processors its CPU Sets allow, or all if it has none.
    pub cpus: Cpus,
    /// Its time out of the time of those processors, if both are known.
    pub load: Option<Load>,
}

/// The program somebody is working with, while there is no main program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Front {
    /// Its name.
    pub name: String,
    /// When the process with the window was started, in the 100-nanosecond
    /// ticks since 1601 in which Windows counts.
    pub since: u64,
    /// What it uses, with every process of the same file, if Windows says.
    pub usage: Option<Usage>,
}

/// What a program is called: its file without the folder and `.exe`.
pub fn program_name(image: Option<&Image>) -> String {
    super::sample::name(image)
}

impl CoreMap {
    /// What processes with these CPU Sets use, which took this much time
    /// between two snapshots. Nothing if there are no processes.
    pub fn usage<'a>(
        &self,
        sets: impl IntoIterator<Item = &'a CpuSetIds>,
        time: Option<u64>,
        before: &[CpuTimes],
        after: &[CpuTimes],
    ) -> Option<Usage> {
        let mut free = false;
        let mut ids = Vec::new();
        let mut any = false;
        for sets in sets {
            any = true;
            free |= sets.ids().is_empty();
            ids.extend_from_slice(sets.ids());
        }
        if !any {
            return None;
        }
        let cores = self.banks().flat_map(|bank| &bank.cores);
        let processors = cores.flat_map(|core| core.processors.iter().zip(&core.ids));
        let allowed = processors.filter(|(_, id)| free || ids.contains(&id.0));
        let cpus = Cpus::of(allowed.map(|(index, _)| *index))?;
        // The same time went by on each of them. A counter that went back
        // does not say how much.
        let mut spans = before.iter().zip(after);
        let span = spans.find_map(|(before, after)| Some(after.since(*before)?.total));
        let load = time.zip(span).and_then(|(time, span)| {
            let total = span.checked_mul(u64::try_from(cpus.count()).ok()?)?;
            (total > 0).then_some(Load {
                busy: time.min(total),
                total,
            })
        });
        Some(Usage { cpus, load })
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
            let usage = map.usage(sets, time, &before, &after)?;
            let load = usage.load.map(|load| (load.busy, load.total));
            Some((usage.cpus.to_string(), load))
        };
        let shown = |cpus: &str, load| Some((cpus.to_owned(), load));
        assert_eq!(
            of(&[ids("2-15")], Some(700)),
            shown("2-15", Some((700, 1400)))
        );
        // Several processes, and one that may be anywhere.
        let two = [ids("0-1"), ids("16-23")];
        assert_eq!(of(&two, Some(1)), shown("0-1,16-23", Some((1, 1000))));
        let free = [ids("0-1"), CpuSetIds::default()];
        assert_eq!(of(&free, Some(1)), shown("0-31", Some((1, 3200))));
        // Never more than there is, and no guess about what is not known.
        assert_eq!(of(&[ids("4")], Some(900)), shown("4", Some((100, 100))));
        assert_eq!(of(&[ids("4")], None), shown("4", None));
        assert_eq!(of(&[], Some(1)), None);
        let usage = map.usage([&ids("4")], Some(1), &after, &before);
        assert_eq!(usage.unwrap().load, None);
    }
}
