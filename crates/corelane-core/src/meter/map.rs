use std::collections::BTreeMap;

use super::{CpuTimes, Load};
use crate::topology::{CpuSetId, Group, Topology};

/// One physical core.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Core {
    /// Counted from 0 over all physical cores of the processor.
    pub number: u8,
    /// Indices into Windows' processor counters.
    pub processors: Vec<u8>,
    /// CPU Sets of the same siblings.
    pub ids: Vec<CpuSetId>,
}

/// Cores shown together, in physical order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bank {
    /// One entry per physical core.
    pub cores: Vec<Core>,
}

impl Bank {
    fn of(topology: &Topology, group: Group) -> Option<Self> {
        let selection = topology.resolve(group.into()).ok()?;
        let numbers = topology.core_numbers();
        let mut cores = BTreeMap::new();
        for p in selection.processors() {
            let number = u8::try_from(*numbers.get(&(p.group, p.core))?).ok()?;
            let core = cores.entry(number).or_insert_with(Core::default);
            core.number = number;
            core.processors.push(p.index);
            core.ids.push(p.id);
        }
        Some(Self {
            cores: cores.into_values().collect(),
        })
    }
}

/// What tells the two banks apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    /// The upper bank has more L3 cache.
    Cache,
    /// P cores above E cores.
    Hybrid,
}

/// Where the games running at the moment belong, going by their rules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Home {
    /// On the upper bank, all of them.
    #[default]
    Upper,
    /// On the lower bank, all of them.
    Lower,
    /// On no bank in particular, or there is only one. Then there is
    /// nothing to compare.
    Both,
}

impl Home {
    /// Upper bank zero, lower bank one, if it is one of them.
    pub fn bank(self) -> Option<usize> {
        match self {
            Self::Upper => Some(0),
            Self::Lower => Some(1),
            Self::Both => None,
        }
    }
}

/// The banks the processor has, independent of the configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreMap {
    /// Two groups whose busy time can be compared.
    Two {
        /// How the groups were picked.
        split: Split,
        /// The cores with more cache, or the P cores.
        upper: Bank,
        /// The other cores.
        lower: Bank,
    },
    /// All cores, without a comparison.
    One(Bank),
}

impl CoreMap {
    /// No map when the counters do not cover the whole machine.
    pub fn of(topology: &Topology) -> Option<Self> {
        if topology.is_multi_group() {
            return None;
        }
        for (split, first, second) in [
            (Split::Hybrid, Group::PCores, Group::ECores),
            (Split::Cache, Group::Cache, Group::Freq),
        ] {
            if let Some(upper) = Bank::of(topology, first) {
                return Some(Self::Two {
                    split,
                    upper,
                    lower: Bank::of(topology, second)?,
                });
            }
        }
        Bank::of(topology, Group::All).map(Self::One)
    }

    /// The upper (or only) bank, then the lower bank if present.
    pub fn banks(&self) -> impl Iterator<Item = &Bank> {
        let (first, second) = match self {
            Self::Two { upper, lower, .. } => (upper, Some(lower)),
            Self::One(all) => (all, None),
        };
        std::iter::once(first).chain(second)
    }

    /// Load of every core between two snapshots, bank by bank, or nothing
    /// if the counters disagree.
    pub fn loads(&self, before: &[CpuTimes], after: &[CpuTimes]) -> Option<Vec<Vec<Load>>> {
        self.banks()
            .map(|bank| bank.cores.iter().map(|c| c.load(before, after)).collect())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::testing as cpu;

    fn check(topology: &Topology, kind: Option<Split>, expected: &[(usize, usize)]) {
        let map = CoreMap::of(topology).unwrap();
        assert_eq!(
            match &map {
                CoreMap::Two { split, .. } => Some(*split),
                CoreMap::One(_) => None,
            },
            kind
        );
        assert_eq!(map.banks().count(), expected.len());
        for (bank, &(count, siblings)) in map.banks().zip(expected) {
            assert_eq!(bank.cores.len(), count);
            assert!(bank.cores.iter().all(|c| c.processors.len() == siblings));
        }
    }

    #[test]
    fn splits_follow_the_processor() {
        check(&cpu::ryzen_9950x3d(), Some(Split::Cache), &[(8, 2); 2]);
        check(&cpu::ryzen_9900x3d(), Some(Split::Cache), &[(6, 2); 2]);
        check(
            &cpu::intel_8p_16e(),
            Some(Split::Hybrid),
            &[(8, 2), (16, 1)],
        );
        assert!(matches!(
            CoreMap::of(&cpu::hybrid_ecores_without_l3()),
            Some(CoreMap::Two {
                split: Split::Hybrid,
                ..
            })
        ));
        check(&cpu::ryzen_9800x3d(), None, &[(8, 2)]);
        for size in [32768, 98304] {
            check(&cpu::dual_ccd(size, size), None, &[(16, 2)]);
        }
        assert_eq!(CoreMap::of(&cpu::two_groups()), None);
    }

    #[test]
    fn every_processor_occurs_once_in_core_order() {
        for topology in cpu::all().into_iter().filter(|t| !t.is_multi_group()) {
            let map = CoreMap::of(&topology).unwrap();
            let mut found = Vec::new();
            for bank in map.banks() {
                let mut last = None;
                for core in &bank.cores {
                    let mut number = None;
                    for (&index, &id) in core.processors.iter().zip(&core.ids) {
                        let p = topology
                            .processors()
                            .iter()
                            .find(|p| p.index == index)
                            .unwrap();
                        assert_eq!(p.id, id);
                        assert_eq!(*number.get_or_insert(p.core), p.core);
                        found.push(id);
                    }
                    assert!(last < number);
                    last = number;
                }
            }
            let mut wanted: Vec<_> = topology.processors().iter().map(|p| p.id).collect();
            found.sort_unstable();
            wanted.sort_unstable();
            assert_eq!(found, wanted);
        }
    }

    #[test]
    fn cores_are_counted_over_the_whole_processor() {
        let numbers = |topology: &Topology| -> Vec<Vec<u8>> {
            let map = CoreMap::of(topology).unwrap();
            let of = |bank: &Bank| bank.cores.iter().map(|c| c.number).collect();
            map.banks().map(of).collect()
        };
        let counted = |banks: [std::ops::Range<u8>; 2]| banks.map(Vec::from_iter).to_vec();
        assert_eq!(numbers(&cpu::ryzen_9950x3d()), counted([0..8, 8..16]));
        // The larger cache may be on the cores that come later.
        let later = cpu::dual_ccd(32768, 98304);
        assert_eq!(numbers(&later), counted([8..16, 0..8]));
        // One logical processor in each E core, two in each P core.
        assert_eq!(numbers(&cpu::intel_8p_16e()), counted([0..8, 8..24]));
        // Whatever Windows calls them.
        let mut odd = later.processors().to_vec();
        for p in &mut odd {
            p.core = 100 - p.core;
        }
        let odd = Topology::new("odd", odd).unwrap();
        assert_eq!(numbers(&odd), counted([8..16, 0..8]));
        for topology in cpu::all().into_iter().filter(|t| !t.is_multi_group()) {
            let map = CoreMap::of(&topology).unwrap();
            let cores = map.banks().flat_map(|b| &b.cores);
            let first: BTreeMap<_, _> = cores.map(|c| (c.processors[0], c.number)).collect();
            let count = first.len();
            assert!(first.into_values().eq((0..).take(count)));
        }
    }

    #[test]
    fn loads_follow_the_banks_and_need_every_counter() {
        let core = |a, b| Core {
            processors: vec![a, b],
            ..Core::default()
        };
        let map = CoreMap::Two {
            split: Split::Cache,
            upper: Bank {
                cores: vec![core(2, 3)],
            },
            lower: Bank {
                cores: vec![core(0, 1)],
            },
        };
        let before = [CpuTimes::default(); 4];
        let mut after = before;
        for (user, times) in (1..).zip(&mut after) {
            times.user = user;
        }
        let load = |busy| Load { busy, total: busy };
        assert_eq!(
            map.loads(&before, &after),
            Some(vec![vec![load(7)], vec![load(3)]])
        );
        assert_eq!(map.loads(&after, &before), None);
        assert_eq!(map.loads(&before[..3], &after), None);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires a Ryzen 9 9950X3D with every core and SMT enabled"]
    fn hardware_ryzen_9950x3d_the_core_map_is_eight_over_eight() {
        check(
            &crate::topology::detect().unwrap(),
            Some(Split::Cache),
            &[(8, 2); 2],
        );
    }
}
