//! The `corelane doctor` command.
//!
//! It looks for what keeps corelane from doing its work, on this machine
//! and in what corelane itself has left on it, and says what to do about
//! each thing it finds. Like `status` it only looks, and what it could not
//! find out it says it could not: it gives no advice about that.

// Only Windows has a `doctor` command to call any of this. Elsewhere it is
// built so that its tests run there.
#![cfg_attr(
    all(not(windows), not(test)),
    expect(dead_code, reason = "called by a command only Windows has")
)]

use std::collections::BTreeMap;
use std::fmt::Write as _;

use corelane_core::power::{CoreParking, Reading, Shares, Supply};
use corelane_core::text::cpu_list;
use corelane_core::topology::{
    ClassRange, CpuSetId, CpuSetState, Group, LogicalProcessor, Selection, Topology,
};

use crate::status::{self, Configured, Programs, Remedy, Seen, Unread};

/// What a processor has for corelane to tell apart.
#[derive(Debug)]
pub(crate) struct Processor {
    /// What it is called; empty if Windows gives it no name.
    pub(crate) name: String,
    /// The CPUs of `cache` and of `freq`, if its cores differ in cache.
    pub(crate) cache: Option<(String, String)>,
    /// The CPUs of `p-cores` and of `e-cores`, if its cores differ in
    /// efficiency class.
    pub(crate) hybrid: Option<(String, String)>,
}

/// Whether Game Mode is on for the account this runs as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GameMode {
    On,
    Off,
    /// The account has no setting of its own, which leaves it on.
    Unset,
}

/// How AMD's service for processors with 3D V-Cache stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Optimizer {
    Running,
    Stopped,
    Absent,
}

/// What was found on this machine.
#[derive(Debug)]
pub(crate) struct Found {
    /// What `status` finds.
    pub(crate) seen: Seen,
    /// The processor, or why it could not be read.
    pub(crate) processor: Result<Processor, String>,
    /// The lines of a valid configuration that name only cores this
    /// processor does not have. Empty when either is not known.
    pub(crate) inactive: Vec<usize>,
    /// Game Mode, or why it could not be told.
    pub(crate) game_mode: Result<GameMode, String>,
    /// AMD's service, or why it could not be told.
    pub(crate) optimizer: Result<Optimizer, String>,
    /// What the power configuration says of parking cores, each part of
    /// it with why it could not be read where it could not.
    pub(crate) power: CoreParking,
    /// How the CPUs stood when Windows was asked.
    pub(crate) standing: Standing,
}

/// How the CPUs stood at one moment: both parts are out of one answer of
/// Windows.
#[derive(Debug)]
pub(crate) struct Standing {
    /// The scheduling classes Windows gave the CPUs of `cache` and of
    /// `freq`, in that order; `None` for a processor that does not have
    /// the two, or that could not be read; or why they could not be told.
    pub(crate) classes: Result<Option<(ClassRange, ClassRange)>, String>,
    /// The CPUs that were parked, `None` if none was; or why it could not
    /// be told.
    pub(crate) parked: Result<Option<String>, String>,
}

impl Standing {
    /// How the CPUs of `topology` stood, out of what Windows said of its
    /// CPU Sets or why it would not say.
    pub(crate) fn of(topology: Option<&Topology>, states: Result<&[CpuSetState], &str>) -> Self {
        let Some(topology) = topology else {
            return Self {
                classes: Ok(None),
                parked: Err("the processor could not be read".to_owned()),
            };
        };
        // Only a processor that has the two has classes to tell apart.
        let cache = topology.resolve(Group::Cache.into()).ok();
        let halves = cache.zip(topology.resolve(Group::Freq.into()).ok());
        let states = states.map_err(str::to_owned);
        let by_id = match states.and_then(|states| by_id(topology, states)) {
            Ok(by_id) => by_id,
            Err(why) => {
                return Self {
                    classes: halves.map_or(Ok(None), |_| Err(why.clone())),
                    parked: Err(why),
                };
            }
        };
        let state = |processor: &&LogicalProcessor| by_id.get(&processor.id).copied();
        let range = |group: &Selection<'_>| {
            let states = group.processors().iter().filter_map(state);
            ClassRange::of(states.map(|state| state.scheduling_class))
        };
        let is_parked =
            |processor: &&LogicalProcessor| state(processor).is_some_and(|state| state.parked);
        let parked: Vec<&LogicalProcessor> =
            topology.processors().iter().filter(is_parked).collect();
        Self {
            classes: Ok(halves.and_then(|(cache, freq)| range(&cache).zip(range(&freq)))),
            parked: Ok((!parked.is_empty()).then(|| cpu_list(&parked, topology.is_multi_group()))),
        }
    }
}

/// What Windows said of each CPU of `topology`, by the CPU's identifier.
///
/// The processor was read from one answer of Windows and `states` is
/// another. Where the two are not about the same CPUs, one and all,
/// nothing is made of either: a part of an answer would pass for all of
/// it.
fn by_id<'a>(
    topology: &Topology,
    states: &'a [CpuSetState],
) -> Result<BTreeMap<CpuSetId, &'a CpuSetState>, String> {
    let by_id: BTreeMap<CpuSetId, &CpuSetState> =
        states.iter().map(|state| (state.id, state)).collect();
    let processors = topology.processors();
    // As many of the one as of the other, no CPU said twice, and every
    // CPU said: then none is said that is not there.
    let same = by_id.len() == states.len()
        && states.len() == processors.len()
        && processors.iter().all(|cpu| by_id.contains_key(&cpu.id));
    if same {
        Ok(by_id)
    } else {
        Err("Windows did not describe the same CPUs as when the processor was read".to_owned())
    }
}

/// What `doctor` says, and how much of it needs putting right.
#[derive(Debug)]
pub(crate) struct Report {
    pub(crate) text: String,
    pub(crate) problems: usize,
}

/// `1 setting`, `2 settings`.
fn settings(count: usize) -> String {
    match count {
        1 => "1 setting".to_owned(),
        count => format!("{count} settings"),
    }
}

/// What is said about the processor.
fn processor(found: &Found) -> String {
    let processor = match &found.processor {
        Ok(processor) => processor,
        Err(why) => return format!("Processor: it could not be read ({why})."),
    };
    let name = match processor.name.as_str() {
        "" => "it has no name",
        name => name,
    };
    let mut line = format!("Processor: {name}.");
    if let Some((cache, freq)) = &processor.cache {
        let _ = write!(line, " `cache` is CPUs {cache}, `freq` is CPUs {freq}.");
    }
    if let Some((fast, slow)) = &processor.hybrid {
        let _ = write!(line, " `p-cores` is CPUs {fast}, `e-cores` is CPUs {slow}.");
    }
    if processor.cache.is_none() && processor.hybrid.is_none() {
        line.push_str(" Its cores all have the same cache and the same efficiency class.");
    }
    line
}

/// The service AMD installs for processors with 3D V-Cache, by its name.
const OPTIMIZER: &str = "AMD 3D V-Cache Performance Optimizer";

/// Windows' processor power profile that goes with Game Mode, by what
/// Windows calls it. Microsoft documents it as the one that is enabled
/// when Game Mode is switched on and a game is being played.
const PROFILE: &str = "Windows' power profile named GameMode";

/// Whether the processor is known to have cores of one efficiency class
/// only. For cores of class 1 Microsoft documents a setting of their own,
/// which is not read, so only of such a processor does the setting that
/// is read say anything about all of its cores.
fn one_class(found: &Found) -> bool {
    matches!(&found.processor, Ok(processor) if processor.hybrid.is_none())
}

/// What a share of the CPUs to keep unparked comes to, as far as that is
/// known. Microsoft documents that 100% switches core parking off; that
/// is a thing to say of the whole processor, and is said only where
/// `one_class` holds. That less than 100% allows parking needs no more
/// than the cores the setting is for.
fn comes_to(share: u8, one_class: bool) -> &'static str {
    match (share, one_class) {
        (100, true) => ", which switches core parking off",
        (100, false) => "",
        _ => ", which allows core parking",
    }
}

/// What is said of what one power plan says, beginning with `under`,
/// which names the plan. Its two shares were read apart and are said
/// apart: one that could not be read does not take the other with it.
fn shares(under: &str, shares: &Shares, one_class: bool) -> String {
    // Only of a processor with one efficiency class is the setting known
    // to be about all of the CPUs. Elsewhere it is named and no more.
    let setting = if one_class {
        "the minimum share of the CPUs to keep unparked (CPMINCORES)"
    } else {
        "the core parking setting CPMINCORES"
    };

    let mut out = match shares.own {
        Ok(own) => format!("{under}, {setting} is {own}%{}.", comes_to(own, one_class)),
        Err(why) => format!("{under}, {setting} could not be read ({why})."),
    };
    out.push_str(" Under that plan, ");
    let _ = match shares.game_mode {
        Ok(Some(share)) => {
            let effect = comes_to(share, one_class);
            let when = if effect.is_empty() {
                ""
            } else {
                " while that profile is in force"
            };
            write!(out, "{PROFILE} puts {share}% in its place{effect}{when}.")
        }
        // Not found is not "none": Windows may go by a value that is kept
        // elsewhere. What was looked for is said, and nothing is made of
        // not finding it.
        Ok(None) => write!(
            out,
            "no overriding or provisioned value was found for {PROFILE}, which leaves open \
             what holds while that profile is in force."
        ),
        Err(why) => write!(
            out,
            "what {PROFILE} puts in its place could not be read ({why})."
        ),
    };
    out
}

/// What is said of what was read for one supply, which `supply` names:
/// what the active plan says and, where a plan is on record as laid over
/// it, what that one says. Neither is put before the other.
fn reading(supply: &str, reading: &Reading, one_class: bool) -> String {
    let plan = &reading.plan;
    let mut out = shares(
        &format!("Under the active power plan {supply}"),
        plan,
        one_class,
    );
    let _ = match &reading.overlay {
        Ok(None) => Ok(()),
        // Both read in full, and the same.
        Ok(Some(overlay)) if overlay == plan && plan.own.is_ok() && plan.game_mode.is_ok() => {
            write!(
                out,
                " The plan on record for the power mode, which Windows may lay over the active \
                 one, says the same."
            )
        }
        Ok(Some(overlay)) => write!(
            out,
            " {} Which of the two Windows goes by was not found out.",
            shares(
                "Under the plan on record for the power mode, which Windows may lay over the \
                 active one",
                overlay,
                one_class
            ),
        ),
        Err(why) => write!(
            out,
            " Whether a plan is on record for the power mode, which Windows may lay over the \
             active one, could not be read ({why})."
        ),
    };
    out
}

/// What is said about the power configuration: a line for the supply the
/// machine runs on, and where that is not known, that it is not and a
/// line for each.
fn power(power: &CoreParking, one_class: bool) -> String {
    let mut out = String::new();
    match power.supply {
        Ok(Some(_)) => {}
        Ok(None) => out.push_str(
            "Windows does not say whether this machine is on AC power or on battery power.\n",
        ),
        Err(code) => {
            let _ = writeln!(
                out,
                "Whether this machine is on AC power or on battery power could not be told \
                 (Windows error {code})."
            );
        }
    }
    for supply in power.supplies() {
        let on = match supply {
            Supply::Ac => "on AC power",
            Supply::Battery => "on battery power",
        };
        let _ = writeln!(out, "{}", reading(on, power.on(*supply), one_class));
    }
    out
}

/// A range of scheduling classes, written the way CPUs are.
fn range(classes: ClassRange) -> String {
    if classes.lowest == classes.highest {
        classes.lowest.to_string()
    } else {
        format!("{}-{}", classes.lowest, classes.highest)
    }
}

/// The group whose CPUs all had a higher scheduling class than every CPU
/// of the other, and then the other, each with its classes; `None` if
/// neither had.
fn ranked(cache: ClassRange, freq: ClassRange) -> Option<[(&'static str, ClassRange); 2]> {
    if cache.is_above(freq) {
        Some([("cache", cache), ("freq", freq)])
    } else if freq.is_above(cache) {
        Some([("freq", freq), ("cache", cache)])
    } else {
        None
    }
}

/// What is said about the scheduling classes of `cache` and of `freq`;
/// nothing for a processor that does not have the two.
///
/// Windows lists the class of a CPU without saying what it means. What it
/// gave is said as what it gave, and what is made of it is said to be
/// made of it.
fn scheduling(found: &Found) -> Option<String> {
    const MEANING: &str = "What a scheduling class means is not documented; that Windows \
                           prefers the CPUs with the higher ones is an assumption.";

    let (cache, freq) = match &found.standing.classes {
        Ok(classes) => (*classes)?,
        Err(why) => {
            return Some(format!(
                "Which of `cache` and `freq` Windows gives the higher scheduling classes could \
                 not be told ({why})."
            ));
        }
    };
    Some(match ranked(cache, freq) {
        Some([(higher, above), (lower, below)]) => format!(
            "Windows gave the CPUs of `{higher}` the higher scheduling classes when it was \
             asked: {}, against {} for `{lower}`. {MEANING}",
            range(above),
            range(below),
        ),
        // The same range, which is not to say the same classes within it.
        None if cache == freq => format!(
            "Windows gave the CPUs of `cache` and of `freq` the same range of scheduling \
             classes when it was asked: {}. {MEANING}",
            range(cache),
        ),
        None => format!(
            "Windows gave neither `cache` nor `freq` the higher scheduling classes throughout \
             when it was asked: {} for `cache`, {} for `freq`. {MEANING}",
            range(cache),
            range(freq),
        ),
    })
}

/// What is said about core parking and what has a say in it.
fn parking(found: &Found) -> String {
    let mut out = String::new();
    out.push_str(match &found.game_mode {
        Ok(GameMode::On) => "Game Mode is on for the account this runs as.\n",
        Ok(GameMode::Off) => "Game Mode is off for the account this runs as.\n",
        Ok(GameMode::Unset) => {
            "Game Mode has no setting of its own for the account this runs as, and Windows \
             has it on by default.\n"
        }
        Err(_) => "",
    });
    if let Err(why) = &found.game_mode {
        let _ = writeln!(out, "Whether Game Mode is on could not be told ({why}).");
    }
    match &found.optimizer {
        Ok(Optimizer::Running) => {
            let _ = writeln!(out, "{OPTIMIZER} is running.");
        }
        Ok(Optimizer::Stopped) => {
            let _ = writeln!(out, "{OPTIMIZER} is installed, and not running.");
        }
        Ok(Optimizer::Absent) => {
            let _ = writeln!(out, "{OPTIMIZER} is not installed.");
        }
        Err(why) => {
            let _ = writeln!(
                out,
                "Whether {OPTIMIZER} is running could not be told ({why})."
            );
        }
    }
    out.push_str(&power(&found.power, one_class(found)));
    // Microsoft documents a second setting for the cores of efficiency
    // class 1 of a processor that has such. It is not read, and that is
    // said.
    if matches!(&found.processor, Ok(processor) if processor.hybrid.is_some()) {
        out.push_str(
            "This processor has cores of more than one efficiency class. For those of class 1 \
             Windows has a setting of its own, CPMINCORES1, which is not read here.\n",
        );
    }
    if let Some(line) = scheduling(found) {
        let _ = writeln!(out, "{line}");
    }
    match &found.standing.parked {
        Ok(None) => out.push_str("No CPUs were parked when Windows was asked.\n"),
        Ok(Some(cpus)) => {
            let _ = writeln!(
                out,
                "CPUs {cpus} were parked when Windows was asked: it keeps work off them \
                 while it can."
            );
        }
        Err(why) => {
            let _ = writeln!(out, "Which CPUs are parked could not be told ({why}).");
        }
    }
    out
}

/// What is said about what corelane has on record.
fn record(seen: &Seen) -> String {
    match &seen.on_record {
        None => "What corelane has on record as changed and not put back can only be told \
                 from an elevated terminal."
            .to_owned(),
        Some(Err(unread)) => format!(
            "What corelane has on record as changed and not put back could not be read: {}",
            unread.why()
        ),
        // A record nobody could read is no clean slate, and what a later
        // one lists is not all there may be.
        Some(Ok(lines)) if lines.is_empty() && seen.set_aside.is_some() => {
            "What corelane has on record as changed and not put back is not known: an earlier \
             record could not be read and was set aside."
                .to_owned()
        }
        Some(Ok(lines)) if lines.is_empty() => {
            "Nothing is on record as changed by corelane and not put back.".to_owned()
        }
        Some(Ok(lines)) => format!(
            "On record as changed by corelane and not put back: {}, which `corelane status` \
             lists.{}",
            settings(lines.len()),
            if seen.set_aside.is_some() {
                " That may not be all: an earlier record could not be read and was set aside."
            } else {
                ""
            }
        ),
    }
}

/// What needs putting right, each with what to do about it.
fn problems(found: &Found) -> Vec<String> {
    let seen = &found.seen;
    let mut problems = Vec::new();
    if found.processor.is_err() {
        problems.push(
            "The processor could not be read, and corelane places nothing on one it cannot \
             read."
                .to_owned(),
        );
    }
    match &seen.configuration {
        // The file corelane takes when it is not given one. What a
        // corelane that runs was started with is another matter.
        Configured::Nowhere(_) | Configured::Unreadable(_) => problems.push(
            "The configuration where corelane looks for one could not be read, and corelane \
             does not start with one it cannot read."
                .to_owned(),
        ),
        Configured::Invalid(_) => problems.push(
            "The configuration where corelane looks for one has problems, and corelane does \
             not start with it: `corelane validate` lists them."
                .to_owned(),
        ),
        Configured::Missing(_) | Configured::Valid(..) => {}
    }
    // A corelane that starts goes through everything in its data
    // directory, and refuses all of it for one file others can change or
    // read.
    let remedies: Vec<&Remedy> = [
        seen.on_record.as_ref().and_then(|read| read.as_ref().err()),
        seen.lately.as_ref().err(),
    ]
    .into_iter()
    .flatten()
    .filter_map(Unread::remedy)
    .collect();
    if let Some(first) = remedies.first() {
        // What others were able to change is not made good by keeping
        // them from reading something else.
        let remedy = remedies
            .iter()
            .find(|remedy| ***remedy == Remedy::Delete)
            .unwrap_or(first);
        problems.push(match remedy {
            Remedy::Delete => "corelane does not use a data directory that is not protected \
                               the way it leaves one, and does not start while that is in its \
                               place: deleting it from an elevated terminal lets corelane make \
                               a new one."
                .to_owned(),
            // Deleting it would cost the log, and a record of changes not
            // yet put back, for nothing.
            Remedy::TakeEntryAway(directory) => format!(
                "corelane does not use a data directory that someone other than Administrators \
                 and SYSTEM can read, and does not start while that is so. Nothing in it needs \
                 deleting: from an elevated terminal, `icacls \"{directory}\"` shows who the \
                 entry is for, and `icacls \"{directory}\" /remove:g <who> /T` takes it away, \
                 from the files in it too.",
                directory = directory.display()
            ),
        });
        // Nor does `corelane reset` use it.
        return problems;
    }
    if let Some(file) = &seen.set_aside {
        problems.push(format!(
            "An earlier record of corelane's changes could not be read and was set aside as \
             {}, so there is no telling what is left to put back. For as long as that file is \
             there, `corelane reset` says so and `corelane uninstall` keeps corelane's files. {}",
            file.display(),
            corelane_core::text::SETTLING_A_RECORD_SET_ASIDE
        ));
    }
    match &seen.on_record {
        Some(Ok(lines)) if !lines.is_empty() => {
            // Whoever runs puts them back when it stops. With nobody
            // running, nobody will.
            let nobody =
                seen.unlisted.is_none() && seen.trays.is_empty() && seen.terminals.is_empty();
            if nobody {
                problems.push(format!(
                    "{} on record as changed and not put back, and no corelane was seen \
                     running that would put {} back: `corelane reset` does, from an elevated \
                     terminal.",
                    match lines.len() {
                        1 => "1 setting is".to_owned(),
                        count => format!("{count} settings are"),
                    },
                    if lines.len() == 1 { "it" } else { "them" },
                ));
            }
        }
        Some(Err(Unread::Damaged(_))) => problems.push(
            "What corelane has on record makes no sense, so nothing can be put back from it. \
             The next corelane to start, or `corelane reset`, sets the record aside as \
             `journal.damaged` and says so."
                .to_owned(),
        ),
        // Not read is not known: there is nothing to put right in that.
        _ => {}
    }
    problems
}

/// What is worth knowing about cores that Windows may park.
///
/// It is the power configuration that allows cores to be parked, so it is
/// what decides whether there is anything to say; Game Mode and AMD's
/// service only decide what. Each thing is said where what it needs holds
/// of every plan that may be the one in force, and not where any of that
/// could not be read. What follows from what was read, and was not itself
/// read or watched, is said with "may".
fn parked_cores(found: &Found) -> Vec<String> {
    let power = &found.power;
    let mut notes = Vec::new();

    // The plan's own share, which says nothing of the time a profile is
    // in force. What the profile does to it is added where that is known
    // to end the parking, and left unsaid otherwise.
    if power.in_every_case(|plan| matches!(plan.own, Ok(share) if share < 100)) {
        let mut note = "The active power plan allows core parking: Windows may park CPUs when it \
                        sees fit, and what corelane places on a parked CPU may not get to run \
                        there."
            .to_owned();
        if power.in_every_case(|plan| plan.game_mode == Ok(Some(100))) {
            let _ = write!(
                note,
                " While {PROFILE} is in force it puts 100% in its place{}.",
                comes_to(100, one_class(found))
            );
        }
        note.push_str(" `powercfg /qh scheme_current sub_processor CPMINCORES` shows the setting.");
        notes.push(note);
    }

    // The profile, which matters where it is known to allow parking,
    // where Game Mode is on, and on a processor corelane could place
    // anything on.
    let in_games =
        power.in_every_case(|plan| matches!(plan.game_mode, Ok(Some(share)) if share < 100));
    let game_mode = matches!(found.game_mode, Ok(GameMode::On | GameMode::Unset));
    let (true, true, Ok(processor)) = (in_games, game_mode, &found.processor) else {
        return notes;
    };
    // What AMD's service has to do with it, on a processor that has the
    // two kinds of cores it is for. What it does was read in the code of
    // one version of it and not watched, and which cores are parked was
    // not watched either: both are said with "may".
    let service = match (&processor.cache, &found.optimizer) {
        (Some(_), Ok(Optimizer::Running)) => format!(
            " {OPTIMIZER} is running. It may ask for the cores of `cache` to rank first for a \
             game, and the cores that are parked may then be those of `freq`."
        ),
        (Some(_), Ok(stands @ (Optimizer::Stopped | Optimizer::Absent))) => {
            let lately = match &found.standing.classes {
                Ok(Some((cache, freq))) => match ranked(*cache, *freq) {
                    Some([(higher, _), _]) => format!(
                        ", and when Windows was asked the CPUs of `{higher}` had the higher ones"
                    ),
                    None => ", and when Windows was asked neither `cache` nor `freq` had the \
                             higher ones throughout"
                        .to_owned(),
                },
                Ok(None) | Err(_) => String::new(),
            };
            format!(
                " {OPTIMIZER} is not {}: which cores stay unparked may then go by the \
                 scheduling classes in force at the time{lately}.",
                if *stands == Optimizer::Absent {
                    "installed"
                } else {
                    "running"
                },
            )
        }
        // A processor whose cores all have the same cache, or one whose
        // service could not be asked about: what holds either way.
        (None, _) | (Some(_), Err(_)) => String::new(),
    };
    let mut note = format!(
        "Game Mode is on and {PROFILE} allows core parking, so cores may be parked while a game \
         runs.{service} What corelane places on a parked core may not get to run there."
    );
    // Switching Game Mode off leaves the plan's own share, which may allow
    // more parking than the profile does. It is only suggested where the
    // plan is known to switch core parking off.
    if one_class(found) && power.in_every_case(|plan| plan.own == Ok(100)) {
        note.push_str(" You can turn Game Mode off in Settings, under Gaming.");
    }
    notes.push(note);
    notes
}

/// What is worth knowing, each with what to do about it.
fn notes(found: &Found) -> Vec<String> {
    let seen = &found.seen;
    let mut notes = Vec::new();
    if matches!(seen.configuration, Configured::Missing(_)) {
        notes.push(
            "There is no configuration where corelane looks for one when it is not given a \
             file: `corelane init` creates one there to start from. What a corelane that is \
             running was started with is not known here."
                .to_owned(),
        );
    }
    if !found.inactive.is_empty() {
        let lines: Vec<String> = found.inactive.iter().map(ToString::to_string).collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let (which, they) = match lines.len() {
            1 => ("Line", "names"),
            _ => ("Lines", "name"),
        };
        notes.push(format!(
            "{which} {} of the configuration {they} only cores this processor does not have, \
             so nothing is done about {}: `corelane validate` shows why.",
            status::listed(&lines),
            if lines.len() == 1 { "it" } else { "them" },
        ));
    }
    notes.extend(parked_cores(found));
    if let Some(rivals) = status::rivals(seen) {
        notes.push(rivals);
    }
    let half = matches!(
        (seen.programs, seen.task),
        (Some(Programs::Part), _)
            | (Some(Programs::All), Some(false))
            | (Some(Programs::Missing), Some(true))
    );
    if half {
        notes.push(
            "Only part of what `corelane install` puts in place is there. Running it again \
             puts the rest there, and `corelane uninstall` removes what is there."
                .to_owned(),
        );
    }
    notes
}

/// Says what was found and what to do about it, for a person.
pub(crate) fn report(found: &Found) -> Report {
    let seen = &found.seen;
    let mut out = String::new();
    let _ = writeln!(out, "{}", processor(found));
    let _ = writeln!(out, "Configuration: {}", seen.configuration.sentence());
    out.push_str(&status::running(seen));
    let _ = writeln!(out, "{}", status::installation(seen));
    out.push_str(&parking(found));
    let _ = writeln!(out, "{}", record(seen));
    if let Err(unread) = &seen.lately {
        let _ = writeln!(out, "Its log could not be read: {}", unread.why());
    }

    let problems = problems(found);
    let notes = notes(found);
    if problems.is_empty() && notes.is_empty() {
        out.push_str("\nNothing was found that needs doing.\n");
    }
    for (title, items) in [("To put right:", &problems), ("Worth knowing:", &notes)] {
        if items.is_empty() {
            continue;
        }
        let _ = write!(out, "\n{title}\n\n");
        for item in items {
            let _ = writeln!(out, "  - {item}");
        }
    }
    Report {
        text: corelane_core::text::plain_lines(&out),
        problems: problems.len(),
    }
}

#[cfg(windows)]
pub(crate) use windows::look;

#[cfg(windows)]
mod windows {
    use corelane_core::config::Placement;
    use corelane_core::text::cpu_list;
    use corelane_core::topology::{self, Group, Topology};
    use corelane_core::{machine, power};

    use super::{Found, GameMode, Optimizer, Processor, Standing};
    use crate::status::{self, Configured};

    /// Looks at this machine. Nothing is changed and nothing is held.
    pub(crate) fn look() -> Found {
        let seen = status::look();
        let topology = topology::detect();
        let inactive = match (&seen.configuration, &topology) {
            (Configured::Valid(_, config), Ok(topology)) => {
                let plan = config.resolve(topology);
                let does_nothing =
                    |placement: &Placement<'_>| matches!(placement, Placement::Inactive { .. });
                let rules = config.rules().iter().zip(&plan.rules);
                let mut lines: Vec<usize> = rules
                    .filter(|(_, placement)| does_nothing(placement))
                    .map(|(rule, _)| rule.line)
                    .collect();
                if let (Some(background), Some(placement)) = (config.background(), &plan.background)
                    && does_nothing(placement)
                {
                    lines.push(background.line);
                }
                lines
            }
            _ => Vec::new(),
        };
        let windows_error = |code: u32| format!("Windows error {code}");
        // One answer for which CPUs are parked and for their scheduling
        // classes: the two lines of the report are about one moment. With
        // no processor to tell it of, Windows is not asked: an answer could
        // not be used, and why it failed would go unsaid.
        let states = match &topology {
            Ok(_) => topology::cpu_set_states().map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        Found {
            inactive,
            game_mode: machine::game_mode()
                .map(|found| match found {
                    machine::GameMode::On => GameMode::On,
                    machine::GameMode::Off => GameMode::Off,
                    machine::GameMode::Unset => GameMode::Unset,
                })
                .map_err(windows_error),
            optimizer: machine::cache_optimizer()
                .map(|found| match found {
                    machine::Service::Running => Optimizer::Running,
                    machine::Service::Stopped => Optimizer::Stopped,
                    machine::Service::Absent => Optimizer::Absent,
                })
                .map_err(windows_error),
            power: power::core_parking(),
            standing: Standing::of(
                topology.as_ref().ok(),
                states.as_deref().map_err(String::as_str),
            ),
            processor: topology.as_ref().map(describe).map_err(ToString::to_string),
            seen,
        }
    }

    /// What `topology` has for corelane to tell apart.
    fn describe(topology: &Topology) -> Processor {
        let cpus = |group: Group| {
            let selection = topology.resolve(group.into()).ok()?;
            Some(cpu_list(selection.processors(), topology.is_multi_group()))
        };
        let pair = |one: Group, other: Group| Some((cpus(one)?, cpus(other)?));
        Processor {
            name: topology.name().to_owned(),
            cache: pair(Group::Cache, Group::Freq),
            hybrid: pair(Group::PCores, Group::ECores),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use corelane_core::config::Config;
    use corelane_core::power::Unread as NotRead;
    use corelane_core::topology::L3Cache;

    use super::*;

    /// How every line about a power plan begins and goes on, on AC power
    /// and with nothing left unread.
    const PLAN: &str = "Under the active power plan on AC power, the minimum share of the CPUs \
                        to keep unparked (CPMINCORES) is";
    const UNDER: &str = "Under that plan, Windows' power profile named GameMode puts";
    const IN_FORCE: &str = "while that profile is in force.";

    /// What is said where the registry holds no value for the profile.
    const NOT_FOUND: &str = "Under that plan, no overriding or provisioned value was found \
                             for Windows' power profile named GameMode, which leaves open what \
                             holds while that profile is in force.";

    /// The plan laid over the active one, as it is called.
    const OVERLAY: &str = "plan on record for the power mode, which Windows may lay over the \
                           active one";

    /// What every line about scheduling classes ends with.
    const MEANING: &str = "What a scheduling class means is not documented; that Windows prefers \
                           the CPUs with the higher ones is an assumption.";

    /// What is worth knowing where the plan itself allows core parking,
    /// up to where it may go on about the profile, and how it ends.
    const PLAN_NOTE: &str = "The active power plan allows core parking: Windows may park CPUs \
                             when it sees fit, and what corelane places on a parked CPU may not \
                             get to run there.";
    const SETTING: &str = "`powercfg /qh scheme_current sub_processor CPMINCORES` shows the \
                           setting.";

    /// What is worth knowing where the profile allows core parking and
    /// Game Mode is on: how it begins and how it ends.
    const GAMES: &str = "Game Mode is on and Windows' power profile named GameMode allows core \
                         parking, so cores may be parked while a game runs.";
    const PLACED: &str = "What corelane places on a parked core may not get to run there. You \
                          can turn Game Mode off in Settings, under Gaming.";

    /// No notes.
    const NONE: [&str; 0] = [];

    fn valid() -> Configured {
        Configured::Valid(
            "config.toml".to_owned(),
            Config::parse("[[rule]]\nname = \"a.exe\"\ncores = \"cache\"\n").unwrap(),
        )
    }

    /// What a plan says that keeps `own` percent of the CPUs unparked and
    /// under which the registry holds `game_mode` for the profile.
    fn plan(own: u8, game_mode: Option<u8>) -> Shares {
        Shares {
            own: Ok(own),
            game_mode: Ok(game_mode),
        }
    }

    /// What is read where no plan is on record over the active one.
    fn alone(plan: Shares) -> Reading {
        Reading {
            plan,
            overlay: Ok(None),
        }
    }

    /// A power configuration that says the same on either supply, on a
    /// machine that is on AC power.
    fn on_ac(reading: Reading) -> CoreParking {
        CoreParking {
            supply: Ok(Some(Supply::Ac)),
            ac: reading,
            battery: reading,
        }
    }

    fn span(lowest: u8, highest: u8) -> ClassRange {
        ClassRange { lowest, highest }
    }

    /// A processor whose cores differ in efficiency class and not in
    /// cache.
    fn hybrid() -> Processor {
        Processor {
            name: "A Processor".to_owned(),
            cache: None,
            hybrid: Some(("0-7".to_owned(), "8-15".to_owned())),
        }
    }

    /// A machine with nothing to say about: corelane installed and at
    /// work on a processor it was made for, looked at with administrator
    /// rights. Its power configuration is the one of the machine this was
    /// written on, where the plan parks nothing and the profile lets half
    /// of the CPUs be parked; Game Mode is off.
    fn found() -> Found {
        Found {
            seen: Seen {
                elevated: true,
                trays: vec![r"C:\Program Files\corelane\corelane-tray.exe".to_owned()],
                folder: Some(PathBuf::from(r"C:\Program Files\corelane")),
                programs: Some(Programs::All),
                task: Some(true),
                configuration: valid(),
                on_record: Some(Ok(vec!["game.exe (1234): CPUs 0-15".to_owned()])),
                ..Seen::default()
            },
            processor: Ok(Processor {
                name: "A Processor".to_owned(),
                cache: Some(("0-15".to_owned(), "16-31".to_owned())),
                hybrid: None,
            }),
            inactive: Vec::new(),
            game_mode: Ok(GameMode::Off),
            optimizer: Ok(Optimizer::Running),
            power: on_ac(alone(plan(100, Some(50)))),
            standing: Standing {
                classes: Ok(Some((span(0, 7), span(8, 14)))),
                parked: Ok(None),
            },
        }
    }

    /// [`found`] with Game Mode and AMD's service as given.
    fn with(game_mode: GameMode, optimizer: Optimizer) -> Found {
        Found {
            game_mode: Ok(game_mode),
            optimizer: Ok(optimizer),
            ..found()
        }
    }

    /// The line about the power configuration of [`found`].
    fn power_line() -> String {
        format!(
            "{PLAN} 100%, which switches core parking off. {UNDER} 50% in its place, which \
             allows core parking {IN_FORCE}"
        )
    }

    /// The parts of a report after what was found: what needs putting
    /// right, and what is worth knowing.
    fn advice(found: &Found) -> (Vec<String>, Vec<String>) {
        (problems(found), notes(found))
    }

    #[test]
    fn a_machine_with_nothing_wrong() {
        let report = report(&found());
        assert_eq!(report.problems, 0);
        assert_eq!(
            report.text,
            "Processor: A Processor. `cache` is CPUs 0-15, `freq` is CPUs 16-31.\n\
             Configuration: config.toml is valid: 1 rule.\n\
             corelane-tray.exe, which puts corelane in the notification area, is running \
             (C:\\Program Files\\corelane\\corelane-tray.exe).\n\
             Its programs are in C:\\Program Files\\corelane. Windows has an entry for a task \
             named corelane.\n\
             Game Mode is off for the account this runs as.\n\
             AMD 3D V-Cache Performance Optimizer is running.\n\
             Under the active power plan on AC power, the minimum share of the CPUs to keep \
             unparked (CPMINCORES) is 100%, which switches core parking off. Under that plan, \
             Windows' power profile named GameMode puts 50% in its place, which allows core \
             parking while that profile is in force.\n\
             Windows gave the CPUs of `freq` the higher scheduling classes when it was asked: \
             8-14, against 0-7 for `cache`. What a scheduling class means is not documented; \
             that Windows prefers the CPUs with the higher ones is an assumption.\n\
             No CPUs were parked when Windows was asked.\n\
             On record as changed by corelane and not put back: 1 setting, which `corelane \
             status` lists.\n\
             \n\
             Nothing was found that needs doing.\n"
        );
    }

    #[test]
    fn what_needs_doing_comes_after_what_was_found() {
        let wrong = Found {
            seen: Seen {
                rivals: vec!["CPU Set Setter"],
                configuration: Configured::Invalid("config.toml".to_owned()),
                ..found().seen
            },
            game_mode: Ok(GameMode::On),
            ..found()
        };
        let report = report(&wrong);
        // What is worth knowing is not what needs putting right.
        assert_eq!(report.problems, 1);
        let (_, after) = report
            .text
            .split_once("status` lists.\n")
            .expect("the record is the last thing found");
        assert_eq!(
            after,
            "\nTo put right:\n\
             \n  - The configuration where corelane looks for one has problems, and corelane \
             does not start with it: `corelane validate` lists them.\n\
             \nWorth knowing:\n\
             \n  - Game Mode is on and Windows' power profile named GameMode allows core \
             parking, so cores may be parked while a game runs. AMD 3D V-Cache Performance \
             Optimizer is running. It may ask for the cores of `cache` to rank first for a \
             game, and the cores that are parked may then be those of `freq`. What corelane \
             places on a parked core may not get to run there. You can turn Game Mode off in \
             Settings, under Gaming.\n  \
             - CPU Set Setter is running as well. If it sets cores on the same programs, \
             corelane and such a program undo each other's work: use one at a time.\n"
        );
        assert!(!report.text.contains("Nothing was found"));
    }

    #[test]
    fn the_processor_is_said_by_what_it_has_to_tell_apart() {
        let line = |described: Result<Processor, String>| {
            processor(&Found {
                processor: described,
                ..found()
            })
        };
        assert_eq!(
            line(Ok(Processor {
                name: String::new(),
                cache: None,
                hybrid: Some(("0-7".to_owned(), "8-15".to_owned())),
            })),
            "Processor: it has no name. `p-cores` is CPUs 0-7, `e-cores` is CPUs 8-15."
        );
        assert_eq!(
            line(Ok(Processor {
                name: "Plain".to_owned(),
                cache: None,
                hybrid: None,
            })),
            "Processor: Plain. Its cores all have the same cache and the same efficiency class."
        );
        assert_eq!(
            line(Err("Windows would not say".to_owned())),
            "Processor: it could not be read (Windows would not say)."
        );
        let unread = Found {
            processor: Err("Windows would not say".to_owned()),
            ..found()
        };
        assert_eq!(
            problems(&unread),
            [
                "The processor could not be read, and corelane places nothing on one it cannot \
              read."
            ]
        );
    }

    #[test]
    fn each_share_is_said_with_what_it_comes_to() {
        let line = |own, game_mode| power(&on_ac(alone(plan(own, game_mode))), true);

        assert_eq!(line(100, Some(50)), format!("{}\n", power_line()));
        // What the profile puts in the plan's place is said for what it
        // is, whether or not it differs from the plan's.
        assert_eq!(
            line(100, Some(100)),
            format!(
                "{PLAN} 100%, which switches core parking off. {UNDER} 100% in its place, \
                 which switches core parking off {IN_FORCE}\n"
            )
        );
        assert_eq!(
            line(10, Some(50)),
            format!(
                "{PLAN} 10%, which allows core parking. {UNDER} 50% in its place, which allows \
                 core parking {IN_FORCE}\n"
            )
        );
        assert_eq!(
            line(10, Some(100)),
            format!(
                "{PLAN} 10%, which allows core parking. {UNDER} 100% in its place, which \
                 switches core parking off {IN_FORCE}\n"
            )
        );
        assert_eq!(
            line(99, Some(0)),
            format!(
                "{PLAN} 99%, which allows core parking. {UNDER} 0% in its place, which allows \
                 core parking {IN_FORCE}\n"
            )
        );
    }

    #[test]
    fn nothing_is_made_of_a_profile_value_that_was_not_found() {
        // Windows may go by a value the registry does not show. That
        // none was found is said as that, and the plan's own share is
        // not passed off as what holds for a game.
        for (own, comes_to) in [
            (100, "which switches core parking off"),
            (10, "which allows core parking"),
        ] {
            let found = Found {
                power: on_ac(alone(plan(own, None))),
                ..with(GameMode::On, Optimizer::Running)
            };
            assert_eq!(
                power(&found.power, true),
                format!("{PLAN} {own}%, {comes_to}. {NOT_FOUND}\n")
            );
            let notes = parked_cores(&found);
            assert!(notes.iter().all(|note| !note.contains("Game")), "{notes:?}");
        }
        // So a plan that parks nothing leaves nothing to say, where the
        // old way of telling said that all was well.
        let unknown = Found {
            power: on_ac(alone(plan(100, None))),
            ..with(GameMode::On, Optimizer::Running)
        };
        assert_eq!(advice(&unknown), (vec![], vec![]));
        assert!(report(&unknown).text.contains(NOT_FOUND));
    }

    #[test]
    fn what_goes_for_all_cores_is_said_only_where_they_are_of_one_class() {
        let all = on_ac(alone(plan(100, Some(100))));
        // That 100% switches core parking off is a thing to say of a
        // processor whose cores all go by the setting that was read.
        // Elsewhere the setting is named, and not said to be about all of
        // the CPUs.
        let scoped = format!(
            "Under the active power plan on AC power, the core parking setting CPMINCORES is \
             100%. {UNDER} 100% in its place.\n"
        );
        assert_eq!(power(&all, false), scoped);
        assert!(power(&all, true).contains("switches core parking off"));
        // That fewer than all may be parked needs no more than the cores
        // the setting is for.
        let some = on_ac(alone(plan(10, Some(50))));
        assert_eq!(
            power(&some, false),
            format!(
                "Under the active power plan on AC power, the core parking setting CPMINCORES \
                 is 10%, which allows core parking. {UNDER} 50% in its place, which allows \
                 core parking {IN_FORCE}\n"
            )
        );

        // A processor with cores of another class, for which there is a
        // setting that is not read: that is said, and no more is
        // concluded.
        let two_classes = Found {
            processor: Ok(hybrid()),
            power: all,
            standing: Standing {
                classes: Ok(None),
                parked: Ok(None),
            },
            ..with(GameMode::On, Optimizer::Absent)
        };
        let said = parking(&two_classes);
        assert!(
            said.contains(&format!(
                "{scoped}This processor has cores of more than one efficiency class. For those \
                 of class 1 Windows has a setting of its own, CPMINCORES1, which is not read \
                 here.\n"
            )),
            "{said}"
        );
        assert!(!said.contains("switches core parking off"), "{said}");

        // A processor that could not be read is not known to have one
        // class of cores either.
        let unread = Found {
            processor: Err("Windows would not say".to_owned()),
            power: all,
            ..found()
        };
        let said = parking(&unread);
        assert!(said.contains(&scoped), "{said}");
        assert!(!said.contains("switches core parking off"), "{said}");
        assert!(!said.contains("CPMINCORES1"), "{said}");
        // One that has a single class is told without the other setting.
        assert!(!parking(&found()).contains("CPMINCORES1"));

        // Nor is it said in what is worth knowing.
        let raised = Found {
            processor: Ok(hybrid()),
            power: on_ac(alone(plan(10, Some(100)))),
            ..found()
        };
        assert_eq!(
            parked_cores(&raised),
            [format!(
                "{PLAN_NOTE} While Windows' power profile named GameMode is in force it puts \
                 100% in its place. {SETTING}"
            )]
        );
    }

    #[test]
    fn what_could_not_be_read_takes_nothing_else_with_it() {
        const OWN_UNREAD: &str = "Under the active power plan on AC power, the minimum share of \
                                  the CPUs to keep unparked (CPMINCORES) could not be read \
                                  (Windows error 5).";
        let read = |reading| Found {
            power: on_ac(reading),
            ..with(GameMode::On, Optimizer::Running)
        };

        // The plan's own share unread: what the profile puts in its
        // place is still said, and so is what needs no more than that.
        let own = read(alone(Shares {
            own: Err(NotRead::Os(5)),
            game_mode: Ok(Some(50)),
        }));
        assert_eq!(
            power(&own.power, true),
            format!(
                "{OWN_UNREAD} {UNDER} 50% in its place, which allows core parking {IN_FORCE}\n"
            )
        );
        let notes = parked_cores(&own);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].starts_with(GAMES), "{notes:?}");

        // The profile's unread: the plan's own is said, and what it is
        // enough for.
        let profile = read(alone(Shares {
            own: Ok(10),
            game_mode: Err(NotRead::NotFourBytes(2)),
        }));
        assert_eq!(
            power(&profile.power, true),
            format!(
                "{PLAN} 10%, which allows core parking. Under that plan, what Windows' power \
                 profile named GameMode puts in its place could not be read (Windows gave 2 \
                 bytes for a number of four).\n"
            )
        );
        assert_eq!(parked_cores(&profile), [format!("{PLAN_NOTE} {SETTING}")]);

        // Both unread, each with its own reason.
        let neither = read(alone(Shares {
            own: Err(NotRead::Os(5)),
            game_mode: Err(NotRead::NotAPercentage(250)),
        }));
        assert_eq!(
            power(&neither.power, true),
            format!(
                "{OWN_UNREAD} Under that plan, what Windows' power profile named GameMode puts \
                 in its place could not be read (250 is not a percentage).\n"
            )
        );
        assert_eq!(parked_cores(&neither), NONE);

        // Whether a plan is on record over the active one, unread: what
        // the active plan says is still said. Nothing is advised, since
        // the plan that could not be told might be the one that counts.
        let overlay = read(Reading {
            plan: plan(10, Some(50)),
            overlay: Err(NotRead::NotAPlan),
        });
        assert_eq!(
            power(&overlay.power, true),
            format!(
                "{PLAN} 10%, which allows core parking. {UNDER} 50% in its place, which allows \
                 core parking {IN_FORCE} Whether a plan is on record for the power mode, which \
                 Windows may lay over the active one, could not be read (what is on record \
                 names no plan).\n"
            )
        );
        assert_eq!(parked_cores(&overlay), NONE);

        // None of it is something to put right.
        for found in [own, profile, neither, overlay] {
            assert_eq!(report(&found).problems, 0);
        }
    }

    #[test]
    fn a_supply_that_is_not_known_is_said_and_so_is_what_holds_on_each() {
        let battery = format!(
            "Under the active power plan on battery power, the minimum share of the CPUs to \
             keep unparked (CPMINCORES) is 10%, which allows core parking. {UNDER} 50% in its \
             place, which allows core parking {IN_FORCE}"
        );
        // The shares of the machine this was written on.
        let machine = |supply| Found {
            power: CoreParking {
                supply,
                ac: alone(plan(100, Some(50))),
                battery: alone(plan(10, Some(50))),
            },
            ..with(GameMode::On, Optimizer::Running)
        };
        let games = |found: &Found| -> Vec<bool> {
            let notes = parked_cores(found);
            notes.iter().map(|note| note.starts_with(GAMES)).collect()
        };

        let plugged = machine(Ok(Some(Supply::Ac)));
        assert_eq!(power(&plugged.power, true), format!("{}\n", power_line()));
        assert_eq!(games(&plugged), [true]);
        let unplugged = machine(Ok(Some(Supply::Battery)));
        assert_eq!(power(&unplugged.power, true), format!("{battery}\n"));
        assert_eq!(games(&unplugged), [false, true]);

        // Where Windows does not know the supply, or would not say, that
        // is said, and so is what holds on each.
        let unknown = machine(Ok(None));
        assert_eq!(
            power(&unknown.power, true),
            format!(
                "Windows does not say whether this machine is on AC power or on battery \
                 power.\n{}\n{battery}\n",
                power_line()
            )
        );
        let untold = machine(Err(31));
        assert_eq!(
            power(&untold.power, true),
            format!(
                "Whether this machine is on AC power or on battery power could not be told \
                 (Windows error 31).\n{}\n{battery}\n",
                power_line()
            )
        );
        // The profile allows parking on both, so that is worth knowing
        // whichever it is. The plan allows it on one only, so that is
        // not.
        assert_eq!(games(&unknown), [true]);
        assert_eq!(games(&untold), [true]);
    }

    #[test]
    fn a_plan_on_record_over_the_active_one_is_said_and_neither_is_taken() {
        let over = |active, overlay| Found {
            power: on_ac(Reading {
                plan: active,
                overlay: Ok(Some(overlay)),
            }),
            ..with(GameMode::On, Optimizer::Running)
        };

        // The two say the same: that is all that is said of the second.
        let same = over(plan(100, Some(50)), plan(100, Some(50)));
        assert_eq!(
            power(&same.power, true),
            format!("{} The {OVERLAY}, says the same.\n", power_line())
        );
        assert_eq!(parked_cores(&same).len(), 1);

        // They differ: both are said, and which one counts is left open.
        // What holds of both is still worth knowing: here, that the
        // profile allows parking. That the plan itself does is not.
        let differ = over(plan(100, Some(50)), plan(10, Some(25)));
        assert_eq!(
            power(&differ.power, true),
            format!(
                "{} Under the {OVERLAY}, the minimum share of the CPUs to keep unparked \
                 (CPMINCORES) is 10%, which allows core parking. {UNDER} 25% in its place, \
                 which allows core parking {IN_FORCE} Which of the two Windows goes by was not \
                 found out.\n",
                power_line()
            )
        );
        let notes = parked_cores(&differ);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].starts_with(GAMES), "{notes:?}");

        // One of the two has no value for the profile: nothing is known
        // to hold of both.
        let one = over(plan(100, Some(50)), plan(100, None));
        assert_eq!(
            power(&one.power, true),
            format!(
                "{} Under the {OVERLAY}, the minimum share of the CPUs to keep unparked \
                 (CPMINCORES) is 100%, which switches core parking off. {NOT_FOUND} Which of \
                 the two Windows goes by was not found out.\n",
                power_line()
            )
        );
        assert_eq!(parked_cores(&one), NONE);

        // Two that could not be read are not two that say the same.
        let unread = Shares {
            own: Err(NotRead::Os(5)),
            game_mode: Ok(Some(50)),
        };
        let said = power(&over(unread, unread).power, true);
        assert!(!said.contains("says the same"), "{said}");
        assert!(
            said.ends_with("Which of the two Windows goes by was not found out.\n"),
            "{said}"
        );
    }

    #[test]
    fn the_scheduling_classes_are_said_as_windows_gave_them() {
        let line = |classes| {
            scheduling(&Found {
                standing: Standing {
                    classes,
                    parked: Ok(None),
                },
                ..found()
            })
        };
        let said = |text: &str| Some(format!("{text} {MEANING}"));

        assert_eq!(
            line(Ok(Some((span(0, 7), span(8, 14))))),
            said(
                "Windows gave the CPUs of `freq` the higher scheduling classes when it was \
                 asked: 8-14, against 0-7 for `cache`."
            )
        );
        assert_eq!(
            line(Ok(Some((span(8, 14), span(0, 7))))),
            said(
                "Windows gave the CPUs of `cache` the higher scheduling classes when it was \
                 asked: 8-14, against 0-7 for `freq`."
            )
        );
        // A class that all of a group has is written as one.
        assert_eq!(
            line(Ok(Some((span(1, 1), span(0, 0))))),
            said(
                "Windows gave the CPUs of `cache` the higher scheduling classes when it was \
                 asked: 1, against 0 for `freq`."
            )
        );
        // One class in common is enough for neither to be the higher.
        for (cache, freq) in [(span(0, 9), span(8, 14)), (span(0, 8), span(8, 14))] {
            assert_eq!(
                line(Ok(Some((cache, freq)))),
                said(&format!(
                    "Windows gave neither `cache` nor `freq` the higher scheduling classes \
                     throughout when it was asked: 0-{} for `cache`, 8-14 for `freq`.",
                    cache.highest
                ))
            );
        }
        // The same range is not the same classes: what is in between is
        // not known from a range.
        assert_eq!(
            line(Ok(Some((span(0, 7), span(0, 7))))),
            said(
                "Windows gave the CPUs of `cache` and of `freq` the same range of scheduling \
                 classes when it was asked: 0-7."
            )
        );
        assert_eq!(
            line(Ok(Some((span(3, 3), span(3, 3))))),
            said(
                "Windows gave the CPUs of `cache` and of `freq` the same range of scheduling \
                 classes when it was asked: 3."
            )
        );

        assert_eq!(
            line(Err("Windows would not say".to_owned())),
            Some(
                "Which of `cache` and `freq` Windows gives the higher scheduling classes could \
                 not be told (Windows would not say)."
                    .to_owned()
            )
        );
        // A processor without the two has no line about them.
        assert_eq!(line(Ok(None)), None);
        let plain = Found {
            standing: Standing {
                classes: Ok(None),
                parked: Ok(None),
            },
            ..found()
        };
        assert!(!report(&plain).text.contains("scheduling"));
    }

    #[test]
    fn what_is_found_of_parking_is_said_line_by_line() {
        let unknown = Found {
            game_mode: Err("error 5".to_owned()),
            optimizer: Err("error 5".to_owned()),
            ..found()
        };
        assert_eq!(
            parking(&unknown),
            format!(
                "Whether Game Mode is on could not be told (error 5).\n\
                 Whether AMD 3D V-Cache Performance Optimizer is running could not be told \
                 (error 5).\n\
                 {}\n\
                 Windows gave the CPUs of `freq` the higher scheduling classes when it was \
                 asked: 8-14, against 0-7 for `cache`. {MEANING}\n\
                 No CPUs were parked when Windows was asked.\n",
                power_line()
            )
        );

        let parked = |parked| Standing {
            classes: Ok(None),
            parked,
        };
        assert_eq!(
            parking(&Found {
                standing: parked(Ok(Some("16-31".to_owned()))),
                ..with(GameMode::Unset, Optimizer::Absent)
            }),
            format!(
                "Game Mode has no setting of its own for the account this runs as, and Windows \
                 has it on by default.\n\
                 AMD 3D V-Cache Performance Optimizer is not installed.\n\
                 {}\n\
                 CPUs 16-31 were parked when Windows was asked: it keeps work off them while it \
                 can.\n",
                power_line()
            )
        );
        assert_eq!(
            parking(&Found {
                standing: parked(Err("Windows would not say".to_owned())),
                ..with(GameMode::On, Optimizer::Stopped)
            }),
            format!(
                "Game Mode is on for the account this runs as.\n\
                 AMD 3D V-Cache Performance Optimizer is installed, and not running.\n\
                 {}\n\
                 Which CPUs are parked could not be told (Windows would not say).\n",
                power_line()
            )
        );
    }

    #[test]
    fn game_mode_matters_only_where_its_power_profile_allows_parking() {
        let games = |found: &Found| {
            let notes = parked_cores(found);
            assert!(notes.len() <= 1, "{notes:?}");
            notes.first().is_some_and(|note| note.starts_with(GAMES))
        };
        assert!(games(&with(GameMode::On, Optimizer::Running)));
        // Never switched off is on.
        assert!(games(&with(GameMode::Unset, Optimizer::Running)));
        // Off, the profile is not Game Mode's to put in force. What was
        // read of it is still in the report.
        let off = with(GameMode::Off, Optimizer::Running);
        assert!(!games(&off));
        assert!(parking(&off).contains(&power_line()));

        // A profile that keeps every CPU unparked, or one of which no
        // value was found, gives nothing to say, whatever AMD's service
        // does: its running is not what parks.
        for game_mode in [None, Some(100)] {
            for optimizer in [Optimizer::Running, Optimizer::Stopped, Optimizer::Absent] {
                let found = Found {
                    power: on_ac(alone(plan(100, game_mode))),
                    ..with(GameMode::Unset, optimizer)
                };
                assert_eq!(
                    advice(&found),
                    (vec![], vec![]),
                    "{game_mode:?} {optimizer:?}"
                );
            }
        }
        // One percent short of all is short of all.
        let nearly = Found {
            power: on_ac(alone(plan(100, Some(99)))),
            ..with(GameMode::On, Optimizer::Running)
        };
        assert!(games(&nearly));

        // What is not known is not advised about, and is said not to be
        // known.
        let untold = Found {
            game_mode: Err("error 5".to_owned()),
            ..found()
        };
        assert!(!games(&untold));
        assert!(
            parking(&untold).starts_with("Whether Game Mode is on could not be told (error 5).\n")
        );
        // Nor is anything said of a processor corelane places nothing on.
        let unread = Found {
            processor: Err("Windows would not say".to_owned()),
            ..with(GameMode::On, Optimizer::Running)
        };
        assert!(!games(&unread));
    }

    #[test]
    fn amds_service_is_said_for_what_was_read_of_it_and_no_more() {
        const BY_CLASS: &str = "which cores stay unparked may then go by the scheduling classes \
                                in force at the time";
        let note = |optimizer, classes| {
            let found = Found {
                standing: Standing {
                    classes,
                    parked: Ok(None),
                },
                ..with(GameMode::On, optimizer)
            };
            let mut notes = parked_cores(&found);
            assert_eq!(notes.len(), 1);
            notes.remove(0)
        };
        let freq_first = || Ok(Some((span(0, 7), span(8, 14))));
        let cache_first = || Ok(Some((span(8, 14), span(0, 7))));

        // Running: what it may ask for, and what may follow. Neither that
        // it asked nor which cores are parked was watched, so neither is
        // said to be so, whatever the classes are just now.
        for classes in [freq_first(), cache_first()] {
            assert_eq!(
                note(Optimizer::Running, classes),
                format!(
                    "{GAMES} AMD 3D V-Cache Performance Optimizer is running. It may ask for \
                     the cores of `cache` to rank first for a game, and the cores that are \
                     parked may then be those of `freq`. {PLACED}"
                )
            );
        }

        // Not running, or not there: only that, and what may then decide,
        // with how it stood where that is known.
        assert_eq!(
            note(Optimizer::Stopped, freq_first()),
            format!(
                "{GAMES} AMD 3D V-Cache Performance Optimizer is not running: {BY_CLASS}, and \
                 when Windows was asked the CPUs of `freq` had the higher ones. {PLACED}"
            )
        );
        assert_eq!(
            note(Optimizer::Absent, cache_first()),
            format!(
                "{GAMES} AMD 3D V-Cache Performance Optimizer is not installed: {BY_CLASS}, \
                 and when Windows was asked the CPUs of `cache` had the higher ones. {PLACED}"
            )
        );
        assert_eq!(
            note(Optimizer::Stopped, Ok(Some((span(0, 9), span(8, 14))))),
            format!(
                "{GAMES} AMD 3D V-Cache Performance Optimizer is not running: {BY_CLASS}, and \
                 when Windows was asked neither `cache` nor `freq` had the higher ones \
                 throughout. {PLACED}"
            )
        );
        assert_eq!(
            note(Optimizer::Stopped, Err("Windows would not say".to_owned())),
            format!(
                "{GAMES} AMD 3D V-Cache Performance Optimizer is not running: {BY_CLASS}. {PLACED}"
            )
        );

        // Nothing here is said to be so that was only read in code, or
        // not looked for at all.
        for optimizer in [Optimizer::Running, Optimizer::Stopped, Optimizer::Absent] {
            for classes in [freq_first(), cache_first()] {
                let said = note(optimizer, classes);
                for claim in ["will", "intends", "are parked while", "nothing was found"] {
                    assert!(!said.contains(claim), "{claim}: {said}");
                }
            }
        }
    }

    #[test]
    fn parking_under_game_mode_is_said_without_the_halves_where_they_do_not_count() {
        let plainly = format!("{GAMES} {PLACED}");
        // A processor whose cores all have the same cache, with AMD's
        // service on it or not.
        for optimizer in [
            Ok(Optimizer::Running),
            Ok(Optimizer::Stopped),
            Ok(Optimizer::Absent),
            Err("error 5".to_owned()),
        ] {
            let found = Found {
                processor: Ok(Processor {
                    name: "Plain".to_owned(),
                    cache: None,
                    hybrid: None,
                }),
                optimizer,
                standing: Standing {
                    classes: Ok(None),
                    parked: Ok(None),
                },
                ..with(GameMode::On, Optimizer::Absent)
            };
            assert_eq!(parked_cores(&found), [plainly.as_str()]);
        }
        // A service that could not be asked about: what holds whether it
        // runs or not.
        let unasked = Found {
            optimizer: Err("error 5".to_owned()),
            ..with(GameMode::On, Optimizer::Absent)
        };
        assert_eq!(parked_cores(&unasked), [plainly.as_str()]);
    }

    #[test]
    fn game_mode_is_only_said_to_be_worth_switching_off_where_that_ends_the_parking() {
        const HINT: &str = "You can turn Game Mode off in Settings, under Gaming.";
        let games = |found: &Found| {
            let notes = parked_cores(found);
            let note = notes.iter().find(|note| note.starts_with(GAMES));
            note.expect("the profile allows core parking").clone()
        };
        let on = |power| Found {
            power,
            ..with(GameMode::On, Optimizer::Running)
        };

        // The plan parks nothing, so without the profile nothing is.
        assert!(games(&on(on_ac(alone(plan(100, Some(50)))))).ends_with(HINT));

        // The plan allows more parking than the profile does: switching
        // Game Mode off would not end it, and is not suggested.
        let more = games(&on(on_ac(alone(plan(10, Some(50))))));
        assert!(!more.contains(HINT), "{more}");
        // Nor where what the plan says is not known,
        let unread = Shares {
            own: Err(NotRead::Os(5)),
            game_mode: Ok(Some(50)),
        };
        let unknown = games(&on(on_ac(alone(unread))));
        assert!(!unknown.contains(HINT), "{unknown}");
        // or where a plan that may be laid over it allows parking,
        let laid_over = Reading {
            plan: plan(100, Some(50)),
            overlay: Ok(Some(plan(10, Some(50)))),
        };
        let either = games(&on(on_ac(laid_over)));
        assert!(!either.contains(HINT), "{either}");
        // or on a processor with cores the setting read may not be for.
        let two_classes = Found {
            processor: Ok(hybrid()),
            standing: Standing {
                classes: Ok(None),
                parked: Ok(None),
            },
            ..on(on_ac(alone(plan(100, Some(50)))))
        };
        let scoped = games(&two_classes);
        assert!(!scoped.contains(HINT), "{scoped}");
    }

    #[test]
    fn a_plan_that_allows_parking_is_said_for_what_it_says_and_no_more() {
        const RAISED: &str = " While Windows' power profile named GameMode is in force it puts \
                              100% in its place, which switches core parking off.";
        let game_modes = [
            Ok(GameMode::On),
            Ok(GameMode::Unset),
            Ok(GameMode::Off),
            Err("error 5".to_owned()),
        ];
        let services = [
            Ok(Optimizer::Running),
            Ok(Optimizer::Stopped),
            Ok(Optimizer::Absent),
            Err("error 5".to_owned()),
        ];
        // What the plan's note says of the profile: nothing where no
        // value was found for it or where it allows parking as well, and
        // that it ends the parking where it is read to.
        for (profile, of_profile) in [(None, ""), (Some(50), ""), (Some(100), RAISED)] {
            for game_mode in &game_modes {
                for optimizer in &services {
                    let found = Found {
                        game_mode: game_mode.clone(),
                        optimizer: optimizer.clone(),
                        power: on_ac(alone(plan(10, profile))),
                        ..found()
                    };
                    let case = format!("{profile:?} {game_mode:?} {optimizer:?}");
                    let notes = parked_cores(&found);
                    assert_eq!(
                        notes[0],
                        format!("{PLAN_NOTE}{of_profile} {SETTING}"),
                        "{case}"
                    );
                    // What goes with Game Mode is said only of a profile
                    // that allows parking, with Game Mode on.
                    let on = matches!(game_mode, Ok(GameMode::On | GameMode::Unset));
                    let games = profile == Some(50) && on;
                    assert_eq!(notes.len(), 1 + usize::from(games), "{case}");
                    assert_eq!(
                        notes.last().is_some_and(|note| note.starts_with(GAMES)),
                        games,
                        "{case}"
                    );
                    // The report does not say one thing in a line and
                    // another in a note.
                    let said = report(&found);
                    assert_eq!(said.problems, 0, "{case}");
                    assert!(!said.text.contains("on or not"), "{case}");
                    assert_eq!(
                        said.text
                            .contains("which switches core parking off while that"),
                        profile == Some(100),
                        "{case}"
                    );
                    assert_eq!(said.text.contains(RAISED), profile == Some(100), "{case}");
                }
            }
        }

        // A plan that keeps every CPU unparked has no such note.
        let all = Found {
            power: on_ac(alone(plan(100, Some(100)))),
            ..with(GameMode::On, Optimizer::Running)
        };
        assert_eq!(parked_cores(&all), NONE);
    }

    /// A logical processor that is a core of its own, with an L3 cache of
    /// `size_kib` in `domain`.
    fn cpu(index: u8, domain: u16, size_kib: u32) -> LogicalProcessor {
        LogicalProcessor {
            id: CpuSetId(256 + u32::from(index)),
            group: 0,
            index,
            core: index,
            efficiency_class: 0,
            l3: Some(L3Cache { domain, size_kib }),
        }
    }

    fn state(index: u8, parked: bool, scheduling_class: u8) -> CpuSetState {
        CpuSetState {
            id: CpuSetId(256 + u32::from(index)),
            parked,
            scheduling_class,
        }
    }

    /// Two CPUs with more cache, then three with less.
    fn halves() -> Topology {
        let more = [cpu(0, 0, 98_304), cpu(1, 0, 98_304)];
        let less = [cpu(2, 1, 32_768), cpu(3, 1, 32_768), cpu(4, 1, 32_768)];
        Topology::new("A Processor", [more.as_slice(), less.as_slice()].concat()).unwrap()
    }

    #[test]
    fn how_the_cpus_stood_is_told_from_one_answer() {
        let halves = halves();
        // In no particular order.
        let states = [
            state(3, true, 12),
            state(0, false, 2),
            state(4, true, 10),
            state(2, true, 9),
            state(1, false, 5),
        ];
        let standing = Standing::of(Some(&halves), Ok(&states));
        assert_eq!(standing.classes, Ok(Some((span(2, 5), span(9, 12)))));
        assert_eq!(standing.parked, Ok(Some("2-4".to_owned())));

        let awake = states.map(|state| CpuSetState {
            parked: false,
            ..state
        });
        assert_eq!(Standing::of(Some(&halves), Ok(&awake)).parked, Ok(None));

        // The same lowest and highest class is the same range, and is
        // said to be no more than that: here the classes in between
        // differ.
        let ranges = [
            state(0, false, 0),
            state(1, false, 7),
            state(2, false, 0),
            state(3, false, 3),
            state(4, false, 7),
        ];
        let standing = Standing::of(Some(&halves), Ok(&ranges));
        assert_eq!(standing.classes, Ok(Some((span(0, 7), span(0, 7)))));
        let said = scheduling(&Found {
            standing,
            ..found()
        });
        assert_eq!(
            said,
            Some(format!(
                "Windows gave the CPUs of `cache` and of `freq` the same range of scheduling \
                 classes when it was asked: 0-7. {MEANING}"
            ))
        );

        // A processor whose cores all have the same cache has no two
        // groups to compare, and its parked CPUs are told all the same.
        let uniform =
            Topology::new("A Processor", vec![cpu(0, 0, 32_768), cpu(1, 0, 32_768)]).unwrap();
        let standing = Standing::of(Some(&uniform), Ok(&[state(1, true, 4), state(0, false, 4)]));
        assert_eq!(standing.classes, Ok(None));
        assert_eq!(standing.parked, Ok(Some("1".to_owned())));

        // What Windows would not say is not known of either, with why.
        let standing = Standing::of(Some(&halves), Err("Windows would not say"));
        assert_eq!(standing.classes, Err("Windows would not say".to_owned()));
        assert_eq!(standing.parked, Err("Windows would not say".to_owned()));

        // Of a processor that could not be read, that is what is said.
        let standing = Standing::of(None, Ok(&states));
        assert_eq!(standing.classes, Ok(None));
        assert_eq!(
            standing.parked,
            Err("the processor could not be read".to_owned())
        );
    }

    #[test]
    fn an_answer_about_other_cpus_than_the_processor_has_is_not_used() {
        const OTHER: &str = "Windows did not describe the same CPUs as when the processor was read";
        let halves = halves();
        let all = [
            state(0, false, 2),
            state(1, false, 5),
            state(2, true, 9),
            state(3, true, 12),
            state(4, true, 10),
        ];
        let one_short = all[..4].to_vec();
        let one_more = [all.as_slice(), &[state(9, true, 0)]].concat();
        let one_twice = [&all[..4], &[state(3, true, 12)]].concat();
        let one_other = [&all[..4], &[state(9, true, 10)]].concat();
        // A part of an answer is not passed off as all of it, whichever
        // way the two differ: not for the classes, and not for which CPUs
        // are parked.
        for (wrong, how) in [
            (one_short, "a CPU is missing"),
            (one_more, "a CPU the processor does not have"),
            (one_twice, "a CPU twice and another not at all"),
            (one_other, "another CPU in the place of one"),
            (Vec::new(), "no CPU at all"),
        ] {
            let standing = Standing::of(Some(&halves), Ok(&wrong));
            assert_eq!(standing.classes, Err(OTHER.to_owned()), "{how}");
            assert_eq!(standing.parked, Err(OTHER.to_owned()), "{how}");
        }

        // A processor without the two groups has no classes to refuse.
        // Parked CPUs it does not have are not taken for none parked.
        let uniform =
            Topology::new("A Processor", vec![cpu(0, 0, 32_768), cpu(1, 0, 32_768)]).unwrap();
        let standing = Standing::of(Some(&uniform), Ok(&all[2..]));
        assert_eq!(standing.classes, Ok(None));
        assert_eq!(standing.parked, Err(OTHER.to_owned()));
    }

    #[test]
    fn what_is_left_on_record_needs_someone_to_put_it_back() {
        let with = |seen: Seen| Found { seen, ..found() };
        let left = |found: &Found| problems(found).iter().any(|item| item.contains("reset"));

        // A corelane that runs puts back what it changed when it stops.
        assert!(!left(&found()));
        let terminal = with(Seen {
            trays: Vec::new(),
            terminals: vec![4242],
            ..found().seen
        });
        assert!(!left(&terminal));

        let nobody = with(Seen {
            trays: Vec::new(),
            ..found().seen
        });
        assert_eq!(
            problems(&nobody),
            [
                "1 setting is on record as changed and not put back, and no corelane was seen \
              running that would put it back: `corelane reset` does, from an elevated \
              terminal."
            ]
        );
        let several = with(Seen {
            trays: Vec::new(),
            on_record: Some(Ok(vec!["a".to_owned(), "b".to_owned()])),
            ..found().seen
        });
        assert_eq!(
            problems(&several),
            [
                "2 settings are on record as changed and not put back, and no corelane was seen \
              running that would put them back: `corelane reset` does, from an elevated \
              terminal."
            ]
        );
        assert!(record(&several.seen).contains(": 2 settings, which"));

        // Whether one runs is not known: nothing is said about it.
        let unlisted = with(Seen {
            trays: Vec::new(),
            unlisted: Some("access is denied".to_owned()),
            ..found().seen
        });
        assert!(!left(&unlisted));
        // Nothing on record, nothing to put back.
        let clean = with(Seen {
            trays: Vec::new(),
            on_record: Some(Ok(Vec::new())),
            ..found().seen
        });
        assert_eq!(advice(&clean), (vec![], vec![]));
        assert_eq!(
            record(&clean.seen),
            "Nothing is on record as changed by corelane and not put back."
        );

        // Not looked at, and not read.
        let ordinary = with(Seen {
            elevated: false,
            trays: Vec::new(),
            on_record: None,
            ..found().seen
        });
        assert_eq!(problems(&ordinary), Vec::<String>::new());
        assert_eq!(
            record(&ordinary.seen),
            "What corelane has on record as changed and not put back can only be told from an \
             elevated terminal."
        );
    }

    #[test]
    fn a_record_that_was_not_read_is_not_one_that_is_wrong() {
        let with = |seen: Seen| Found { seen, ..found() };

        // Not read is not known, whether a corelane runs or not: it is
        // said, and is nothing to put right.
        for trays in [found().seen.trays, Vec::new()] {
            let unread = with(Seen {
                trays,
                on_record: Some(Err(Unread::Unknown(
                    "corelane's files were removed while they were being read".to_owned(),
                ))),
                ..found().seen
            });
            assert_eq!(advice(&unread), (vec![], vec![]));
            assert_eq!(report(&unread).problems, 0);
            assert_eq!(
                record(&unread.seen),
                "What corelane has on record as changed and not put back could not be read: \
                 corelane's files were removed while they were being read"
            );
        }

        // What was read and is wrong is.
        let damaged = with(Seen {
            on_record: Some(Err(Unread::Damaged(
                "the record makes no sense (line 3)".to_owned(),
            ))),
            ..found().seen
        });
        assert_eq!(
            problems(&damaged),
            [
                "What corelane has on record makes no sense, so nothing can be put back from it. \
                 The next corelane to start, or `corelane reset`, sets the record aside as \
                 `journal.damaged` and says so."
            ]
        );
        let refused = with(Seen {
            on_record: Some(Err(Unread::Refused(
                "it belongs to someone else".to_owned(),
                Remedy::Delete,
            ))),
            ..found().seen
        });
        assert_eq!(
            problems(&refused),
            [
                "corelane does not use a data directory that is not protected the way it leaves \
                 one, and does not start while that is in its place: deleting it from an \
                 elevated terminal lets corelane make a new one."
            ]
        );
        assert_eq!(report(&refused).problems, 1);

        // One file of the directory that others can change is enough,
        // whichever it is: a corelane that starts refuses the directory
        // for it. `corelane reset` does too, so it is not what to do.
        let exposed = || {
            Unread::Refused(
                "log.txt is not out of the reach of others: its list".to_owned(),
                Remedy::Delete,
            )
        };
        let log = with(Seen {
            trays: Vec::new(),
            lately: Err(exposed()),
            ..found().seen
        });
        assert_eq!(problems(&log), problems(&refused));
        let said = report(&log);
        assert_eq!(said.problems, 1);
        assert!(said.text.contains(
            "\nIts log could not be read: log.txt is not out of the reach of others: its list\n"
        ));
        assert!(!said.text.contains("corelane reset"));
        // A log that was only not read is said, and no more.
        let unread = with(Seen {
            lately: Err(Unread::Unknown("it is in use".to_owned())),
            ..found().seen
        });
        assert_eq!(advice(&unread), (vec![], vec![]));
        assert!(
            report(&unread)
                .text
                .contains("\nIts log could not be read: it is in use\n")
        );
    }

    #[test]
    fn a_data_directory_others_can_only_read_is_not_for_deleting() {
        let with = |seen: Seen| Found { seen, ..found() };
        let changed = || {
            Unread::Refused(
                "journal is not out of the reach of others: its list".to_owned(),
                Remedy::Delete,
            )
        };
        let for_deleting = problems(&with(Seen {
            on_record: Some(Err(changed())),
            ..found().seen
        }));
        assert_eq!(for_deleting.len(), 1);
        assert!(for_deleting[0].contains("deleting it from an elevated terminal"));

        // What others can read and were never able to change is refused
        // as well, and is not for deleting: that would cost the log and
        // the record for nothing.
        let read = || {
            Unread::Refused(
                "log.txt is not out of the reach of others: they can read it".to_owned(),
                Remedy::TakeEntryAway(PathBuf::from(r"C:\ProgramData\corelane")),
            )
        };
        let only_read = with(Seen {
            lately: Err(read()),
            ..found().seen
        });
        assert_eq!(
            problems(&only_read),
            [
                "corelane does not use a data directory that someone other than Administrators \
                 and SYSTEM can read, and does not start while that is so. Nothing in it needs \
                 deleting: from an elevated terminal, `icacls \"C:\\ProgramData\\corelane\"` \
                 shows who the entry is for, and `icacls \"C:\\ProgramData\\corelane\" \
                 /remove:g <who> /T` takes it away, from the files in it too."
            ]
        );
        assert_eq!(report(&only_read).problems, 1);
        // One thing others were able to change, and none of it can be
        // trusted, whatever else they can only read.
        let both = with(Seen {
            on_record: Some(Err(changed())),
            lately: Err(read()),
            ..found().seen
        });
        assert_eq!(problems(&both), for_deleting);
        let both = with(Seen {
            on_record: Some(Err(read())),
            lately: Err(changed()),
            ..found().seen
        });
        assert_eq!(problems(&both), for_deleting);
    }

    #[test]
    fn a_record_that_was_set_aside_is_for_a_person_to_settle() {
        let with = |seen: Seen| Found { seen, ..found() };
        let file = || Some(PathBuf::from(r"C:\ProgramData\corelane\journal.damaged"));
        let settle = "An earlier record of corelane's changes could not be read and was set \
                      aside as C:\\ProgramData\\corelane\\journal.damaged, so there is no telling \
                      what is left to put back. For as long as that file is there, `corelane \
                      reset` says so and `corelane uninstall` keeps corelane's files. Whatever \
                      that record listed stays as corelane left it until those programs are \
                      restarted. Once they have been, for instance after Windows was restarted, \
                      delete that file: corelane does not delete it by itself.";

        // The record that took its place lists nothing, which is not
        // taken for nothing being left.
        let set_aside = with(Seen {
            on_record: Some(Ok(Vec::new())),
            set_aside: file(),
            ..found().seen
        });
        assert_eq!(problems(&set_aside), [settle]);
        assert_eq!(
            record(&set_aside.seen),
            "What corelane has on record as changed and not put back is not known: an earlier \
             record could not be read and was set aside."
        );
        let said = report(&set_aside);
        assert_eq!(said.problems, 1);
        assert!(!said.text.contains("Nothing is on record"));
        assert!(!said.text.contains("Nothing was found that needs doing"));

        // What a corelane that runs has changed since is on record, and
        // is not all there may be.
        let at_work = with(Seen {
            set_aside: file(),
            ..found().seen
        });
        assert_eq!(problems(&at_work), [settle]);
        assert_eq!(
            record(&at_work.seen),
            "On record as changed by corelane and not put back: 1 setting, which `corelane \
             status` lists. That may not be all: an earlier record could not be read and was \
             set aside."
        );
        // With nobody running, what is on record wants putting back as
        // well.
        let nobody = with(Seen {
            trays: Vec::new(),
            set_aside: file(),
            ..found().seen
        });
        let both = problems(&nobody);
        assert_eq!(both.len(), 2);
        assert_eq!(both[0], settle);
        assert!(both[1].contains("`corelane reset` does"), "{}", both[1]);

        // Without one, nothing of this is said.
        assert!(!report(&found()).text.contains("set aside"));
    }

    #[test]
    fn a_configuration_corelane_cannot_start_with_needs_putting_right() {
        let with = |configuration| Found {
            seen: Seen {
                configuration,
                ..found().seen
            },
            ..found()
        };
        // The file corelane takes when it is given none. A corelane that
        // runs may have been given one: nothing is said about what it
        // places.
        let missing = "There is no configuration where corelane looks for one when it is not \
                       given a file: `corelane init` creates one there to start from. What a \
                       corelane that is running was started with is not known here.";
        assert_eq!(
            advice(&with(Configured::Missing("config.toml".to_owned()))),
            (vec![], vec![missing.to_owned()])
        );
        let in_a_terminal = Found {
            seen: Seen {
                trays: Vec::new(),
                terminals: vec![4242],
                configuration: Configured::Missing("config.toml".to_owned()),
                ..found().seen
            },
            ..found()
        };
        assert_eq!(advice(&in_a_terminal), (vec![], vec![missing.to_owned()]));
        assert!(!report(&in_a_terminal).text.contains("nothing to place"));
        for unread in [
            Configured::Nowhere(5),
            Configured::Unreadable("config.toml could not be read".to_owned()),
        ] {
            assert_eq!(
                advice(&with(unread)),
                (
                    vec![
                        "The configuration where corelane looks for one could not be read, \
                         and corelane does not start with one it cannot read."
                            .to_owned()
                    ],
                    vec![]
                )
            );
        }

        let inactive = |lines: &[usize]| {
            notes(&Found {
                inactive: lines.to_vec(),
                ..found()
            })
        };
        assert_eq!(
            inactive(&[12]),
            [
                "Line 12 of the configuration names only cores this processor does not have, so \
              nothing is done about it: `corelane validate` shows why."
            ]
        );
        assert_eq!(
            inactive(&[12, 20, 31]),
            [
                "Lines 12, 20 and 31 of the configuration name only cores this processor does \
              not have, so nothing is done about them: `corelane validate` shows why."
            ]
        );
    }

    #[test]
    fn an_installation_that_is_half_there_is_worth_knowing() {
        let half = |programs, task| {
            let found = Found {
                seen: Seen {
                    programs,
                    task,
                    ..found().seen
                },
                ..found()
            };
            notes(&found).iter().any(|note| note.contains("Only part"))
        };
        assert!(half(Some(Programs::Part), Some(true)));
        assert!(half(Some(Programs::Part), None));
        assert!(half(Some(Programs::All), Some(false)));
        assert!(half(Some(Programs::Missing), Some(true)));
        // All of it, none of it, and what is not known.
        assert!(!half(Some(Programs::All), Some(true)));
        assert!(!half(Some(Programs::Missing), Some(false)));
        assert!(!half(Some(Programs::All), None));
        assert!(!half(Some(Programs::Missing), None));
        assert!(!half(None, Some(true)));
        assert!(!half(None, Some(false)));
    }

    #[test]
    fn what_others_wrote_cannot_take_over_the_terminal() {
        let found = Found {
            processor: Ok(Processor {
                name: "A\u{1b}[2JProcessor".to_owned(),
                cache: None,
                hybrid: None,
            }),
            ..found()
        };
        let text = report(&found).text;
        assert!(!text.chars().any(|c| c.is_control() && c != '\n'));
        assert!(text.contains("A\u{fffd}[2JProcessor"));
    }

    #[test]
    fn nor_can_what_acts_without_being_a_control_character() {
        // A separator of lines and a direction for the text that follows.
        let separated = Found {
            seen: Seen {
                trays: vec!["C:\\x\u{2028}y\u{202e}z\\corelane-tray.exe".to_owned()],
                ..found().seen
            },
            ..found()
        };
        let text = report(&separated).text;
        assert!(text.contains("(C:\\x\u{fffd}y\u{fffd}z\\corelane-tray.exe).\n"));
    }
}
