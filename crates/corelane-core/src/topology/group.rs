//! Symbolic core groups and how they resolve against a [`Topology`].
//!
//! A configuration names cores by role (`cache`, `p-cores`, ...) instead of
//! by number. The same configuration then picks the matching cores on any
//! processor, and reports that a group is unavailable on a processor that has
//! no such cores rather than guessing. Who wants exactly these processors
//! and no others can name them by their numbers as well.
//!
//! Groups are defined by how a processor is built (cache sizes, efficiency
//! classes, the order Windows lists processors in), not by how fast its
//! cores are. `freq` is the cores with less L3 cache: the second complex of
//! a 9950X3D, but the efficiency cores of a hybrid processor whose
//! efficiency cores have a smaller L3 or none.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use super::{CpuSetId, LogicalProcessor, Topology};

const NO_SMT: &str = "no-smt";
const NO_CORE0: &str = "no-core0";

/// A named set of cores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// `all`: every logical processor.
    All,
    /// `cache`: the processors with the largest L3 cache, on a processor
    /// whose cores do not all have the same amount of L3. On an AMD X3D
    /// processor with one stacked-cache complex these are the V-Cache cores.
    Cache,
    /// `freq`: every processor that is not in `cache`. Available exactly when
    /// `cache` is.
    Freq,
    /// `ccdN`: the processors that share L3 domain `N`, counted from zero in
    /// processor order. On AMD processors an L3 domain is a core complex.
    Ccd(u16),
    /// `p-cores`: the processors in the highest efficiency class, on a
    /// processor that has more than one class.
    PCores,
    /// `e-cores`: every processor that is not in `p-cores`. Available exactly
    /// when `p-cores` is.
    ECores,
    /// `2-15`, `0-7,16-23`: the logical processors with these numbers, which
    /// are the ones Task Manager shows. Available where the processor has
    /// all of them.
    Cpus(Cpus),
    /// `free`: the cores that no running main program has. What that comes
    /// to is a question of the moment, see [`Topology::resolve_beside`].
    Free,
}

/// Physical cores that are spoken for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taken(BTreeSet<(u16, u8)>);

impl Taken {
    /// The cores that processors belong to. One logical processor takes its
    /// whole core: what runs on the other one would slow it down.
    #[must_use]
    pub fn by(processors: &[&LogicalProcessor]) -> Self {
        Self(processors.iter().map(|p| (p.group, p.core)).collect())
    }

    /// Takes the cores of another as well.
    pub fn add(&mut self, other: &Self) {
        self.0.extend(&other.0);
    }
}

/// Numbers of logical processors, of which there is at least one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cpus(u64);

impl Cpus {
    /// Reads numbers and ranges of them, separated by commas. Spaces around
    /// them do not matter, nor does their order.
    fn parse(text: &str) -> Option<Self> {
        let number = |text: &str| {
            let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
            text.parse::<u32>()
                .ok()
                .filter(|n| digits && *n < u64::BITS)
        };
        let mut mask = 0_u64;
        for part in text.split(',') {
            let (first, last) = match part.split_once('-') {
                Some((first, last)) => (number(first.trim())?, number(last.trim())?),
                None => (number(part.trim())?, number(part.trim())?),
            };
            if first > last {
                return None;
            }
            mask |= (first..=last).fold(0, |mask, n| mask | 1_u64 << n);
        }
        Some(Self(mask))
    }

    /// These numbers, unless there are none or one is above 63.
    pub fn of(numbers: impl IntoIterator<Item = u8>) -> Option<Self> {
        let mut mask = 0_u64;
        for number in numbers {
            mask |= 1_u64.checked_shl(number.into())?;
        }
        Self::from_bits(mask)
    }

    /// The numbers of the bits that are set, unless there are none.
    pub(crate) fn from_bits(mask: u64) -> Option<Self> {
        (mask != 0).then_some(Self(mask))
    }

    /// How many there are.
    pub fn count(self) -> usize {
        self.numbers().count()
    }

    /// Each of them, in order.
    pub(crate) fn numbers(self) -> impl Iterator<Item = usize> {
        (0..64).filter(move |n| self.0 >> n & 1 == 1)
    }

    /// Whether this number is among them.
    pub(crate) fn has(self, index: u8) -> bool {
        self.0.checked_shr(index.into()).unwrap_or(0) & 1 == 1
    }
}

impl fmt::Display for Cpus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&ranges(self.numbers()))
    }
}

/// Writes ascending numbers compactly, for example `0-3,8,10`.
pub(crate) fn ranges(numbers: impl IntoIterator<Item = usize>) -> String {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for n in numbers {
        match runs.last_mut() {
            Some((_, last)) if *last + 1 == n => *last = n,
            _ => runs.push((n, n)),
        }
    }
    let run = |(first, last): (usize, usize)| {
        if first == last {
            first.to_string()
        } else {
            format!("{first}-{last}")
        }
    };
    runs.into_iter().map(run).collect::<Vec<_>>().join(",")
}

/// A core group with optional modifiers, as written in a configuration.
///
/// The text form is the group name followed by `:modifier` for each
/// modifier, in any order, for example `cache`, `cache:no-smt` or
/// `cache:no-smt:no-core0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupExpr {
    /// The group to select.
    pub group: Group,
    /// Keep one logical processor per physical core (`:no-smt`).
    pub no_smt: bool,
    /// Leave out the first physical core of the machine (`:no-core0`): the
    /// core that holds logical processor 0, whichever group it is in. Some
    /// people keep demanding programs off it because a lot of system work
    /// tends to land there.
    pub no_core0: bool,
}

impl From<Group> for GroupExpr {
    fn from(group: Group) -> Self {
        Self {
            group,
            no_smt: false,
            no_core0: false,
        }
    }
}

impl fmt::Display for GroupExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.group {
            Group::All => f.write_str("all")?,
            Group::Cache => f.write_str("cache")?,
            Group::Freq => f.write_str("freq")?,
            Group::Ccd(n) => write!(f, "ccd{n}")?,
            Group::PCores => f.write_str("p-cores")?,
            Group::ECores => f.write_str("e-cores")?,
            Group::Cpus(cpus) => write!(f, "{cpus}")?,
            Group::Free => f.write_str("free")?,
        }
        if self.no_smt {
            write!(f, ":{NO_SMT}")?;
        }
        if self.no_core0 {
            write!(f, ":{NO_CORE0}")?;
        }
        Ok(())
    }
}

/// Why a piece of text is not a core group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseGroupError {
    /// The group name is not one corelane knows.
    UnknownGroup(String),
    /// It begins like the numbers of processors, but is not.
    BadNumbers(String),
    /// The modifier after a `:` is not one corelane knows.
    UnknownModifier(String),
    /// The same modifier appears twice.
    DuplicateModifier(String),
}

impl fmt::Display for ParseGroupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownGroup(name) => write!(
                f,
                "unknown core group '{name}' (expected all, cache, freq, ccdN, \
                 p-cores, e-cores or CPU numbers such as 0-15)"
            ),
            Self::BadNumbers(text) => write!(
                f,
                "'{text}' are no CPU numbers (expected numbers from 0 to 63 and ranges, \
                 such as 2-15 or 0-7,16-23)"
            ),
            Self::UnknownModifier(name) => {
                write!(
                    f,
                    "unknown modifier '{name}' (expected {NO_SMT} or {NO_CORE0})"
                )
            }
            Self::DuplicateModifier(name) => write!(f, "modifier '{name}' is given twice"),
        }
    }
}

impl std::error::Error for ParseGroupError {}

impl FromStr for GroupExpr {
    type Err = ParseGroupError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.split(':');
        let name = parts.next().unwrap_or_default();
        let group = match name {
            "all" => Group::All,
            "cache" => Group::Cache,
            "freq" => Group::Freq,
            "p-cores" => Group::PCores,
            "e-cores" => Group::ECores,
            "free" => Group::Free,
            _ if name.trim_start().starts_with(|c: char| c.is_ascii_digit()) => Cpus::parse(name)
                .map(Group::Cpus)
                .ok_or_else(|| ParseGroupError::BadNumbers(name.to_owned()))?,
            _ => parse_ccd(name).ok_or_else(|| ParseGroupError::UnknownGroup(name.to_owned()))?,
        };

        let mut expr = Self::from(group);
        for modifier in parts {
            let flag = match modifier {
                NO_SMT => &mut expr.no_smt,
                NO_CORE0 => &mut expr.no_core0,
                _ => return Err(ParseGroupError::UnknownModifier(modifier.to_owned())),
            };
            if *flag {
                return Err(ParseGroupError::DuplicateModifier(modifier.to_owned()));
            }
            *flag = true;
        }
        Ok(expr)
    }
}

/// Parses `ccdN`, where `N` is a decimal number without sign or leading
/// zeros, so that every group has exactly one spelling.
fn parse_ccd(name: &str) -> Option<Group> {
    let digits = name.strip_prefix("ccd")?;
    let canonical = digits == "0" || !digits.starts_with('0');
    if digits.is_empty() || !canonical || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().map(Group::Ccd)
}

/// Why a core group does not exist on a particular processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// `cache` and `freq` need cores that differ in L3 size.
    UniformL3,
    /// `p-cores` and `e-cores` need more than one efficiency class.
    UniformEfficiency,
    /// `ccdN` names an L3 domain the processor does not have.
    NoSuchL3Domain {
        /// The `N` that was asked for.
        requested: u16,
        /// How many L3 domains the processor has.
        available: u16,
    },
    /// The processor does not have all of the CPUs that were named.
    NoSuchCpus(Cpus),
    /// CPUs were named by number on a machine with several processor
    /// groups, where each group counts its own from 0.
    SeveralGroups,
    /// The main programs have every core.
    NothingFree,
    /// `:no-core0` removed every processor the group had.
    OnlyFirstCore,
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UniformL3 => f.write_str("every core has the same amount of L3 cache"),
            Self::UniformEfficiency => f.write_str("every core has the same efficiency class"),
            Self::NoSuchL3Domain {
                requested,
                available,
            } => write!(
                f,
                "there is no L3 domain {requested}; this processor has {available}"
            ),
            Self::NoSuchCpus(missing) => write!(f, "this processor has no CPU {missing}"),
            Self::SeveralGroups => {
                f.write_str("CPU numbers have no single meaning with several processor groups")
            }
            Self::NothingFree => f.write_str("main programs have every core"),
            Self::OnlyFirstCore => f.write_str("the group holds nothing but the first core"),
        }
    }
}

impl std::error::Error for Unavailable {}

/// The logical processors a core group resolved to. Never empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection<'a> {
    processors: Vec<&'a LogicalProcessor>,
}

impl<'a> Selection<'a> {
    /// The selected processors, ordered by group and index.
    #[must_use]
    pub fn processors(&self) -> &[&'a LogicalProcessor] {
        &self.processors
    }

    /// CPU Set identifiers of the selected processors.
    #[must_use]
    pub fn ids(&self) -> Vec<CpuSetId> {
        self.processors.iter().map(|p| p.id).collect()
    }
}

impl Topology {
    /// Resolves a core group to the logical processors it names here.
    ///
    /// # Errors
    ///
    /// Returns [`Unavailable`] when this processor has no such group. The
    /// caller must then leave the affected rule inactive: falling back to
    /// some other set of cores would silently do something the configuration
    /// did not ask for.
    pub fn resolve(&self, expr: GroupExpr) -> Result<Selection<'_>, Unavailable> {
        self.resolve_beside(expr, &Taken::default())
    }

    /// Resolves a core group as [`Topology::resolve`] does, while main
    /// programs have some of the cores. That makes a difference to `free`
    /// and to no other group.
    ///
    /// # Errors
    ///
    /// As for [`Topology::resolve`].
    pub fn resolve_beside(
        &self,
        expr: GroupExpr,
        taken: &Taken,
    ) -> Result<Selection<'_>, Unavailable> {
        let all = self.processors();
        let l3_size = |p: &LogicalProcessor| p.l3.map_or(0, |l3| l3.size_kib);
        let largest_l3 = all.iter().map(l3_size).max().unwrap_or(0);
        let top_class = all.iter().map(|p| p.efficiency_class).max().unwrap_or(0);

        let mut processors: Vec<&LogicalProcessor> = match expr.group {
            Group::All => all.iter().collect(),
            Group::Cache | Group::Freq => {
                if all.iter().all(|p| l3_size(p) == largest_l3) {
                    return Err(Unavailable::UniformL3);
                }
                let want_largest = expr.group == Group::Cache;
                all.iter()
                    .filter(|p| (l3_size(p) == largest_l3) == want_largest)
                    .collect()
            }
            Group::Ccd(requested) => {
                let available = self.l3_domain_count();
                if requested >= available {
                    return Err(Unavailable::NoSuchL3Domain {
                        requested,
                        available,
                    });
                }
                all.iter()
                    .filter(|p| p.l3.is_some_and(|l3| l3.domain == requested))
                    .collect()
            }
            Group::PCores | Group::ECores => {
                if all.iter().all(|p| p.efficiency_class == top_class) {
                    return Err(Unavailable::UniformEfficiency);
                }
                let want_top = expr.group == Group::PCores;
                all.iter()
                    .filter(|p| (p.efficiency_class == top_class) == want_top)
                    .collect()
            }
            Group::Cpus(cpus) => {
                if self.is_multi_group() {
                    return Err(Unavailable::SeveralGroups);
                }
                let here = all.iter().filter(|p| p.index < 64);
                let here = here.fold(0, |mask, p| mask | 1_u64 << p.index);
                // Never a part of them: that is not what was asked for.
                if cpus.0 & !here != 0 {
                    return Err(Unavailable::NoSuchCpus(Cpus(cpus.0 & !here)));
                }
                all.iter().filter(|p| cpus.has(p.index)).collect()
            }
            Group::Free => {
                let free = |p: &&LogicalProcessor| !taken.0.contains(&(p.group, p.core));
                let free: Vec<_> = all.iter().filter(free).collect();
                if free.is_empty() {
                    return Err(Unavailable::NothingFree);
                }
                free
            }
        };

        if expr.no_core0 {
            // Processors are ordered by group and index, so the first one is
            // logical processor 0 and its core is the machine's first core.
            let first = all.first().map(|p| (p.group, p.core));
            processors.retain(|p| Some((p.group, p.core)) != first);
            if processors.is_empty() {
                return Err(Unavailable::OnlyFirstCore);
            }
        }
        if expr.no_smt {
            // Processors are ordered by group and index, so the first one
            // seen for a core is its lowest-numbered logical processor.
            let mut seen = BTreeSet::new();
            processors.retain(|p| seen.insert((p.group, p.core)));
        }
        Ok(Selection { processors })
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing;
    use super::*;

    fn parse(text: &str) -> Result<GroupExpr, ParseGroupError> {
        text.parse()
    }

    /// Group-relative indices a group resolves to.
    fn indices(topology: &Topology, text: &str) -> Result<Vec<u8>, Unavailable> {
        let selection = topology.resolve(parse(text).unwrap())?;
        Ok(selection.processors().iter().map(|p| p.index).collect())
    }

    fn range(r: std::ops::Range<u8>) -> Vec<u8> {
        r.collect()
    }

    fn evens(r: std::ops::Range<u8>) -> Vec<u8> {
        r.step_by(2).collect()
    }

    #[test]
    fn parses_every_group() {
        assert_eq!(parse("all"), Ok(Group::All.into()));
        assert_eq!(parse("cache"), Ok(Group::Cache.into()));
        assert_eq!(parse("freq"), Ok(Group::Freq.into()));
        assert_eq!(parse("p-cores"), Ok(Group::PCores.into()));
        assert_eq!(parse("e-cores"), Ok(Group::ECores.into()));
        assert_eq!(parse("ccd0"), Ok(Group::Ccd(0).into()));
        assert_eq!(parse("ccd12"), Ok(Group::Ccd(12).into()));
    }

    #[test]
    fn parses_cpu_numbers() {
        for (text, shown) in [
            ("0-15", "0-15"),
            ("2-15", "2-15"),
            ("4", "4"),
            ("63", "63"),
            ("0-63", "0-63"),
            ("0-7,16-23", "0-7,16-23"),
            ("16-23, 0-7", "0-7,16-23"),
            (" 0 - 3 ,4", "0-4"),
            ("3,1,3", "1,3"),
            ("0-15:no-smt", "0-15:no-smt"),
        ] {
            assert_eq!(parse(text).unwrap().to_string(), shown);
            assert_eq!(parse(shown), parse(text));
        }
        for text in [
            "64",
            "0-64",
            "15-2",
            "1-",
            "1,,2",
            "1,",
            "1--2",
            "1-2-3",
            "1.5",
            "2x",
            "0x10",
            "1 2",
            "1-cache",
            "99999999999",
        ] {
            let bad = ParseGroupError::BadNumbers(text.to_owned());
            assert_eq!(parse(text), Err(bad), "{text:?}");
        }
    }

    #[test]
    fn cpu_numbers_are_those_of_task_manager() {
        let topology = testing::ryzen_9950x3d();
        assert_eq!(indices(&topology, "2-15"), Ok(range(2..16)));
        assert_eq!(
            indices(&topology, "2-15"),
            indices(&topology, "cache:no-core0")
        );
        assert_eq!(indices(&topology, "0-15:no-smt"), Ok(evens(0..16)));
        assert_eq!(indices(&topology, "31,3"), Ok(vec![3, 31]));
        // All of them or none.
        let missing = |text: &str| {
            let Err(Unavailable::NoSuchCpus(cpus)) = indices(&topology, text) else {
                panic!("{text}");
            };
            cpus.to_string()
        };
        assert_eq!(missing("16-40"), "32-40");
        assert_eq!(missing("0,63"), "63");
        assert_eq!(
            indices(&testing::two_groups(), "0-3"),
            Err(Unavailable::SeveralGroups)
        );
    }

    #[test]
    fn free_is_what_nobody_has_down_to_the_whole_core() {
        let topology = testing::ryzen_9950x3d();
        let free = |has: &[&str], text: &str| {
            let mut taken = Taken::default();
            for group in has {
                let has = topology.resolve(parse(group).unwrap()).unwrap();
                taken.add(&Taken::by(has.processors()));
            }
            let found = topology.resolve_beside(parse(text).unwrap(), &taken)?;
            Ok(found
                .processors()
                .iter()
                .map(|p| p.index)
                .collect::<Vec<_>>())
        };
        assert_eq!(free(&[], "free"), Ok(range(0..32)));
        assert_eq!(free(&["cache"], "free"), Ok(range(16..32)));
        assert_eq!(free(&["freq"], "free"), Ok(range(0..16)));
        // The other half of a core is not free.
        assert_eq!(free(&["cache:no-smt"], "free"), Ok(range(16..32)));
        assert_eq!(free(&["2-15"], "free:no-core0"), Ok(range(16..32)));
        assert_eq!(
            free(&["2-15"], "free"),
            Ok([range(0..2), range(16..32)].concat())
        );
        assert_eq!(
            free(&["cache", "freq"], "free"),
            Err(Unavailable::NothingFree)
        );
        // Every other group stays what it is.
        assert_eq!(free(&["all"], "cache"), Ok(range(0..16)));
    }

    #[test]
    fn parses_the_no_smt_modifier() {
        assert_eq!(
            parse("cache:no-smt"),
            Ok(GroupExpr {
                no_smt: true,
                ..Group::Cache.into()
            })
        );
    }

    #[test]
    fn parses_the_no_core0_modifier_in_any_order() {
        let both = GroupExpr {
            no_smt: true,
            no_core0: true,
            ..Group::Cache.into()
        };
        assert_eq!(
            parse("cache:no-core0"),
            Ok(GroupExpr {
                no_core0: true,
                ..Group::Cache.into()
            })
        );
        assert_eq!(parse("cache:no-smt:no-core0"), Ok(both));
        assert_eq!(parse("cache:no-core0:no-smt"), Ok(both));
        assert_eq!(both.to_string(), "cache:no-smt:no-core0");
    }

    #[test]
    fn rejects_unknown_groups() {
        for text in [
            "", "Cache", "cache ", " cache", "cores", "ccd", "ccd-1", "ccd+1", "ccd01", "ccd1x",
            "ccd65536", "ccd١",
        ] {
            assert_eq!(
                parse(text),
                Err(ParseGroupError::UnknownGroup(text.to_owned())),
                "{text:?}"
            );
        }
    }

    #[test]
    fn rejects_bad_modifiers() {
        assert_eq!(
            parse("cache:smt"),
            Err(ParseGroupError::UnknownModifier("smt".to_owned()))
        );
        assert_eq!(
            parse("cache:"),
            Err(ParseGroupError::UnknownModifier(String::new()))
        );
        assert_eq!(
            parse("cache:no-smt:no-smt"),
            Err(ParseGroupError::DuplicateModifier("no-smt".to_owned()))
        );
        assert_eq!(
            parse("cache:no-core0:no-smt:no-core0"),
            Err(ParseGroupError::DuplicateModifier("no-core0".to_owned()))
        );
        assert_eq!(
            parse("cache:no-core1"),
            Err(ParseGroupError::UnknownModifier("no-core1".to_owned()))
        );
    }

    #[test]
    fn display_round_trips() {
        for text in [
            "all",
            "cache",
            "freq",
            "ccd0",
            "ccd3",
            "p-cores",
            "e-cores",
            "freq:no-smt",
            "cache:no-core0",
            "all:no-smt:no-core0",
        ] {
            assert_eq!(parse(text).unwrap().to_string(), text);
        }
    }

    #[test]
    fn x3d_with_one_cache_complex_splits_into_cache_and_freq() {
        for topology in [testing::ryzen_9950x3d(), testing::ryzen_7950x3d()] {
            assert_eq!(indices(&topology, "all"), Ok(range(0..32)));
            assert_eq!(indices(&topology, "cache"), Ok(range(0..16)));
            assert_eq!(indices(&topology, "freq"), Ok(range(16..32)));
            assert_eq!(indices(&topology, "ccd0"), Ok(range(0..16)));
            assert_eq!(indices(&topology, "ccd1"), Ok(range(16..32)));
            assert_eq!(indices(&topology, "cache:no-smt"), Ok(evens(0..16)));
            assert_eq!(indices(&topology, "freq:no-smt"), Ok(evens(16..32)));
            assert_eq!(
                indices(&topology, "ccd2"),
                Err(Unavailable::NoSuchL3Domain {
                    requested: 2,
                    available: 2
                })
            );
            assert_eq!(
                indices(&topology, "p-cores"),
                Err(Unavailable::UniformEfficiency)
            );
            assert_eq!(
                indices(&topology, "e-cores"),
                Err(Unavailable::UniformEfficiency)
            );
        }
    }

    #[test]
    fn six_core_complexes_split_at_the_complex_boundary() {
        let topology = testing::ryzen_9900x3d();
        assert_eq!(indices(&topology, "cache"), Ok(range(0..12)));
        assert_eq!(indices(&topology, "freq"), Ok(range(12..24)));
    }

    #[test]
    fn cache_and_freq_need_cores_that_differ_in_l3() {
        // One complex, or two complexes with equal caches: there is nothing
        // to tell apart, so neither group exists.
        for topology in [
            testing::ryzen_9800x3d(),
            testing::dual_ccd(98_304, 98_304),
            testing::dual_ccd(32_768, 32_768),
            testing::intel_8p_16e(),
        ] {
            assert_eq!(indices(&topology, "cache"), Err(Unavailable::UniformL3));
            assert_eq!(indices(&topology, "freq"), Err(Unavailable::UniformL3));
        }
    }

    #[test]
    fn equal_complexes_are_still_addressable_by_number() {
        let topology = testing::dual_ccd(98_304, 98_304);
        assert_eq!(indices(&topology, "ccd0"), Ok(range(0..16)));
        assert_eq!(indices(&topology, "ccd1"), Ok(range(16..32)));
    }

    #[test]
    fn hybrid_processor_splits_into_p_and_e_cores() {
        let topology = testing::intel_8p_16e();
        assert_eq!(indices(&topology, "p-cores"), Ok(range(0..16)));
        assert_eq!(indices(&topology, "e-cores"), Ok(range(16..32)));
        assert_eq!(indices(&topology, "p-cores:no-smt"), Ok(evens(0..16)));
        // Efficiency cores have one thread each, so nothing is dropped.
        assert_eq!(indices(&topology, "e-cores:no-smt"), Ok(range(16..32)));
        assert_eq!(indices(&topology, "ccd0"), Ok(range(0..32)));
    }

    #[test]
    fn cores_without_l3_count_as_having_the_least_cache() {
        let topology = testing::hybrid_ecores_without_l3();
        assert_eq!(indices(&topology, "cache"), Ok(range(0..4)));
        assert_eq!(indices(&topology, "freq"), Ok(range(4..8)));
        assert_eq!(indices(&topology, "ccd0"), Ok(range(0..4)));
        assert_eq!(
            indices(&topology, "ccd1"),
            Err(Unavailable::NoSuchL3Domain {
                requested: 1,
                available: 1
            })
        );
    }

    #[test]
    fn no_smt_keeps_one_processor_per_core_across_groups() {
        let topology = testing::two_groups();
        let selection = topology.resolve(parse("all:no-smt").unwrap()).unwrap();
        let positions: Vec<_> = selection
            .processors()
            .iter()
            .map(|p| (p.group, p.index))
            .collect();
        assert_eq!(
            positions,
            [
                (0, 0),
                (0, 2),
                (0, 4),
                (0, 6),
                (1, 0),
                (1, 2),
                (1, 4),
                (1, 6)
            ]
        );
    }

    #[test]
    fn no_core0_drops_the_first_core_of_the_machine() {
        let topology = testing::ryzen_9950x3d();
        assert_eq!(indices(&topology, "cache:no-core0"), Ok(range(2..16)));
        assert_eq!(indices(&topology, "all:no-core0"), Ok(range(2..32)));
        assert_eq!(
            indices(&topology, "cache:no-smt:no-core0"),
            Ok(evens(2..16))
        );
        // The first core is not in `freq`, so there is nothing to drop.
        assert_eq!(indices(&topology, "freq:no-core0"), Ok(range(16..32)));
    }

    #[test]
    fn no_core0_leaves_the_first_core_of_other_groups_alone() {
        let topology = testing::two_groups();
        let selection = topology.resolve(parse("all:no-core0").unwrap()).unwrap();
        let positions: Vec<_> = selection
            .processors()
            .iter()
            .map(|p| (p.group, p.index))
            .collect();
        let expected: Vec<_> = (2..8)
            .map(|index| (0, index))
            .chain((0..8).map(|index| (1, index)))
            .collect();
        assert_eq!(positions, expected);
    }

    #[test]
    fn a_group_that_is_only_the_first_core_is_unavailable_without_it() {
        let topology = Topology::new(
            "Model: one core per L3 domain",
            vec![
                testing::lp(256, 0, 0, 0, 0, Some((0, 1024))),
                testing::lp(257, 0, 1, 0, 0, Some((0, 1024))),
                testing::lp(258, 0, 2, 2, 0, Some((1, 1024))),
                testing::lp(259, 0, 3, 2, 0, Some((1, 1024))),
            ],
        )
        .unwrap();
        assert_eq!(
            indices(&topology, "ccd0:no-core0"),
            Err(Unavailable::OnlyFirstCore)
        );
        assert_eq!(indices(&topology, "ccd1:no-core0"), Ok(range(2..4)));
    }

    #[test]
    fn selection_reports_cpu_set_identifiers() {
        let topology = testing::ryzen_9950x3d();
        let selection = topology.resolve(parse("ccd1:no-smt").unwrap()).unwrap();
        let expected: Vec<_> = (272..288).step_by(2).map(CpuSetId).collect();
        assert_eq!(selection.ids(), expected);
    }

    #[test]
    fn every_resolved_selection_is_non_empty() {
        let groups = [
            "all", "cache", "freq", "ccd0", "ccd1", "ccd2", "p-cores", "e-cores", "0", "0-3",
        ];
        for topology in testing::all() {
            for group in groups {
                for suffix in ["", ":no-smt", ":no-core0", ":no-smt:no-core0"] {
                    let text = format!("{group}{suffix}");
                    if let Ok(found) = indices(&topology, &text) {
                        assert_ne!(found, [], "{text} on {}", topology.name());
                    }
                }
            }
        }
    }
}
