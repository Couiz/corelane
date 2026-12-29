//! What a configuration means on one particular processor.

use super::Config;
use crate::topology::{Group, GroupExpr, Selection, Taken, Topology, Unavailable};

/// Where a rule puts its programs on one particular processor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement<'a> {
    /// The first group of the rule's `cores` that exists here.
    Cores {
        /// The group that was chosen.
        group: GroupExpr,
        /// The logical processors it stands for.
        selection: Selection<'a>,
    },
    /// None of the groups exists here, so the rule does nothing. It never
    /// falls back to other cores: that would silently do something the
    /// configuration did not ask for.
    Inactive {
        /// Each group that was tried, with why it does not exist here.
        reasons: Vec<(GroupExpr, Unavailable)>,
    },
}

impl<'a> Placement<'a> {
    /// Picks the first of `cores` that exists on `topology`.
    #[must_use]
    pub fn of(cores: &[GroupExpr], topology: &'a Topology) -> Self {
        Self::beside(cores, topology, &Taken::default())
    }

    /// Picks the first of `cores` that exists on `topology` while main
    /// programs have the cores in `taken`.
    #[must_use]
    pub fn beside(cores: &[GroupExpr], topology: &'a Topology, taken: &Taken) -> Self {
        let mut reasons = Vec::new();
        for &group in cores {
            match topology.resolve_beside(group, taken) {
                Ok(selection) => return Self::Cores { group, selection },
                Err(reason) => reasons.push((group, reason)),
            }
        }
        Self::Inactive { reasons }
    }

    /// The cores a main program with this placement has. One that is not
    /// restricted can be anywhere, so it has all of them.
    #[must_use]
    pub fn takes(&self, topology: &Topology) -> Taken {
        match self {
            Self::Cores { selection, .. } => Taken::by(selection.processors()),
            Self::Inactive { .. } => Taken::by(&topology.processors().iter().collect::<Vec<_>>()),
        }
    }
}

/// A configuration resolved against a processor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan<'a> {
    /// One placement per rule, in the order of [`Config::rules`].
    pub rules: Vec<Placement<'a>>,
    /// The placement of `[background]` while no main program is running,
    /// when the configuration has one.
    pub background: Option<Placement<'a>>,
    /// The placement of `[background]` while one main program is running,
    /// for each rule for one, by its position. Empty if that makes no
    /// difference, which it does only to `free`.
    pub beside: Vec<(usize, Placement<'a>)>,
    /// The placement of `[background]` while main programs of all those
    /// rules are running, if that is another than beside any one of them.
    pub together: Option<Placement<'a>>,
}

impl Config {
    /// Works out which logical processors every rule stands for on
    /// `topology`.
    #[must_use]
    pub fn resolve<'a>(&self, topology: &'a Topology) -> Plan<'a> {
        let place = |cores: &[GroupExpr]| Placement::of(cores, topology);
        let rules: Vec<_> = self.rules().iter().map(|rule| place(&rule.cores)).collect();
        let background = self.background().map(|background| &background.cores);
        let depends = background.filter(|cores| cores.iter().any(|expr| expr.group == Group::Free));
        let mut beside = Vec::new();
        let mut together = None;
        if let Some(cores) = depends {
            let mut all = Taken::default();
            for (at, (rule, placement)) in self.rules().iter().zip(&rules).enumerate() {
                if rule.main {
                    let taken = placement.takes(topology);
                    all.add(&taken);
                    beside.push((at, Placement::beside(cores, topology, &taken)));
                }
            }
            together = Some(Placement::beside(cores, topology, &all))
                .filter(|all| !beside.is_empty() && beside.iter().all(|(_, one)| one != all));
        }
        Plan {
            rules,
            background: background.map(|cores| place(cores)),
            beside,
            together,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::testing;

    const CONFIG: &str = r#"
[[rule]]
name = "game.exe"
cores = ["cache:no-core0", "p-cores"]
game = true

[[rule]]
name = "encoder.exe"
cores = "ccd1"

[background]
cores = ["freq", "e-cores"]
"#;

    /// The chosen group with its first and last processor, or the groups
    /// that were tried in vain.
    fn summary(placement: &Placement<'_>) -> String {
        match placement {
            Placement::Cores { group, selection } => {
                let processors = selection.processors();
                let first = processors.first().map_or(0, |p| p.index);
                let last = processors.last().map_or(0, |p| p.index);
                assert_eq!(processors.len(), usize::from(last - first) + 1);
                format!("{group} {first}-{last}")
            }
            Placement::Inactive { reasons } => {
                let groups: Vec<String> =
                    reasons.iter().map(|(group, _)| group.to_string()).collect();
                format!("inactive {}", groups.join(","))
            }
        }
    }

    fn plan(topology: &Topology) -> Vec<String> {
        let config = Config::parse(CONFIG).unwrap();
        let plan = config.resolve(topology);
        assert_eq!(plan.rules.len(), config.rules().len());
        plan.rules
            .iter()
            .chain(&plan.background)
            .map(summary)
            .collect()
    }

    #[test]
    fn a_dual_complex_x3d_uses_the_first_choice_of_every_rule() {
        assert_eq!(
            plan(&testing::ryzen_9950x3d()),
            ["cache:no-core0 2-15", "ccd1 16-31", "freq 16-31"]
        );
    }

    #[test]
    fn a_hybrid_processor_falls_through_to_the_groups_it_has() {
        assert_eq!(
            plan(&testing::intel_8p_16e()),
            ["p-cores 0-15", "inactive ccd1", "e-cores 16-31"]
        );
    }

    #[test]
    fn a_uniform_processor_leaves_every_rule_inactive() {
        assert_eq!(
            plan(&testing::ryzen_9800x3d()),
            [
                "inactive cache:no-core0,p-cores",
                "inactive ccd1",
                "inactive freq,e-cores",
            ]
        );
    }

    #[test]
    fn an_inactive_rule_says_why_each_group_is_missing() {
        let topology = testing::ryzen_9800x3d();
        let config = Config::parse(CONFIG).unwrap();
        let plan = config.resolve(&topology);
        assert_eq!(
            plan.rules[0],
            Placement::Inactive {
                reasons: vec![
                    ("cache:no-core0".parse().unwrap(), Unavailable::UniformL3),
                    ("p-cores".parse().unwrap(), Unavailable::UniformEfficiency),
                ]
            }
        );
    }

    #[test]
    fn a_configuration_without_background_has_no_background_placement() {
        let config = Config::parse("[[rule]]\nname = 'a.exe'\ncores = 'all'\n").unwrap();
        let topology = testing::ryzen_9800x3d();
        let plan = config.resolve(&topology);
        assert_eq!(plan.background, None);
        assert_eq!(summary(&plan.rules[0]), "all 0-15");
    }
}
