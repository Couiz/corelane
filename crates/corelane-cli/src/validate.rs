//! The `corelane validate` command.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use corelane_core::config::{Config, Placement, Priority, When};
use corelane_core::text::{core_list, cpu_list};
use corelane_core::topology::Topology;

use crate::topology::table;

/// Describes a valid configuration and what it does on a processor, or why
/// the processor could not be read.
pub(crate) fn report(name: &str, config: &Config, topology: Result<&Topology, &str>) -> String {
    let rules = config.rules().len();
    let mut out = summary(name, config);
    out.push('\n');
    out.push_str(&hotkeys(config));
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
    let mut rows = vec![["line", "program", "cores", "runs on", "notes"].map(str::to_owned)];
    for (rule, placement) in config.rules().iter().zip(&plan.rules) {
        let mut notes = Vec::new();
        if rule.main {
            notes.push("main".to_owned());
        }
        if let Some(priority) = rule.priority {
            notes.push(format!("priority {}", Priority::as_str(priority)));
        }
        rows.push(row(
            rule.line,
            rule.matcher.as_str(),
            placement,
            notes,
            topology,
        ));
    }
    if let (Some(background), Some(placement)) = (config.background(), &plan.background) {
        let mut add = |placement: &Placement<'_>, when: String| {
            let mut notes = vec![when];
            notes.extend(cramped(placement, topology));
            let line = background.line;
            rows.push(row(line, "everything else", placement, notes, topology));
        };
        for (at, placement) in &plan.beside {
            let program = config.rules().get(*at).map_or("", |r| r.matcher.as_str());
            add(placement, format!("while {program} is running"));
        }
        if let Some(placement) = &plan.together {
            add(placement, "while all of these are running".into());
        }
        match (background.when, plan.beside.is_empty()) {
            (When::MainRunning, true) => add(placement, "while a main program is running".into()),
            // Each of them has a line of its own.
            (When::MainRunning, false) => {}
            (When::Always, true) => add(placement, "always".into()),
            (When::Always, false) => add(placement, "while no main program is running".into()),
        }
    }
    table(&mut out, &rows);
    out
}

/// A warning if everything else has to share fewer cores than it needs, and
/// the processor has more.
fn cramped(placement: &Placement<'_>, topology: &Topology) -> Option<String> {
    const ENOUGH: usize = 4;
    let Placement::Cores { selection, .. } = placement else {
        return None;
    };
    let cores = selection.processors().iter().map(|p| (p.group, p.core));
    let cores = cores.collect::<BTreeSet<_>>().len();
    (cores < ENOUGH.min(topology.core_count()))
        .then(|| format!("few cores for so many programs: {cores}"))
}

/// That a configuration is valid and how much is in it, in a sentence.
pub(crate) fn summary(name: &str, config: &Config) -> String {
    let rules = config.rules().len();
    match (rules, config.background().is_some()) {
        (0, false) => format!("{name} is valid, but it has no rules, so it places no programs."),
        (0, true) => format!("{name} is valid: a background rule."),
        (1, false) => format!("{name} is valid: 1 rule."),
        (1, true) => format!("{name} is valid: 1 rule and a background rule."),
        (_, false) => format!("{name} is valid: {rules} rules."),
        (_, true) => format!("{name} is valid: {rules} rules and a background rule."),
    }
}

/// The key combinations a configuration asks for, and what each does.
/// Nothing, if it asks for none.
fn hotkeys(config: &Config) -> String {
    let asked = [
        (
            config.hotkeys().pause,
            "pauses corelane, and has it go on again",
        ),
        (config.hotkeys().reload, "reads the configuration again"),
    ];
    let mut out = String::new();
    for (hotkey, does) in asked {
        let Some(hotkey) = hotkey else { continue };
        if out.is_empty() {
            out.push_str("\nWhile corelane is in the notification area:\n\n");
        }
        let _ = writeln!(out, "  {hotkey} {does}");
    }
    out
}

/// One line of the report: where a rule's programs run, or why nowhere.
fn row(
    line: usize,
    program: &str,
    placement: &Placement<'_>,
    mut notes: Vec<String>,
    topology: &Topology,
) -> [String; 5] {
    let (cores, runs_on) = match placement {
        Placement::Cores { group, selection } => {
            let processors = selection.processors();
            let mut runs_on = format!("CPUs {}", cpu_list(processors, topology.is_multi_group()));
            // The core map counts cores. Whoever names CPUs by number is
            // not to take the one for the other.
            if let Some(cores) = core_list(processors, topology) {
                let _ = write!(runs_on, " (cores {cores})");
            }
            (group.to_string(), runs_on)
        }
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

  line  program                 cores           runs on                  notes
  2     game.exe                cache:no-core0  CPUs 2-15 (cores 1-7)    main
  7     **/steamapps/common/**  cache           CPUs 0-15 (cores 0-7)    main; priority above-normal
  13    browser.exe             all             CPUs 0-31 (cores 0-15)
  17    everything else         freq            CPUs 16-31 (cores 8-15)  while a main program is running
";
        assert_eq!(report_on(CONFIG, RYZEN_9950X3D), expected);
    }

    #[test]
    fn reports_rules_that_do_nothing_on_this_processor() {
        let expected = "\
corelane.toml is valid: 3 rules and a background rule.

On Model: four identical cores:

  line  program                 cores                    runs on               notes
  2     game.exe                cache:no-core0, p-cores  nowhere               main; cache:no-core0: every core has the same amount of L3 cache; p-cores: every core has the same efficiency class
  7     **/steamapps/common/**  cache                    nowhere               main; priority above-normal; cache: every core has the same amount of L3 cache
  13    browser.exe             all                      CPUs 0-3 (cores 0-1)
  17    everything else         freq                     nowhere               while a main program is running; freq: every core has the same amount of L3 cache
";
        assert_eq!(report_on(CONFIG, UNIFORM), expected);
    }

    #[test]
    fn says_where_the_rest_goes_beside_each_main_program() {
        let config = "\
[[rule]]
name = 'game.exe'
cores = '2-15'
main = true

[[rule]]
name = 'cut.exe'
cores = 'freq'
main = true

[[rule]]
name = 'render.exe'
cores = 'all'
main = true

[background]
cores = ['free:no-core0', '28-31']
";
        let expected = "\
  line  program          cores          runs on                  notes
  1     game.exe         2-15           CPUs 2-15 (cores 1-7)    main
  6     cut.exe          freq           CPUs 16-31 (cores 8-15)  main
  11    render.exe       all            CPUs 0-31 (cores 0-15)   main
  16    everything else  free:no-core0  CPUs 16-31 (cores 8-15)  while game.exe is running
  16    everything else  free:no-core0  CPUs 2-15 (cores 1-7)    while cut.exe is running
  16    everything else  28-31          CPUs 28-31 (cores 14-15)  while render.exe is running; few cores for so many programs: 2
";
        let report = report_on(config, RYZEN_9950X3D);
        let words = |text: &str| -> Vec<String> {
            let lines = text
                .lines()
                .map(|l| l.split_whitespace().collect::<Vec<_>>());
            lines.map(|words| words.join(" ")).collect()
        };
        assert!(words(&report).ends_with(&words(expected)), "{report}");
        let two = config.replace("cores = 'all'\nmain = true", "cores = 'all'");
        let report = report_on(&two, RYZEN_9950X3D);
        let last = "28-31 CPUs 28-31 (cores 14-15) while all of these are running; \
                    few cores for so many programs: 2";
        assert!(words(&report).last().unwrap().ends_with(last), "{report}");
        let alone = report_on(
            "[background]\nwhen = 'always'\ncores = 'free'",
            RYZEN_9950X3D,
        );
        assert_eq!(alone.matches("everything else").count(), 1, "{alone}");
        let always = config.replace("[background]", "[background]\nwhen = 'always'");
        let report = report_on(&always, RYZEN_9950X3D);
        assert!(
            report.ends_with("while no main program is running\n"),
            "{report}"
        );
    }

    #[test]
    fn counts_rules_in_plain_words() {
        let first_line = |config: &str| {
            let text = report_on(config, UNIFORM);
            text.lines().next().unwrap_or_default().to_owned()
        };
        assert_eq!(
            first_line(""),
            "corelane.toml is valid, but it has no rules, so it places no programs."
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
    fn lists_the_hotkeys_with_what_they_do() {
        let config = Config::parse(
            "[hotkeys]\npause = 'alt+ctrl+f9'\nreload = 'Ctrl+Alt+F10'\n\n\
             [[rule]]\nname = 'a.exe'\ncores = 'all'\n",
        )
        .unwrap();
        let topology = Topology::from_dump(UNIFORM).unwrap();
        let expected = "\
corelane.toml is valid: 1 rule.

While corelane is in the notification area:

  Ctrl+Alt+F9 pauses corelane, and has it go on again
  Ctrl+Alt+F10 reads the configuration again

On Model: four identical cores:

  line  program  cores  runs on               notes
  5     a.exe    all    CPUs 0-3 (cores 0-1)
";
        assert_eq!(report("corelane.toml", &config, Ok(&topology)), expected);

        // One of the two, and no rules: the hotkey is listed all the same.
        let config = Config::parse("[hotkeys]\nreload = 'F13'\n").unwrap();
        assert_eq!(
            report("corelane.toml", &config, Ok(&topology)),
            "corelane.toml is valid, but it has no rules, so it places no programs.\n\n\
             While corelane is in the notification area:\n\n  F13 reads the configuration again\n"
        );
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
}
