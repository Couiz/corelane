//! Deciding what every process gets, and seeing that it gets it.
//!
//! The engine is told when a process starts and when one exits, and keeps
//! the three promises a configuration makes:
//!
//! - **A rule places the programs it matches.** The first rule that matches
//!   a program decides, as soon as the program starts. A program is matched
//!   by the path of its executable. One of the few processes that have no
//!   executable file is matched by the name Windows knows it by, and so by
//!   `name` rules only (see [`Image`]).
//! - **A game brings along what it starts.** A process started by one that
//!   a `main = true` rule placed is placed the same way, unless a rule of
//!   its own says otherwise. A launcher that starts the real executable and
//!   a game that starts helpers are both covered by one rule.
//! - **Everything else makes room.** With a `[background]` table, programs
//!   no rule matched are moved to its cores, all the time or only while a
//!   game is running, and get back what they had when the last game is
//!   gone. Which cores those are can depend on the games that run, since
//!   `free` is what they leave. Programs that Windows, games or graphics drivers depend on are
//!   left alone, and so is every process that has no executable file (see
//!   [`Skip`]).
//!
//! What the code calls a game is any main program: whatever a rule with
//! `main = true` is for, be it a game, a renderer or a video editor.
//!
//! The engine does not look at the operating system. What it knows about a
//! process comes in as [`Facts`], what it does goes through an [`Applier`],
//! and what it did comes back as [`Notice`]s for whoever keeps the log.
//! That is what lets every decision here be tested without a process in
//! sight.
//!
//! What it cannot know limits the second promise. A process is taken for a
//! game's because of who started it, so a game counts as running until the
//! last process it started is gone, even one that stays behind after the
//! game itself has closed. And a process is only a game's if the game is
//! still there once the engine has heard of both: one whose parent has
//! exited by then, when the engine starts or because a launcher was gone
//! within a moment of starting it, has nobody to be the child of, and
//! needs a rule of its own. What was shown once holds: the engine
//! remembers which game a process belongs to for as long as the process
//! runs, through a pause and a change of configuration.
//!
//! A rule that lowers the priority of a program lowers more than it says.
//! Windows starts a process in the priority class of the process that
//! starts it when that class is below normal, so everything the program
//! starts from then on begins there too. The engine has such a process put
//! on record as changed by corelane, with the class it would have started
//! in to go back to. From there the promises above decide: a process
//! nothing asks to have that priority gets the other back at once, and one
//! whose own rule asks for it keeps it until everything is put back. This
//! is only done for a process that is shown to have the priority from
//! corelane's change and from nothing else; [`Engine`] says what that
//! takes, and which processes it leaves at the low priority.
//!
//! Reports of starts and exits can be late, incomplete or missing, and ids
//! are handed on from one process to the next. The engine is built not to
//! take one process for another over that: see [`Engine`] for what it
//! takes as proof, and [`Engine::sync`] for how it finds its way again.

use std::collections::{BTreeMap, BTreeSet};

use crate::apply::{Applied, Applier, ApplyError, Release, Released};
use crate::config::{Config, Matcher, PatternError, Placement, Priority, When};
use crate::journal::{Change, JournalError};
use crate::process::{CpuSetIds, Image, ProcessError, ProcessKey, Processes, Property, Value};
use crate::topology::{Group, GroupExpr, Taken, Topology};

/// File names of programs `[background]` never moves, whatever folder they
/// are in. A rule that names one of them still applies to it.
const LEFT_ALONE: &[&str] = &[
    // Anti-cheat: a game may refuse to run when these are interfered with.
    "EasyAntiCheat*.exe",
    "BEService*.exe",
    "EAAntiCheat*.exe",
    "FACEIT*.exe",
    "vgc.exe",
    "vgtray.exe",
    // Game launchers and their helpers, which games talk to while they run.
    "steam.exe",
    "steamservice.exe",
    "steamwebhelper.exe",
    "GameOverlayUI*.exe",
    "EpicGamesLauncher.exe",
    "EpicWebHelper.exe",
    "EADesktop.exe",
    "EABackgroundService.exe",
    "Origin.exe",
    "GalaxyClient*.exe",
    "Battle.net*.exe",
    "upc.exe",
    "UbisoftConnect.exe",
    "RiotClient*.exe",
    "XboxPcApp*.exe",
    "GamingServices*.exe",
    // Companions of graphics drivers and overlays, which draw into games.
    "nvcontainer.exe",
    "NVDisplay.Container.exe",
    "NVIDIA *.exe",
    "nvsphelper*.exe",
    "RadeonSoftware.exe",
    "AMDRS*.exe",
    "amdow.exe",
    "GameBar*.exe",
    "RTSS*.exe",
    "MSIAfterburner.exe",
    // Drivers of pen tablets: a pen must not lag because the rest is busy.
    "Wacom_Tablet*.exe",
    "Wacom_TouchUser.exe",
    "WacomHost.exe",
    "WTabletService*.exe",
    "HuionTablet*.exe",
    "Huion Tablet*.exe",
    "PenTablet.exe",
];

/// What the engine has to know about where it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    /// The id of the process the engine runs in, which it never touches.
    pub pid: u32,
    /// The session that process is in: the desktop of whoever started it.
    pub session: u32,
    /// The Windows directory in full, such as `C:\Windows`.
    pub windows: String,
}

/// A configuration made ready for one machine: what every rule comes to on
/// its processor, and which programs `[background]` leaves alone.
#[derive(Debug, Clone)]
pub struct Setup {
    config: Config,
    /// What each rule gives the processes it places, in the order of
    /// [`Config::rules`]. Nothing, for a rule that does nothing here.
    rules: Vec<Vec<Value>>,
    /// The cores a game by each rule has, in the same order.
    taken: Vec<Taken>,
    topology: Topology,
    /// Everything in the Windows directory.
    system: Matcher,
    /// The programs of [`LEFT_ALONE`].
    listed: Vec<Matcher>,
    host: Host,
}

impl Setup {
    /// Works out what `config` means on `topology` for an engine that runs
    /// on `host`.
    ///
    /// A rule none of whose groups exists on the processor does nothing at
    /// all, its priority included. A rule for `all` cores without a
    /// modifier leaves the cores of its programs alone and gives only its
    /// priority, if it has one.
    ///
    /// # Errors
    ///
    /// Returns a [`PatternError`] when `host.windows` is not a full path.
    pub fn new(config: Config, topology: &Topology, host: Host) -> Result<Self, PatternError> {
        let plan = config.resolve(topology);
        let rules = config
            .rules()
            .iter()
            .zip(&plan.rules)
            .map(|(rule, placement)| values(placement, rule.priority))
            .collect();
        let taken = plan.rules.iter().map(|p| p.takes(topology)).collect();
        let windows = host.windows.trim_end_matches(['\\', '/']);
        let system = Matcher::path(&format!("{windows}/**"))?;
        let listed = LEFT_ALONE
            .iter()
            .map(|name| Matcher::name(name))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            config,
            rules,
            taken,
            topology: topology.clone(),
            system,
            listed,
            host,
        })
    }

    /// The configuration this was made from.
    #[must_use]
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The CPU Sets `[background]` gives while games by these rules are
    /// running. None if it does not apply then, or does nothing here.
    fn room(&self, games: &BTreeSet<usize>) -> Option<Value> {
        let background = self.config.background()?;
        if background.when == When::MainRunning && games.is_empty() {
            return None;
        }
        let mut taken = Taken::default();
        for game in games {
            taken.add(self.taken.get(*game)?);
        }
        let placement = Placement::beside(&background.cores, &self.topology, &taken);
        let all = self.topology.processors().len();
        match &placement {
            // Everything is free, which is no restriction.
            Placement::Cores { group, selection }
                if group.group == Group::Free && selection.processors().len() == all =>
            {
                None
            }
            _ => cpu_sets(&placement),
        }
    }

    /// Why `[background]` leaves a process alone, if it does.
    ///
    /// Nothing gets past this but a program with an executable file: the
    /// path of that file is what the questions below are asked of, and
    /// there is no way to them without one.
    fn skip(&self, facts: &Facts) -> Option<Skip> {
        let path = match facts.image.as_ref() {
            Some(Image::Path(path)) => path,
            Some(Image::Name(_)) => return Some(Skip::NoFile),
            None => return Some(Skip::Unknown),
        };
        let Some(session) = facts.session else {
            return Some(Skip::Unknown);
        };
        if session != self.host.session {
            Some(Skip::OtherSession)
        } else if self.system.matches(path) {
            Some(Skip::System)
        } else if self.listed.iter().any(|listed| listed.matches(path)) {
            Some(Skip::Listed)
        } else {
            None
        }
    }
}

/// Whether a group is every processor there is, which is no restriction.
fn is_everything(group: GroupExpr) -> bool {
    group.group == Group::All && !group.no_smt && !group.no_core0
}

/// The CPU Sets a placement stands for, unless it places nothing or
/// restricts nothing.
fn cpu_sets(placement: &Placement<'_>) -> Option<Value> {
    match placement {
        Placement::Cores { group, selection } if !is_everything(*group) => {
            Some(Value::cpu_sets(selection.ids().into_iter().map(|id| id.0)))
        }
        Placement::Cores { .. } | Placement::Inactive { .. } => None,
    }
}

/// What a rule with this placement and priority gives a process.
fn values(placement: &Placement<'_>, priority: Option<Priority>) -> Vec<Value> {
    if matches!(placement, Placement::Inactive { .. }) {
        return Vec::new();
    }
    cpu_sets(placement)
        .into_iter()
        .chain(priority.map(|priority| Value::Priority(priority.into())))
        .collect()
}

/// A process counted as part of a game or placed on cores by the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// The process, including when it was created.
    pub process: ProcessKey,
    /// What Windows calls the program.
    pub image: Option<Image>,
    /// Its place in the order of creation, when known.
    pub sequence: Option<u64>,
    /// The game it belongs to, including the game itself.
    pub root: Option<Image>,
    /// The CPU Sets asked for by the configuration in force.
    pub target: Option<CpuSetIds>,
}

/// Who is playing and who else has a CPU Set assignment.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Roster {
    /// Games and the processes they brought along, even without a target.
    pub games: Vec<Member>,
    /// Other processes the engine wants on particular cores.
    pub apps: Vec<Member>,
}

/// What the engine is told about a process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The process.
    pub process: ProcessKey,
    /// Its place in the order in which Windows created processes since it
    /// started: a number that only goes up. `None` when Windows would not
    /// say.
    ///
    /// This, and not the creation time, is what tells which of two
    /// processes is the older. Creation times are read from the clock,
    /// and the clock can be set back.
    pub sequence: Option<u64>,
    /// The id of the process that started it, if that is known. Like every
    /// bare id, it may have passed to another process since.
    pub parent: Option<u32>,
    /// What Windows calls the program it runs (see [`Image`]); `None` when
    /// Windows would not say.
    pub image: Option<Image>,
    /// The session it runs in; `None` when Windows would not say.
    pub session: Option<u32>,
}

/// Why `[background]` leaves a process alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// It is the process the engine runs in.
    Own,
    /// What it runs or its session could not be read, so there is no
    /// telling what it is.
    Unknown,
    /// It has no executable file: Windows made it for work of its own, as
    /// it makes the virtual machine of WSL 2 and the process that keeps
    /// the registry. Whatever session it is in, `[background]` does not
    /// move it: only a rule that names it places it, or a game that
    /// started it.
    NoFile,
    /// It runs in another session than the engine: a service, or a program
    /// of another user.
    OtherSession,
    /// Its executable is in the Windows directory.
    System,
    /// It is a program games or graphics drivers depend on: an anti-cheat
    /// service, a game launcher, an overlay.
    Listed,
}

/// What made the engine give a process a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The rule on this line of the configuration matched the program.
    Rule {
        /// The line the rule starts on.
        line: usize,
    },
    /// The process was started by a game that the rule on this line placed.
    Game {
        /// The line the rule starts on.
        line: usize,
    },
    /// The `[background]` table.
    Background,
}

/// What came of asking once more for the configured cores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reassertion {
    /// The process has the requested CPU Sets.
    Verified,
    /// The process is unknown or has no assignment now.
    NoTarget,
    /// The engine could not place the process.
    Failed(ApplyError),
    /// The process did not confirm the requested CPU Sets.
    Differs,
}

/// The answer for one process in a request to place again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reasserted {
    /// The process the request named.
    pub process: ProcessKey,
    /// What came of the request.
    pub outcome: Reassertion,
}

/// Something the engine did, for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// A change left behind by an earlier run was undone before anything
    /// else.
    Recovered(Release),
    /// A process was to get a value.
    Placed {
        /// The process.
        process: ProcessKey,
        /// What Windows calls the program it runs, if that was known.
        image: Option<Image>,
        /// What asked for it.
        source: Source,
        /// The value.
        value: Value,
        /// What came of it.
        outcome: Result<Applied, ApplyError>,
    },
    /// A change was undone.
    Released {
        /// The change and what came of undoing it.
        release: Release,
        /// What Windows calls the program the process runs, if that is
        /// still known.
        image: Option<Image>,
    },
    /// `[background]` began to apply: a game started, or the engine did.
    BackgroundOn,
    /// `[background]` ceased to apply: the last game is gone.
    BackgroundOff,
}

/// What the engine does about a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// The rule at this position placed it.
    Rule(usize),
    /// It was started by a game, and is placed like the rule at this
    /// position places the game.
    GameChild(usize),
    /// No rule is for it, and `[background]` moves it when it applies.
    Background,
    /// It is left alone.
    LeftAlone(Skip),
}

/// What the engine last asked for one property of a process.
///
/// This is only what keeps it from asking twice. Whether a value of the
/// engine's is in place is not kept here: the journal says that.
#[derive(Debug, Default)]
struct Asked {
    /// The value it last asked for.
    value: Option<Value>,
    /// Whether the process would not take that value. It is not asked to
    /// take the same value again.
    refused: bool,
}

/// A process the engine has on record: one it takes to be running, or one
/// that it cannot show to be gone.
#[derive(Debug)]
struct Tracked {
    role: Role,
    /// What Windows calls the program it runs, if that could be read.
    image: Option<Image>,
    session: Option<u32>,
    /// The id of the process that started it.
    parent: Option<u32>,
    /// Its place in the order in which processes were created.
    sequence: Option<u64>,
    /// Whether it was missing from the last list of running processes
    /// while its exit could not be confirmed. Its record is kept, but it
    /// is not taken to be running.
    unaccounted: bool,
    /// What was asked for its CPU Sets and for its priority.
    asked: [Asked; 2],
}

impl Tracked {
    /// What the engine was told about the process that has this record.
    fn facts(&self, process: ProcessKey) -> Facts {
        Facts {
            process,
            sequence: self.sequence,
            parent: self.parent,
            image: self.image.clone(),
            session: self.session,
        }
    }
}

/// A value a process is to get.
struct Request {
    process: ProcessKey,
    value: Value,
    source: Source,
}

/// Whether a journal entry shows `value` to be the one corelane put in
/// place. An entry in the middle of a replacement shows nothing of the
/// kind: the process may have either of two values.
fn settled_on(change: &Change, value: &Value) -> bool {
    change.pending.is_none() && change.applied == *value
}

/// Where the engine keeps what it asked for a property.
fn slot(property: Property) -> usize {
    match property {
        Property::CpuSets => 0,
        Property::Priority => 1,
    }
}

impl Setup {
    /// What a process in this role should have for a property, and what
    /// says so.
    fn wanted<'a>(
        &'a self,
        role: Role,
        property: Property,
        background: Option<&'a Value>,
    ) -> Option<(&'a Value, Source)> {
        match role {
            Role::Rule(index) | Role::GameChild(index) => {
                let line = self.config.rules()[index].line;
                let source = if matches!(role, Role::Rule(_)) {
                    Source::Rule { line }
                } else {
                    Source::Game { line }
                };
                self.rules[index]
                    .iter()
                    .find(|value| value.property() == property)
                    .map(|value| (value, source))
            }
            Role::Background if property == Property::CpuSets => {
                background.map(|cores| (cores, Source::Background))
            }
            Role::Background | Role::LeftAlone(_) => None,
        }
    }

    /// The position of the rule a process in this role is a game by, if it
    /// is one.
    fn game_rule(&self, role: Role) -> Option<usize> {
        match role {
            Role::Rule(index) if self.config.rules()[index].main => Some(index),
            Role::GameChild(index) => Some(index),
            _ => None,
        }
    }

    /// The position of the rule that makes the program `image` a game, if
    /// the rule that decides about it does.
    fn game_rule_for(&self, image: &Image) -> Option<usize> {
        self.config
            .rule_index_for(image)
            .filter(|&index| self.config.rules()[index].main)
    }
}

/// Places processes as a configuration says, and remembers which ones are
/// running to do it.
///
/// Reports of starts and exits can be late, incomplete or missing, and an
/// id passes from one process to the next. The engine therefore acts on
/// proof, not on what a report could be read to mean:
///
/// - **A process is forgotten**, and the record of what it had with it,
///   only when an exit names it exactly, or when the operating system says
///   it is gone.
/// - **Which of two processes came first** is read off the order Windows
///   numbers them in, never off their creation times, which follow a clock
///   that can be set back.
/// - **A process is a game's** only if the game is shown to have been alive
///   when the process started: Windows created it before the process, and
///   says that it is running now. A game that is gone by
///   the time the process is looked at proves nothing, since the engine may
///   know by an id a process that exited unreported; so a launcher that
///   exits the moment it has started the game does not bring the game
///   along. Which of the two the engine hears of first makes no
///   difference: the proof is the same, and it is looked for both times.
/// - **What was shown once holds.** The engine remembers the game a
///   process belongs to by what Windows calls the program of that game
///   (see [`Image`]), not by the rule that placed it, and for as long as
///   the process runs. So the process
///   is still the game's when the game is gone, after a pause, and under
///   another configuration, as long as that one has the same program as a
///   game.
/// - **A process has its priority from corelane's change to its creator**
///   only if all of this holds. The creator is shown to be the creator the
///   way a game is. The journal holds a change of corelane's to the
///   creator's priority, to a class below normal, and the creator has that
///   class. The process has exactly that class too. And the process was
///   created after corelane changed the creator, which is read off the
///   order of creation again: the engine keeps the highest number it had
///   seen when it made the change, and only a process with a higher one
///   qualifies. A program may well start another at a low priority of its
///   own accord, and raising that would be a change nobody asked for; so
///   where any of this cannot be shown the process is left as it is, and
///   it is looked at once, when the engine first hears of it. (Where all
///   of it is shown, a class given on purpose still looks like one taken
///   over: see [`Applier::record_inherited`].) These keep the low priority
///   until they exit:
///   - a process whose creator was gone, or not on record, by then;
///   - one whose place in the order of creation Windows would not give;
///   - one whose creator corelane lowered when this engine was not there
///     to see it, in an earlier run or before placing was paused;
///   - one started by a process that had the low priority only until
///     corelane put it back, in the moment before it did.
/// - **What is in place is what the journal says.** The engine keeps no
///   account of its own of the values it gave. A process is changed when
///   what it should have differs from what the journal holds for it, and a
///   value is asked for once: going over everything again never repeats a
///   request, so a value the user changed is not fought over.
///
/// After an error the engine must not be used any further. Its journal
/// holds everything that was changed, and the next engine starts by
/// undoing it.
#[derive(Debug)]
pub struct Engine<P> {
    setup: Setup,
    applier: Applier<P>,
    known: BTreeMap<ProcessKey, Tracked>,
    /// The process that has each id.
    by_pid: BTreeMap<u32, ProcessKey>,
    /// The game each process was shown to belong to because of who started
    /// it: what Windows calls the program of the process a `main = true`
    /// rule placed, which started it or started what did. That is the path
    /// of an executable, or a name alone where the game is a process
    /// without one; a rule is looked for with it as with any other image.
    ///
    /// This is kept for a process whatever rule is for it, and when
    /// placing is paused, which makes the engine forget everything else
    /// about it. What it comes to is asked of the configuration in force
    /// each time. It is dropped when the process is gone.
    lineage: BTreeMap<ProcessKey, Image>,
    /// The highest place in the order of creation of any process the
    /// engine was told about. Windows had created at least that many
    /// processes by now.
    latest: Option<u64>,
    /// For each process whose priority corelane changed and still has on
    /// record, a place in the order of creation after which everything the
    /// process started was started with that priority: the highest the
    /// engine had seen when it made the change, or the process's own place
    /// where it has the priority from its creator (see
    /// [`Engine::record_inherited`]).
    ///
    /// A process that was created before the change, but that the engine
    /// had not heard of yet, has a higher place than that as well. It is
    /// taken to have inherited if its creator gave it that very class on
    /// purpose, in the moment between starting it and being lowered. That
    /// is the error this leaves; no number corelane can get hold of tells
    /// the two apart.
    ///
    /// Only what the engine saw happen is in here. It is emptied when
    /// placing is paused, and a change left by an earlier run never gets
    /// in.
    priority_since: BTreeMap<ProcessKey, u64>,
    /// What `[background]` gives at the moment, if it applies.
    background: Option<Value>,
    /// The rules by which there are games running, which decide about that.
    /// None if it is to be decided anew, whatever is running.
    games: Option<BTreeSet<usize>>,
    /// Values that could not be taken back. They are tried again when the
    /// engine goes over every process, not at every start and exit.
    stuck: BTreeSet<(ProcessKey, Property)>,
    /// The reason last said for each value on record that could not be
    /// taken back, whether or not the engine knows its process. Trying
    /// again goes on; saying so again waits for another reason.
    ///
    /// Only values the journal holds are in here. Once one went back or
    /// is no longer on record, the next that will not go back is news
    /// again.
    unreturned: BTreeMap<(ProcessKey, Property), ProcessError>,
}

impl<P: Processes> Engine<P> {
    /// Starts with no process known. Whatever the journal of `applier`
    /// still lists was left by a run that did not get to stop, and is
    /// undone first; the notices say what that came to. What cannot be
    /// undone yet stays in the journal, and is undone once the process it
    /// belongs to is known and nothing asks for it.
    ///
    /// # Errors
    ///
    /// Returns a [`JournalError`] when the journal cannot be written.
    pub fn new(setup: Setup, mut applier: Applier<P>) -> Result<(Self, Vec<Notice>), JournalError> {
        let recovered = applier
            .release_all()?
            .into_iter()
            .map(Notice::Recovered)
            .collect();
        let engine = Self {
            setup,
            applier,
            known: BTreeMap::new(),
            by_pid: BTreeMap::new(),
            lineage: BTreeMap::new(),
            latest: None,
            priority_since: BTreeMap::new(),
            background: None,
            games: None,
            stuck: BTreeSet::new(),
            unreturned: BTreeMap::new(),
        };
        Ok((engine, recovered))
    }

    /// How many processes the engine has on record: the ones it takes to
    /// be running, and the ones that were missing from the last list of
    /// running processes while their exit could not be confirmed.
    #[must_use]
    pub fn known(&self) -> usize {
        self.known.len()
    }

    /// Whether `[background]` applies at the moment.
    #[must_use]
    pub fn background_applies(&self) -> bool {
        self.background.is_some()
    }

    /// Lists the games and managed programs last known to be running.
    pub fn roster(&self) -> Roster {
        let mut roster = Roster::default();
        for (&process, tracked) in &self.known {
            if tracked.unaccounted {
                continue;
            }
            let target =
                match self
                    .setup
                    .wanted(tracked.role, Property::CpuSets, self.background.as_ref())
                {
                    Some((Value::CpuSets(ids), _)) => Some(ids.clone()),
                    _ => None,
                };
            let game = self.setup.game_rule(tracked.role).is_some();
            if !game && target.is_none() {
                continue;
            }
            let root = match tracked.role {
                Role::GameChild(_) => self.lineage.get(&process).cloned(),
                Role::Rule(_) if game => tracked.image.clone(),
                _ => None,
            };
            let members = if game {
                &mut roster.games
            } else {
                &mut roster.apps
            };
            members.push(Member {
                process,
                image: tracked.image.clone(),
                sequence: tracked.sequence,
                root,
                target,
            });
        }
        roster
    }

    /// Asks once more for each process's configured cores and reads them back.
    /// The answers are in the order of the request.
    ///
    /// # Errors
    ///
    /// Returns a journal error if the changes could not be put on record.
    pub fn reassert(
        &mut self,
        processes: &[ProcessKey],
    ) -> Result<(Vec<Notice>, Vec<Reasserted>), JournalError> {
        let mut results = Vec::new();
        let mut requests = Vec::new();
        let mut positions = Vec::new();
        for (position, &process) in processes.iter().enumerate() {
            results.push(Reasserted {
                process,
                outcome: Reassertion::NoTarget,
            });
            let Some(tracked) = self.known.get(&process).filter(|t| !t.unaccounted) else {
                continue;
            };
            if let Some((value, source)) =
                self.setup
                    .wanted(tracked.role, Property::CpuSets, self.background.as_ref())
            {
                positions.push(position);
                requests.push(Request {
                    process,
                    value: value.clone(),
                    source,
                });
            }
        }
        let mut notices = Vec::new();
        let known = self.known.len();
        self.place(requests, &mut notices)?;
        for (index, notice) in positions.into_iter().zip(&notices) {
            let (
                Some(answer),
                Notice::Placed {
                    process,
                    value,
                    outcome,
                    ..
                },
            ) = (results.get_mut(index), notice)
            else {
                continue;
            };
            answer.outcome = match outcome {
                Err(error) => Reassertion::Failed(*error),
                Ok(_) => match self.applier.current(*process, Property::CpuSets) {
                    Ok(found) if &found == value => Reassertion::Verified,
                    other => {
                        if other == Err(ProcessError::Gone) {
                            self.forget(*process);
                        }
                        Reassertion::Differs
                    }
                },
            };
        }
        if self.known.len() != known {
            // The last game may have exited during the request.
            self.settle(false, &mut notices)?;
        }
        Ok((notices, results))
    }

    /// Takes note of a process that started, and places it.
    ///
    /// A start of a process whose id the engine knows another process by
    /// is believed only if the operating system says that other process
    /// is gone. Otherwise it is a report that was overtaken by the start
    /// of the process that has the id now.
    ///
    /// Starts are not always reported in the order they happened. A game
    /// that is reported after what it started still brings that along:
    /// those processes are the game's before anything is placed, so none
    /// of them is first moved out of the way of its own game.
    ///
    /// A process that has a low priority only because corelane lowered
    /// the one that started it is put on record as changed before it is
    /// placed, and so gets back what it would have had: here and now if
    /// nothing asks for that priority.
    ///
    /// # Errors
    ///
    /// Returns a [`JournalError`] when the journal cannot be written. No
    /// process is changed without a record of it, so the engine cannot go
    /// on after that.
    pub fn started(&mut self, facts: Facts) -> Result<Vec<Notice>, JournalError> {
        let mut notices = Vec::new();
        let process = facts.process;
        self.latest = self.latest.max(facts.sequence);
        let new = self.admit(facts);
        self.adopt(process);
        if new {
            self.record_inherited(&[process])?;
        }
        self.settle(false, &mut notices)?;
        Ok(notices)
    }

    /// Takes note of a process that exited.
    ///
    /// An exit that names the process the engine knows by the id, creation
    /// time and all, is taken at its word. One that names another process
    /// that has had the id, or does not say which, proves nothing about
    /// the one the engine knows, which is then forgotten only if the
    /// operating system confirms it is gone.
    ///
    /// # Errors
    ///
    /// As for [`Engine::started`].
    pub fn exited(&mut self, pid: u32, created: Option<u64>) -> Result<Vec<Notice>, JournalError> {
        let mut notices = Vec::new();
        match (self.by_pid.get(&pid).copied(), created) {
            (Some(known), Some(created)) if created == known.created => self.forget(known),
            // Another process that has had the id, or no telling which.
            // That says nothing certain about the one the engine knows.
            (Some(known), _) if self.applier.has_exited(known) => self.forget(known),
            _ => {}
        }
        self.settle(false, &mut notices)?;
        Ok(notices)
    }

    /// Goes over every process there is: what the engine does when it
    /// starts, and what whoever feeds it must have it do as soon as starts
    /// or exits may have gone unreported.
    ///
    /// - A process the engine knows that is not listed is forgotten once
    ///   the operating system confirms it is gone. A list that is older
    ///   than it should be therefore costs no live process its record.
    ///   Until then it is kept on record but not taken to be running: a
    ///   game among them no longer keeps the background out of the way.
    /// - A listed process the engine does not know is placed. If it has a
    ///   low priority only because corelane lowered the one that started
    ///   it, that goes on record first, as in [`Engine::started`].
    /// - A process it knows is looked at again with what the list says. One
    ///   whose executable, or whose name where it has no executable, can be
    ///   read now, or whose parent turns out to be a game that is still
    ///   running, changes hands; what a process was given because a game
    ///   started it stays, whether or not that game is still there. What
    ///   was read about a process once is kept when the list leaves it out.
    /// - A value that could not be taken back is tried again. That it
    ///   still cannot is said only if the reason is another than the last
    ///   time.
    /// - Which game a process belonged to before placing was paused is
    ///   dropped once the operating system confirms the process is gone.
    ///
    /// # Errors
    ///
    /// As for [`Engine::started`].
    pub fn sync(&mut self, mut running: Vec<Facts>) -> Result<Vec<Notice>, JournalError> {
        let mut notices = Vec::new();
        // A process was created before the processes it started, so this
        // puts every parent in front of its children. Where the order of
        // creation is not known, the creation time decides the order they
        // are gone through in and nothing else: nobody is taken for a
        // game's child without that order.
        running.sort_by_key(|facts| {
            (
                facts.sequence.is_none(),
                facts.sequence,
                facts.process.created,
                facts.process.pid,
            )
        });
        let listed: BTreeSet<ProcessKey> = running.iter().map(|facts| facts.process).collect();
        self.latest = self
            .latest
            .max(running.iter().filter_map(|facts| facts.sequence).max());
        let missing: Vec<ProcessKey> = self
            .known
            .keys()
            .filter(|process| !listed.contains(process))
            .copied()
            .collect();
        for process in missing {
            if self.applier.has_exited(process) {
                self.forget(process);
            } else if let Some(tracked) = self.known.get_mut(&process) {
                // Not in the list, and not shown to be gone: its id may
                // have passed to a process that cannot be looked at. What
                // it had stays on record, but it is not taken to be
                // running.
                tracked.unaccounted = true;
            }
        }
        let mut new = Vec::new();
        for facts in running {
            let process = facts.process;
            if self.known.contains_key(&process) {
                self.review(facts);
            } else if self.admit(facts) {
                new.push(process);
            }
        }
        // In the order they were created in, so that what a process hands
        // on is on record by the time what it started is looked at.
        self.record_inherited(&new)?;
        // What is left of the processes a pause made the engine forget.
        // The ones that are back on record are dropped with their record;
        // the others are dropped here, on the same proof.
        let (known, applier) = (&self.known, &self.applier);
        self.lineage
            .retain(|process, _| known.contains_key(process) || !applier.has_exited(*process));
        self.settle(true, &mut notices)?;
        self.take_back_strays(&mut notices)?;
        Ok(notices)
    }

    /// Deals with what the journal holds for processes the engine does not
    /// know: left by a run that died, or by a pause, for a process that
    /// was not in the list since. Nothing asks for those values, so they
    /// are taken back, and what belongs to a process that is gone is
    /// dropped. Without this they would never be looked at again, and
    /// would fill the journal in the end.
    ///
    /// What cannot be taken back is tried again every time, and said once
    /// for each reason it is given (see [`Engine::take_note`]).
    fn take_back_strays(&mut self, notices: &mut Vec<Notice>) -> Result<(), JournalError> {
        let strays: BTreeSet<ProcessKey> = self
            .applier
            .journal()
            .changes()
            .map(|(process, _, _)| process)
            .filter(|process| !self.known.contains_key(process))
            .collect();
        if strays.is_empty() {
            return Ok(());
        }
        let strays: Vec<ProcessKey> = strays.into_iter().collect();
        for release in self.applier.release(&strays)? {
            if self.take_note(&release) {
                notices.push(self.released(release));
            }
        }
        Ok(())
    }

    /// Keeps account of what came of taking a value back, and returns
    /// whether it is news.
    ///
    /// A value that will not go back is tried again every time the engine
    /// goes over every process, for as long as its process lives. Saying
    /// so every time would fill the log with one line over and over. So a
    /// failure is news once, and again only when the reason is another
    /// one, or when the value went back in between and a later one will
    /// not. Everything that is not a failure is news.
    fn take_note(&mut self, release: &Release) -> bool {
        let value = (release.process, release.property);
        match release.outcome {
            Ok(_) => {
                self.unreturned.remove(&value);
                true
            }
            Err(reason) => self.unreturned.insert(value, reason) != Some(reason),
        }
    }

    /// Takes a new configuration in place of the one the engine has, and
    /// brings every process it knows in line with it.
    ///
    /// Only what differs is touched. A value both configurations ask for
    /// stays as it is, whatever the process has made of it since and
    /// whether or not it took it: it is not asked for a second time. One
    /// only the old configuration asked for is taken back, and one that is
    /// to be another is replaced, with what the process had before
    /// corelane still on record to go back to.
    ///
    /// A process that a game started stays the game's if the new
    /// configuration still has the program that was the game as one,
    /// whether or not that game is still running, and is placed the way
    /// the new configuration places the game. A rule of its own decides
    /// first, as ever.
    ///
    /// # Errors
    ///
    /// As for [`Engine::started`].
    pub fn reconfigure(&mut self, setup: Setup) -> Result<Vec<Notice>, JournalError> {
        self.setup = setup;
        self.games = None;
        // The position of a rule in the old configuration says nothing in
        // the new one, so no role is kept. What was asked of each process
        // is, and so is the game it belongs to, which is remembered by
        // what Windows calls its program.
        let mut order: Vec<(Option<u64>, ProcessKey)> = Vec::new();
        for (process, tracked) in &mut self.known {
            tracked.role = Role::LeftAlone(Skip::Unknown);
            order.push((tracked.sequence, *process));
        }
        // Parents before the processes they started, as in `sync`.
        order.sort_by_key(|(sequence, process)| {
            (sequence.is_none(), *sequence, process.created, process.pid)
        });
        for (_, process) in order {
            let Some(tracked) = self.known.get(&process) else {
                continue;
            };
            let facts = tracked.facts(process);
            let role = self.derive_role(&facts);
            if let Some(tracked) = self.known.get_mut(&process) {
                tracked.role = role;
            }
        }
        let mut notices = Vec::new();
        self.settle(false, &mut notices)?;
        Ok(notices)
    }

    /// Undoes everything the engine changed and forgets every process, but
    /// stays usable: this is how placing is paused. The next
    /// [`Engine::sync`] places every process anew.
    ///
    /// One thing is not forgotten: which game a process belongs to. The
    /// game that started it may be gone by the time placing goes on, and
    /// then nothing else could tell.
    ///
    /// Everything that could not be put back is said here, whether or not
    /// it was said before: this is the account of the pause. It is not
    /// said again when placing goes on, unless for another reason.
    ///
    /// # Errors
    ///
    /// As for [`Engine::stop`]. What could not be put back stays in the
    /// journal, and a later `sync` deals with it: it is put back unless
    /// the process is placed like that again, and dropped once the process
    /// is gone.
    pub fn release(&mut self) -> Result<Vec<Notice>, JournalError> {
        let releases = self.applier.release_all()?;
        let mut notices = Vec::with_capacity(releases.len());
        for release in releases {
            // News or not, it is said.
            self.take_note(&release);
            notices.push(self.released(release));
        }
        self.forget_everyone();
        Ok(notices)
    }

    /// Forgets what the engine knows of the processes, except which game
    /// each belongs to. Nothing that is in the journal is forgotten, nor
    /// what was said about it.
    fn forget_everyone(&mut self) {
        self.known.clear();
        self.by_pid.clear();
        self.stuck.clear();
        // What happens to a process from here on goes unseen.
        self.priority_since.clear();
        self.background = None;
        self.games = None;
    }

    /// Undoes everything the engine changed.
    ///
    /// # Errors
    ///
    /// Returns a [`JournalError`] when the journal cannot be written. The
    /// processes have been dealt with all the same.
    pub fn stop(mut self) -> Result<Vec<Notice>, JournalError> {
        let releases = self.applier.release_all()?;
        Ok(releases
            .into_iter()
            .map(|release| self.released(release))
            .collect())
    }

    /// Records a process the engine did not know, and returns whether it
    /// did: not one it knows already, and not one whose id it knows a
    /// process by that is still there.
    fn admit(&mut self, facts: Facts) -> bool {
        let process = facts.process;
        if self.known.contains_key(&process) {
            return false;
        }
        if let Some(&holder) = self.by_pid.get(&process.pid) {
            // Windows gives an id to one process at a time. Which of the
            // two has it now is asked of Windows, not read off creation
            // times, which follow a clock that can be set back.
            if !self.applier.has_exited(holder) {
                // The one the engine knows is there, so this is a report
                // about a process that had the id before it.
                return false;
            }
            self.forget(holder);
        }
        let role = self.derive_role(&facts);
        self.known.insert(
            process,
            Tracked {
                role,
                image: facts.image,
                session: facts.session,
                parent: facts.parent,
                sequence: facts.sequence,
                unaccounted: false,
                asked: Default::default(),
            },
        );
        self.by_pid.insert(process.pid, process);
        true
    }

    /// Puts on record the priority of each of these processes that has it
    /// from the process that started it and from corelane's change to
    /// that one, so that it is put back like a change of corelane's own.
    ///
    /// `new` are processes the engine has just heard of for the first
    /// time, each after the process that started it. They are looked at
    /// this once: a process that gets the class of its creator later got
    /// it from someone, and that is theirs to decide.
    ///
    /// What it takes is said at [`Engine`]. The engine sees to who started
    /// whom and when; the applier looks at the journal and at the two
    /// processes, which also shows that the creator is running.
    ///
    /// Whether anything asks for the priority is not looked at here, nor
    /// what kind of process it is. One that `[background]` leaves alone is
    /// put on record like any other: what follows from the record undoes a
    /// change of corelane's, and that is owed to every process.
    fn record_inherited(&mut self, new: &[ProcessKey]) -> Result<(), JournalError> {
        for &process in new {
            if self.priority_since.is_empty() {
                // Nothing was lowered: the usual case.
                return Ok(());
            }
            let Some(tracked) = self.known.get(&process) else {
                continue;
            };
            let Some(sequence) = tracked.sequence else {
                continue;
            };
            let Some((creator, _)) = self.creator_on_record(tracked.parent, Some(sequence)) else {
                continue;
            };
            let after_the_change = self
                .priority_since
                .get(&creator)
                .is_some_and(|since| sequence > *since);
            if after_the_change && self.applier.record_inherited(process, creator)? {
                // It has had the class since it was created, so everything
                // it started was started with it.
                self.priority_since.insert(process, sequence);
            }
        }
        Ok(())
    }

    /// Makes the processes on record that a game started the game's, and
    /// what those started in turn, if `process` is on record as a game.
    ///
    /// A process is judged when the engine hears of it, and one that is
    /// reported before the game that started it has no game to belong to
    /// then. This judges such processes again now that the game is on
    /// record, each on the proof [`Engine::game_above`] asks of any other.
    /// A process with a rule of its own keeps it, and what such a process
    /// started is not passed on to the game unless that rule makes a game
    /// of it.
    ///
    /// A list of running processes needs none of this: [`Engine::sync`]
    /// goes through it with every process ahead of what it started.
    fn adopt(&mut self, process: ProcessKey) {
        let mut games = vec![process];
        while let Some(game) = games.pop() {
            let is_game = self
                .known
                .get(&game)
                .is_some_and(|tracked| self.setup.game_rule(tracked.role).is_some());
            if !is_game {
                continue;
            }
            let named: Vec<(ProcessKey, Facts)> = self
                .known
                .iter()
                .filter(|(_, tracked)| tracked.parent == Some(game.pid))
                .map(|(child, tracked)| (*child, tracked.facts(*child)))
                .collect();
            for (child, facts) in named {
                let role = self.derive_role(&facts);
                let Some(tracked) = self.known.get_mut(&child) else {
                    continue;
                };
                // Only what changes hands can have something to pass on.
                // A process is created after the one that started it, so
                // this comes to an end.
                if tracked.role != role {
                    tracked.role = role;
                    games.push(child);
                }
            }
        }
    }

    /// Looks again at a process the engine knows, with what a list of
    /// running processes says about it.
    fn review(&mut self, facts: Facts) {
        let process = facts.process;
        let Some(tracked) = self.known.get(&process) else {
            return;
        };
        // Nothing of this ever changes for a process, so what was read
        // once holds when it cannot be read again.
        let facts = Facts {
            process,
            sequence: facts.sequence.or(tracked.sequence),
            parent: facts.parent.or(tracked.parent),
            image: facts.image.or_else(|| tracked.image.clone()),
            session: facts.session.or(tracked.session),
        };
        let role = self.derive_role(&facts);
        let Some(tracked) = self.known.get_mut(&process) else {
            return;
        };
        tracked.role = role;
        tracked.image = facts.image;
        tracked.session = facts.session;
        tracked.parent = facts.parent;
        tracked.sequence = facts.sequence;
        // It is in the list, so it is there.
        tracked.unaccounted = false;
    }

    /// Drops a process that is known to be gone, and the record of what it
    /// had.
    fn forget(&mut self, process: ProcessKey) {
        self.known.remove(&process);
        if self.by_pid.get(&process.pid) == Some(&process) {
            self.by_pid.remove(&process.pid);
        }
        self.lineage.remove(&process);
        for property in Property::ALL {
            self.stuck.remove(&(process, property));
        }
        self.applier.forget_exited(process);
    }

    /// Works out what a process is to the engine from what is known now.
    ///
    /// Which game it belongs to is taken from the process that started it
    /// where that can be shown, and from what was shown earlier where it
    /// cannot: once a game's, always a game's. That the game is gone makes
    /// the process no less part of it, and neither does a pause. The
    /// process that started it comes first so that both agree for as long
    /// as both are there, should that one turn out to be a game by a rule
    /// of its own.
    ///
    /// Either way the game is a program, and whether that program is a
    /// game is for the configuration in force to say.
    fn derive_role(&mut self, facts: &Facts) -> Role {
        if let Some(game) = self.game_above(facts) {
            self.lineage.insert(facts.process, game);
        }
        let game = self
            .lineage
            .get(&facts.process)
            .and_then(|image| self.setup.game_rule_for(image));
        self.role_of(facts, game)
    }

    /// What a process is to the engine, given the rule of the game that
    /// started it, if one did.
    fn role_of(&self, facts: &Facts, game: Option<usize>) -> Role {
        if facts.process.pid == self.setup.host.pid {
            return Role::LeftAlone(Skip::Own);
        }
        let own_rule = facts
            .image
            .as_ref()
            .and_then(|image| self.setup.config.rule_index_for(image));
        if let Some(rule) = own_rule {
            Role::Rule(rule)
        } else if let Some(rule) = game {
            Role::GameChild(rule)
        } else if let Some(skip) = self.setup.skip(facts) {
            Role::LeftAlone(skip)
        } else {
            Role::Background
        }
    }

    /// The process on record that has the id a process names as its
    /// parent and was created before it. That is the process that started
    /// it, provided it is running now, which is left to the caller to ask.
    ///
    /// The process the engine knows by the parent's id is the parent if it
    /// was created before the other and is running now. It then has had
    /// the id since before the other started, because an id passes on only
    /// when its holder is gone.
    ///
    /// Which was created first is read off the order Windows numbers
    /// processes in, never off creation times: those follow the clock, and
    /// after the clock is set back a process can look older than one that
    /// was there long before it. Where Windows does not give that order,
    /// nobody is taken for anybody's child.
    ///
    /// Being created first is not enough: the engine may know by that id a
    /// process that exited unreported. Nor is being in the same list of
    /// running processes, which is put together one process at a time
    /// while ids go on changing hands. So the operating system has to be
    /// asked about that very process, each time.
    fn creator_on_record(
        &self,
        parent: Option<u32>,
        sequence: Option<u64>,
    ) -> Option<(ProcessKey, &Tracked)> {
        let holder = *self.by_pid.get(&parent?)?;
        let tracked = self.known.get(&holder)?;
        (tracked.sequence? < sequence?).then_some((holder, tracked))
    }

    /// The game a process was started by, if it is shown to have been
    /// started by one: what Windows calls the program of that game, or of
    /// the game that one belongs to in turn.
    ///
    /// What shows it is said at [`Engine::creator_on_record`]; whether the
    /// process found there is running is asked here.
    fn game_above(&self, facts: &Facts) -> Option<Image> {
        let (holder, parent) = self.creator_on_record(facts.parent, facts.sequence)?;
        let game = match parent.role {
            // A game by a rule of its own: what it starts is placed like
            // it, whatever game it belongs to itself.
            Role::Rule(index) if self.setup.config.rules()[index].main => parent.image.clone()?,
            Role::GameChild(_) => self.lineage.get(&holder)?.clone(),
            _ => return None,
        };
        self.applier.is_running(holder).then_some(game)
    }

    /// The rules by which there are games known to be running.
    ///
    /// A game that was missing from the last list of running processes
    /// does not count, even while its exit cannot be confirmed and the
    /// record of what it had is kept: keeping a record too long costs
    /// nothing, but taking a game that is gone for one that runs would
    /// keep every other program out of the way for no one.
    fn games_running(&self) -> BTreeSet<usize> {
        self.known
            .values()
            .filter(|tracked| !tracked.unaccounted)
            .filter_map(|tracked| self.setup.game_rule(tracked.role))
            .collect()
    }

    /// Brings every process in line with what it should have. With
    /// `retry`, values that could not be taken back earlier are tried
    /// again.
    fn settle(&mut self, retry: bool, notices: &mut Vec<Notice>) -> Result<(), JournalError> {
        if retry {
            self.stuck.clear();
        }
        // The programs rules are for go first: a game that turns out to be
        // gone must not count when the background is decided.
        self.reconcile(false, notices)?;
        let games = self.games_running();
        if self.games.as_ref() != Some(&games) {
            let background = self.setup.room(&games);
            match (&self.background, &background) {
                (None, Some(_)) => notices.push(Notice::BackgroundOn),
                (Some(_), None) => notices.push(Notice::BackgroundOff),
                _ => {}
            }
            self.background = background;
            self.games = Some(games);
        }
        self.reconcile(true, notices)?;
        // A value that is no longer on record is no longer to be taken
        // back, whatever was said about it: its process is gone, or it
        // went back while placing was paused.
        let journal = self.applier.journal();
        self.unreturned
            .retain(|(process, property), _| journal.get(*process, *property).is_some());
        // Nor does a process hand on a priority that is no longer on
        // record as corelane's.
        self.priority_since
            .retain(|process, _| journal.get(*process, Property::Priority).is_some());
        Ok(())
    }

    /// Compares what processes should have with what the journal holds for
    /// them, and makes up the difference: for the processes `[background]`
    /// is for, or for all others.
    ///
    /// First every value a process should have, and that the journal does
    /// not show to be in place, is asked for, once. Then every value the
    /// journal holds that a process should not have is taken back: one
    /// that nothing asks for any more, and one that was to be replaced by
    /// a value the process would not take. Taking back comes second so
    /// that it can clear up after a request that failed just now.
    fn reconcile(
        &mut self,
        background: bool,
        notices: &mut Vec<Notice>,
    ) -> Result<(), JournalError> {
        self.ask(background, notices)?;
        self.take_back(background, notices)
    }

    /// Asks for the values processes should have and were not asked for
    /// yet.
    fn ask(&mut self, background: bool, notices: &mut Vec<Notice>) -> Result<(), JournalError> {
        let mut requests = Vec::new();
        let journal = self.applier.journal();
        for (process, tracked) in &self.known {
            if (tracked.role == Role::Background) != background {
                continue;
            }
            // Not known to be there. A refusal now would say nothing about
            // the process, and would keep it from being asked once it is
            // listed again.
            if tracked.unaccounted {
                continue;
            }
            for property in Property::ALL {
                let wanted = self
                    .setup
                    .wanted(tracked.role, property, self.background.as_ref());
                let Some((value, source)) = wanted else {
                    continue;
                };
                let in_place = journal
                    .get(*process, property)
                    .is_some_and(|change| settled_on(change, value));
                let asked = tracked.asked[slot(property)].value.as_ref() == Some(value);
                if !in_place && !asked {
                    requests.push(Request {
                        process: *process,
                        value: value.clone(),
                        source,
                    });
                }
            }
        }
        self.place(requests, notices)
    }

    fn place(
        &mut self,
        requests: Vec<Request>,
        notices: &mut Vec<Notice>,
    ) -> Result<(), JournalError> {
        if requests.is_empty() {
            return Ok(());
        }

        let pairs: Vec<(ProcessKey, Value)> = requests
            .iter()
            .map(|request| (request.process, request.value.clone()))
            .collect();
        let outcomes = self.applier.apply(&pairs)?;
        let mut gone = BTreeSet::new();
        for (request, outcome) in requests.into_iter().zip(outcomes) {
            let Request {
                process,
                value,
                source,
            } = request;
            if outcome == Err(ApplyError::Process(ProcessError::Gone)) {
                gone.insert(process);
            } else if let Some(tracked) = self.known.get_mut(&process) {
                let Some(asked) = tracked.asked.get_mut(slot(value.property())) else {
                    continue;
                };
                asked.value = Some(value.clone());
                asked.refused = outcome.is_err();
            }
            if value.property() == Property::Priority
                && outcome == Ok(Applied::Changed)
                && let Some(latest) = self.latest
            {
                // What the process starts from here on may start with
                // this priority, and nothing it started before did.
                self.priority_since.insert(process, latest);
            }
            notices.push(Notice::Placed {
                process,
                image: self.image(process),
                source,
                value,
                outcome,
            });
        }
        // Only now, so that the notices can still name them.
        for process in gone {
            self.forget(process);
        }
        Ok(())
    }

    /// Takes back the values the journal holds that processes should not
    /// have.
    fn take_back(
        &mut self,
        background: bool,
        notices: &mut Vec<Notice>,
    ) -> Result<(), JournalError> {
        let mut releases: [Vec<ProcessKey>; 2] = Default::default();
        let journal = self.applier.journal();
        for (process, tracked) in &mut self.known {
            if (tracked.role == Role::Background) != background {
                continue;
            }
            for property in Property::ALL {
                let wanted = self
                    .setup
                    .wanted(tracked.role, property, self.background.as_ref());
                let asked = &mut tracked.asked[slot(property)];
                match (wanted, journal.get(*process, property)) {
                    (Some((value, _)), Some(change)) if settled_on(change, value) => {
                        // Where it should be; if it was to be taken back
                        // and was not, all the better. What it refused in
                        // between is another matter by now.
                        self.stuck.remove(&(*process, property));
                        if asked.value.as_ref() != Some(value) {
                            asked.value = Some(value.clone());
                        }
                        asked.refused = false;
                    }
                    // It is to have something else, and is asked once it is
                    // listed again. Until then it keeps what it has.
                    (Some(_), Some(_)) if tracked.unaccounted => {}
                    // Nothing asks for what the journal holds, or what is
                    // asked for is another value, which the process was
                    // asked to take and did not.
                    (_, Some(_)) => {
                        if !self.stuck.contains(&(*process, property)) {
                            releases[slot(property)].push(*process);
                        }
                    }
                    (Some(_), None) => {}
                    (None, None) => {
                        // What it took and gave back can be asked for
                        // again; what it refused cannot.
                        if !asked.refused {
                            asked.value = None;
                        }
                    }
                }
            }
        }

        let mut gone = BTreeSet::new();
        for property in Property::ALL {
            let processes = &releases[slot(property)];
            if processes.is_empty() {
                continue;
            }
            for release in self.applier.release_property(processes, property)? {
                match release.outcome {
                    Ok(Released::Gone) => {
                        gone.insert(release.process);
                    }
                    Ok(_) => {
                        if let Some(tracked) = self.known.get_mut(&release.process) {
                            let asked = &mut tracked.asked[slot(property)];
                            if !asked.refused {
                                asked.value = None;
                            }
                        }
                    }
                    Err(_) => {
                        self.stuck.insert((release.process, property));
                    }
                }
                if self.take_note(&release) {
                    notices.push(self.released(release));
                }
            }
        }
        for process in gone {
            self.forget(process);
        }
        Ok(())
    }

    fn image(&self, process: ProcessKey) -> Option<Image> {
        self.known.get(&process)?.image.clone()
    }

    fn released(&self, release: Release) -> Notice {
        Notice::Released {
            release,
            image: self.image(release.process),
        }
    }
}

#[cfg(test)]
mod tests;
