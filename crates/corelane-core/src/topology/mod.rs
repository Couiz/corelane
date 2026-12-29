//! Processor topology: which logical processors exist and how they relate.
//!
//! A [`Topology`] is a plain description of a processor. It can come from the
//! running system ([`detect`], Windows only) or from a text dump
//! ([`Topology::from_dump`]), which is how layouts of processors nobody on the
//! project owns get into the test suite.
//!
//! Core groups such as `cache` or `p-cores` are resolved against a topology
//! with [`Topology::resolve`]; that is what makes a configuration portable
//! between processors.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

mod dump;
mod group;
#[cfg(test)]
pub(crate) mod testing;
#[cfg(windows)]
mod windows;

pub use dump::{DumpError, DumpErrorKind};
pub(crate) use group::ranges;
pub use group::{Cpus, Group, GroupExpr, ParseGroupError, Selection, Taken, Unavailable};
#[cfg(windows)]
pub use windows::{DetectError, detect, parked};

/// Number of logical processors a Windows processor group can hold.
const GROUP_SIZE: u8 = 64;

/// Most logical processors a topology may have: 64 groups of 64, which is
/// what Windows supports. The bound keeps untrusted dumps small.
const MAX_PROCESSORS: usize = 4096;

/// Longest processor name that is kept, in characters. Brand strings are at
/// most 48.
const MAX_NAME_CHARS: usize = 128;

/// Identifier of a Windows CPU Set.
///
/// Every logical processor has one. These are the values that
/// `SetProcessDefaultCpuSets` takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CpuSetId(pub u32);

impl fmt::Display for CpuSetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The level 3 cache a logical processor uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct L3Cache {
    /// Which L3 domain this is.
    ///
    /// Processors with the same value share the cache. Inside a [`Topology`]
    /// domains are numbered from zero in processor order, so the value is the
    /// `N` of the `ccdN` group.
    pub domain: u16,
    /// Size of the cache in KiB.
    pub size_kib: u32,
}

/// One logical processor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogicalProcessor {
    /// CPU Set identifier of this processor.
    pub id: CpuSetId,
    /// Processor group the processor belongs to.
    pub group: u16,
    /// Index of the processor inside its group, below 64.
    pub index: u8,
    /// Physical core, as the group-relative index Windows reports. Logical
    /// processors of one core share the value.
    pub core: u8,
    /// Windows efficiency class. Higher means faster and less power efficient.
    pub efficiency_class: u8,
    /// The L3 cache this processor uses, if it has one.
    pub l3: Option<L3Cache>,
}

/// Why a set of logical processors does not form a valid [`Topology`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopologyError {
    /// There are no processors.
    Empty,
    /// There are more processors than Windows supports.
    TooManyProcessors(usize),
    /// A processor index is too large for a processor group.
    IndexOutOfRange {
        /// Processor group of the offending processor.
        group: u16,
        /// The index that is out of range.
        index: u8,
    },
    /// Two processors have the same position.
    DuplicateProcessor {
        /// Processor group of the duplicated position.
        group: u16,
        /// Index of the duplicated position.
        index: u8,
    },
    /// Two processors have the same CPU Set identifier.
    DuplicateId(CpuSetId),
    /// Logical processors of one core disagree about its properties.
    InconsistentCore {
        /// Processor group of the core.
        group: u16,
        /// Group-relative index of the core.
        core: u8,
    },
    /// One L3 domain is reported with more than one size.
    InconsistentL3 {
        /// The domain, as numbered in the input.
        domain: u16,
    },
}

impl fmt::Display for TopologyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("there are no logical processors"),
            Self::TooManyProcessors(count) => write!(
                f,
                "{count} logical processors is more than the supported {MAX_PROCESSORS}"
            ),
            Self::IndexOutOfRange { group, index } => write!(
                f,
                "processor index {index} in group {group} is not below {GROUP_SIZE}"
            ),
            Self::DuplicateProcessor { group, index } => {
                write!(f, "processor {index} in group {group} is listed twice")
            }
            Self::DuplicateId(id) => write!(f, "CPU Set identifier {id} is used twice"),
            Self::InconsistentCore { group, core } => write!(
                f,
                "logical processors of core {core} in group {group} disagree about \
                 its efficiency class or L3 cache"
            ),
            Self::InconsistentL3 { domain } => {
                write!(f, "L3 domain {domain} is listed with more than one size")
            }
        }
    }
}

impl std::error::Error for TopologyError {}

/// The logical processors of a machine and how they relate to each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topology {
    name: String,
    processors: Vec<LogicalProcessor>,
    l3_domain_count: u16,
}

impl Topology {
    /// Builds a topology from a processor name and its logical processors.
    ///
    /// The processors are sorted by group and index, and their L3 domains are
    /// renumbered from zero in that order.
    ///
    /// The name is tidied so that it is always a single line of text: control
    /// characters become spaces, runs of white space collapse to one space,
    /// and anything beyond 128 characters is dropped.
    ///
    /// # Errors
    ///
    /// Returns a [`TopologyError`] when the processors are not a consistent
    /// description of a machine.
    pub fn new(
        name: impl Into<String>,
        mut processors: Vec<LogicalProcessor>,
    ) -> Result<Self, TopologyError> {
        if processors.is_empty() {
            return Err(TopologyError::Empty);
        }
        if processors.len() > MAX_PROCESSORS {
            return Err(TopologyError::TooManyProcessors(processors.len()));
        }
        processors.sort_by_key(|p| (p.group, p.index));

        let mut ids = BTreeSet::new();
        let mut cores = BTreeMap::new();
        let mut previous = None;
        for p in &processors {
            if p.index >= GROUP_SIZE {
                return Err(TopologyError::IndexOutOfRange {
                    group: p.group,
                    index: p.index,
                });
            }
            if previous == Some((p.group, p.index)) {
                return Err(TopologyError::DuplicateProcessor {
                    group: p.group,
                    index: p.index,
                });
            }
            previous = Some((p.group, p.index));
            if !ids.insert(p.id) {
                return Err(TopologyError::DuplicateId(p.id));
            }
            let properties = (p.efficiency_class, p.l3.map(|l3| l3.domain));
            if *cores.entry((p.group, p.core)).or_insert(properties) != properties {
                return Err(TopologyError::InconsistentCore {
                    group: p.group,
                    core: p.core,
                });
            }
        }

        // Renumber L3 domains in order of first appearance, so that `ccdN`
        // does not depend on how the source happened to label them.
        let mut domains: BTreeMap<u16, L3Cache> = BTreeMap::new();
        for p in &mut processors {
            let Some(l3) = &mut p.l3 else { continue };
            let next = L3Cache {
                domain: u16::try_from(domains.len()).unwrap_or(u16::MAX),
                size_kib: l3.size_kib,
            };
            let canonical = *domains.entry(l3.domain).or_insert(next);
            if canonical.size_kib != l3.size_kib {
                return Err(TopologyError::InconsistentL3 { domain: l3.domain });
            }
            l3.domain = canonical.domain;
        }

        Ok(Self {
            name: tidy_name(&name.into()),
            processors,
            l3_domain_count: u16::try_from(domains.len()).unwrap_or(u16::MAX),
        })
    }

    /// Name of the processor, for example its brand string.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// All logical processors, ordered by group and index.
    #[must_use]
    pub fn processors(&self) -> &[LogicalProcessor] {
        &self.processors
    }

    /// Number of physical cores.
    #[must_use]
    pub fn core_count(&self) -> usize {
        self.processors
            .iter()
            .map(|p| (p.group, p.core))
            .collect::<BTreeSet<_>>()
            .len()
    }

    /// The number of every physical core, by its processor group and by what
    /// Windows calls it. They are counted from 0 over the whole machine, by
    /// their first logical processors, as the core map shows them. What
    /// Windows calls a core does not have to follow that, and leaves out
    /// every other number where a core has two.
    #[must_use]
    pub fn core_numbers(&self) -> BTreeMap<(u16, u8), usize> {
        let mut numbers = BTreeMap::new();
        for p in &self.processors {
            let next = numbers.len();
            numbers.entry((p.group, p.core)).or_insert(next);
        }
        numbers
    }

    /// Number of L3 domains, which is one more than the largest valid `N` in
    /// `ccdN`.
    #[must_use]
    pub fn l3_domain_count(&self) -> u16 {
        self.l3_domain_count
    }

    /// Whether the processors span more than one processor group.
    #[must_use]
    pub fn is_multi_group(&self) -> bool {
        let first = self.processors[0].group;
        self.processors.iter().any(|p| p.group != first)
    }
}

/// Makes a processor name a single line of bounded length, of characters
/// that are shown and do nothing else: see [`crate::text::plain`].
fn tidy_name(name: &str) -> String {
    let spaced: String = name
        .chars()
        .map(|c| if crate::text::acts(c) { ' ' } else { c })
        .collect();
    let single_spaced = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let kept: String = single_spaced.chars().take(MAX_NAME_CHARS).collect();
    // Cutting may have left a space at the end.
    kept.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::testing::{self, lp};
    use super::*;

    #[test]
    fn rejects_an_empty_processor_list() {
        assert_eq!(Topology::new("x", Vec::new()), Err(TopologyError::Empty));
    }

    #[test]
    fn rejects_more_processors_than_windows_supports() {
        let processors = (0..=u16::try_from(MAX_PROCESSORS).unwrap())
            .map(|n| {
                let index = u8::try_from(n % 64).unwrap();
                lp(u32::from(n), n / 64, index, index, 0, None)
            })
            .collect();
        assert_eq!(
            Topology::new("x", processors),
            Err(TopologyError::TooManyProcessors(MAX_PROCESSORS + 1))
        );
    }

    #[test]
    fn rejects_an_index_that_does_not_fit_a_group() {
        assert_eq!(
            Topology::new("x", vec![lp(1, 0, 64, 64, 0, None)]),
            Err(TopologyError::IndexOutOfRange {
                group: 0,
                index: 64
            })
        );
    }

    #[test]
    fn rejects_duplicate_positions_and_identifiers() {
        assert_eq!(
            Topology::new("x", vec![lp(1, 0, 0, 0, 0, None), lp(2, 0, 0, 0, 0, None)]),
            Err(TopologyError::DuplicateProcessor { group: 0, index: 0 })
        );
        assert_eq!(
            Topology::new("x", vec![lp(1, 0, 0, 0, 0, None), lp(1, 0, 1, 1, 0, None)]),
            Err(TopologyError::DuplicateId(CpuSetId(1)))
        );
    }

    #[test]
    fn rejects_a_core_whose_threads_disagree() {
        assert_eq!(
            Topology::new("x", vec![lp(1, 0, 0, 0, 0, None), lp(2, 0, 1, 0, 1, None)]),
            Err(TopologyError::InconsistentCore { group: 0, core: 0 })
        );
        assert_eq!(
            Topology::new(
                "x",
                vec![lp(1, 0, 0, 0, 0, Some((0, 8))), lp(2, 0, 1, 0, 0, None)]
            ),
            Err(TopologyError::InconsistentCore { group: 0, core: 0 })
        );
    }

    #[test]
    fn rejects_an_l3_domain_with_two_sizes() {
        assert_eq!(
            Topology::new(
                "x",
                vec![
                    lp(1, 0, 0, 0, 0, Some((7, 8))),
                    lp(2, 0, 1, 1, 0, Some((7, 16)))
                ]
            ),
            Err(TopologyError::InconsistentL3 { domain: 7 })
        );
    }

    #[test]
    fn sorts_processors_and_renumbers_l3_domains() {
        let topology = Topology::new(
            "  Example CPU  ",
            vec![
                lp(11, 0, 1, 1, 0, Some((40, 32))),
                lp(10, 0, 0, 0, 0, Some((90, 96))),
            ],
        )
        .unwrap();

        assert_eq!(topology.name(), "Example CPU");
        assert_eq!(topology.l3_domain_count(), 2);
        let seen: Vec<_> = topology
            .processors()
            .iter()
            .map(|p| (p.index, p.l3.map(|l3| l3.domain)))
            .collect();
        assert_eq!(seen, [(0, Some(0)), (1, Some(1))]);
    }

    #[test]
    fn tidies_the_name_into_one_bounded_line() {
        let name = |text: &str| {
            let topology = Topology::new(text, vec![lp(1, 0, 0, 0, 0, None)]).unwrap();
            topology.name().to_owned()
        };

        assert_eq!(name("  AMD   Ryzen\t9 \n"), "AMD Ryzen 9");
        assert_eq!(name("a\nb\r\nc\0d\u{1b}e"), "a b c d e");
        assert_eq!(name("a\u{a0}\u{2028}b"), "a b");
        // What turns the text around or hides in it is no part of a name.
        assert_eq!(name("a\u{202e}b\u{200b}c\u{feff}"), "a b c");
        assert_eq!(name(" \t "), "");

        let long = "x".repeat(MAX_NAME_CHARS - 1) + " yz";
        assert_eq!(name(&long), "x".repeat(MAX_NAME_CHARS - 1));
        assert_eq!(name(&"é".repeat(300)), "é".repeat(MAX_NAME_CHARS));
        // Tidying a tidy name changes nothing.
        assert_eq!(name(&name("  a   b  ")), "a b");
    }

    #[test]
    fn counts_cores_and_groups() {
        let x3d = testing::ryzen_9950x3d();
        assert_eq!(x3d.processors().len(), 32);
        assert_eq!(x3d.core_count(), 16);
        assert!(!x3d.is_multi_group());

        let big = testing::two_groups();
        assert_eq!(big.core_count(), 8);
        assert!(big.is_multi_group());
    }
}
