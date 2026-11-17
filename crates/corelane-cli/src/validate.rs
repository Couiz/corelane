//! The `corelane validate` command.

use std::fmt::Write as _;
use std::path::Path;

use corelane_core::config::{
    Config, ConfigError, ConfigErrorKind, Mode, Placement, Priority, ReadError, When,
};
use corelane_core::text::cpu_list;
use corelane_core::topology::Topology;

use crate::topology::table;

/// Says why a configuration file could not be read.
pub(crate) fn unreadable(path: &Path, error: &ReadError) -> String {
    let name = path.display();
    match error {
        ReadError::NotFound | ReadError::Io(_) => format!("cannot read {name}: {error}"),
        // These begin with "it is".
        ReadError::NotAFile | ReadError::Protected | ReadError::TooLarge | ReadError::NotText => {
            let what = error.to_string();
            format!("{name} {}", what.strip_prefix("it ").unwrap_or(&what))
        }
    }
}

/// Reads a configuration file, giving up once it is larger than any
/// configuration may be.
#[cfg(test)]
fn read(path: &Path) -> Result<String, String> {
    corelane_core::config::read(path).map_err(|error| unreadable(path, &error))
}

/// Lists the problems of a file that is not a valid configuration.
pub(crate) fn problems(name: &str, errors: &[ConfigError]) -> String {
    let mut out = String::new();
    for error in errors {
        let _ = writeln!(out, "{name}: {error}");
    }
    let _ = writeln!(
        out,
        "{} found; nothing in this file would be applied",
        match total(errors) {
            1 => "1 problem".to_owned(),
            count => format!("{count} problems"),
        }
    );
    out
}

/// How many problems a file has, counting the ones that were left out of the
/// list because there were too many.
fn total(errors: &[ConfigError]) -> usize {
    errors
        .iter()
        .map(|error| match error.kind {
            ConfigErrorKind::More(left_out) => left_out,
            _ => 1,
        })
        .sum()
}

/// Describes a valid configuration and what it does on a processor, or why
/// the processor could not be read.
pub(crate) fn report(name: &str, config: &Config, topology: Result<&Topology, &str>) -> String {
    let rules = config.rules().len();
    let mut out = match (rules, config.background().is_some()) {
        (0, false) => format!("{name} is valid, but it has no rules, so it does nothing.\n"),
        (0, true) => format!("{name} is valid: a background rule.\n"),
        (1, false) => format!("{name} is valid: 1 rule.\n"),
        (1, true) => format!("{name} is valid: 1 rule and a background rule.\n"),
        (_, false) => format!("{name} is valid: {rules} rules.\n"),
        (_, true) => format!("{name} is valid: {rules} rules and a background rule.\n"),
    };
    if rules == 0 && config.background().is_none() {
        return out;
    }
    let topology = match topology {
        Ok(topology) => topology,
        Err(reason) => {
            let _ = write!(
                out,
                "\nThe rules were not checked against this processor: {reason}\n"
            );
            return out;
        }
    };

    let processor = match topology.name() {
        "" => "this processor",
        name => name,
    };
    let _ = write!(out, "\nOn {processor}:\n\n");
    let plan = config.resolve(topology);
    let multi_group = topology.is_multi_group();
    let mut rows = vec![["line", "program", "cores", "runs on", "notes"].map(str::to_owned)];
    for (rule, placement) in config.rules().iter().zip(&plan.rules) {
        let mut notes = Vec::new();
        if rule.game {
            notes.push("game".to_owned());
        }
        if rule.mode == Mode::Affinity {
            notes.push("hard affinity".to_owned());
        }
        if let Some(priority) = rule.priority {
            notes.push(format!("priority {}", Priority::as_str(priority)));
        }
        rows.push(row(
            rule.line,
            rule.matcher.as_str(),
            placement,
            notes,
            multi_group,
        ));
    }
    if let (Some(background), Some(placement)) = (config.background(), &plan.background) {
        let when = match background.when {
            When::GameRunning => "while a game is running",
            When::Always => "always",
        };
        rows.push(row(
            background.line,
            "everything else",
            placement,
            vec![when.to_owned()],
            multi_group,
        ));
    }
    table(&mut out, &rows);
    out
}

/// One line of the report: where a rule's programs run, or why nowhere.
fn row(
    line: usize,
    program: &str,
    placement: &Placement<'_>,
    mut notes: Vec<String>,
    multi_group: bool,
) -> [String; 5] {
    let (cores, runs_on) = match placement {
        Placement::Cores { group, selection } => (
            group.to_string(),
            format!("CPUs {}", cpu_list(selection.processors(), multi_group)),
        ),
        Placement::Inactive { reasons } => {
            let mut groups = Vec::new();
            for (group, reason) in reasons {
                groups.push(group.to_string());
                notes.push(format!("{group}: {reason}"));
            }
            (groups.join(", "), "nowhere".to_owned())
        }
    };
    [
        line.to_string(),
        program.to_owned(),
        cores,
        runs_on,
        notes.join("; "),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const RYZEN_9950X3D: &str =
        include_str!("../../corelane-core/fixtures/topology/amd-ryzen-9-9950x3d.txt");

    /// Eight identical cores: no group but `all` and `ccd0` exists.
    const UNIFORM: &str = "\
corelane-topology 1
name Model: four identical cores
cpu 256 0 0 0 0 0 32768
cpu 257 0 1 0 0 0 32768
cpu 258 0 2 2 0 0 32768
cpu 259 0 3 2 0 0 32768
";

    const CONFIG: &str = r#"
[[rule]]
name = "game.exe"
cores = ["cache:no-core0", "p-cores"]
game = true

[[rule]]
path = "**/steamapps/common/**"
cores = "cache"
mode = "affinity"
priority = "above-normal"
game = true

[[rule]]
name = "browser.exe"
cores = "all"

[background]
cores = "freq"
"#;

    fn report_on(config: &str, dump: &str) -> String {
        let config = Config::parse(config).unwrap();
        let topology = Topology::from_dump(dump).unwrap();
        report("corelane.toml", &config, Ok(&topology))
    }

    #[test]
    fn reports_where_every_rule_runs() {
        let expected = "\
corelane.toml is valid: 3 rules and a background rule.

On AMD Ryzen 9 9950X3D 16-Core Processor:

  line  program                 cores           runs on     notes
  2     game.exe                cache:no-core0  CPUs 2-15   game
  7     **/steamapps/common/**  cache           CPUs 0-15   game; hard affinity; priority above-normal
  14    browser.exe             all             CPUs 0-31
  18    everything else         freq            CPUs 16-31  while a game is running
";
        assert_eq!(report_on(CONFIG, RYZEN_9950X3D), expected);
    }

    #[test]
    fn reports_rules_that_do_nothing_on_this_processor() {
        let expected = "\
corelane.toml is valid: 3 rules and a background rule.

On Model: four identical cores:

  line  program                 cores                    runs on   notes
  2     game.exe                cache:no-core0, p-cores  nowhere   game; cache:no-core0: every core has the same amount of L3 cache; p-cores: every core has the same efficiency class
  7     **/steamapps/common/**  cache                    nowhere   game; hard affinity; priority above-normal; cache: every core has the same amount of L3 cache
  14    browser.exe             all                      CPUs 0-3
  18    everything else         freq                     nowhere   while a game is running; freq: every core has the same amount of L3 cache
";
        assert_eq!(report_on(CONFIG, UNIFORM), expected);
    }

    #[test]
    fn counts_rules_in_plain_words() {
        let first_line = |config: &str| {
            let text = report_on(config, UNIFORM);
            text.lines().next().unwrap_or_default().to_owned()
        };
        assert_eq!(
            first_line(""),
            "corelane.toml is valid, but it has no rules, so it does nothing."
        );
        assert_eq!(
            first_line("[[rule]]\nname = 'a.exe'\ncores = 'all'\n"),
            "corelane.toml is valid: 1 rule."
        );
        assert_eq!(
            first_line("[background]\ncores = 'all'\nwhen = 'always'\n"),
            "corelane.toml is valid: a background rule."
        );
        assert_eq!(report_on("", UNIFORM).lines().count(), 1);
    }

    #[test]
    fn says_so_when_the_processor_could_not_be_read() {
        let config = Config::parse(CONFIG).unwrap();
        assert_eq!(
            report("corelane.toml", &config, Err("no such thing")),
            "corelane.toml is valid: 3 rules and a background rule.\n\n\
             The rules were not checked against this processor: no such thing\n"
        );
    }

    #[test]
    fn lists_every_problem_with_its_position() {
        let errors = Config::parse("rules = 1\n[[rule]]\nname = 'a.exe'\n").unwrap_err();
        assert_eq!(
            problems("my.toml", &errors),
            "my.toml: line 1, column 1: unknown key 'rules' in the top of the file; expected \
             schema, rule or background\n\
             my.toml: line 2, column 1: [[rule]] needs 'cores'\n\
             2 problems found; nothing in this file would be applied\n"
        );
        assert!(problems("my.toml", &errors[..1]).contains("1 problem found"));
    }

    #[test]
    fn counts_the_problems_that_were_too_many_to_list() {
        let mut text = String::new();
        for n in 0..250 {
            let _ = writeln!(text, "x{n} = 0");
        }
        let errors = Config::parse(&text).unwrap_err();
        let listed = problems("my.toml", &errors);
        assert_eq!(listed.lines().count(), 102);
        assert!(listed.contains("my.toml: line 101, column 1: 150 more problems are not listed\n"));
        assert!(listed.ends_with("250 problems found; nothing in this file would be applied\n"));
    }

    #[test]
    fn reads_only_files_that_can_be_configurations() {
        let folder = std::env::temp_dir().join(format!("corelane-validate-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();

        let good = folder.join("good.toml");
        std::fs::write(&good, "schema = 1\n").unwrap();
        assert_eq!(read(&good), Ok("schema = 1\n".to_owned()));

        let binary = folder.join("binary.toml");
        std::fs::write(&binary, [0xff, 0xfe, b's', 0]).unwrap();
        assert!(read(&binary).unwrap_err().ends_with("save it as UTF-8"));

        let huge = folder.join("huge.toml");
        std::fs::write(
            &huge,
            vec![b'#'; corelane_core::config::MAX_CONFIG_BYTES + 1],
        )
        .unwrap();
        assert!(read(&huge).unwrap_err().contains("is larger than 1024 KiB"));

        assert!(
            read(&folder.join("missing.toml"))
                .unwrap_err()
                .ends_with("missing.toml: there is no such file")
        );
        assert!(read(&folder).unwrap_err().starts_with("cannot read"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
