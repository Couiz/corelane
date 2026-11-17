//! Deciding what every process gets, and seeing that it gets it.
//!
//! The engine is told when a process starts and when one exits, and keeps
//! the three promises a configuration makes:
//!
//! - **A rule places the programs it matches.** The first rule that matches
//!   a program's path decides, as soon as the program starts.
//! - **A game brings along what it starts.** A process started by one that
//!   a `game = true` rule placed is placed the same way, unless a rule of
//!   its own says otherwise. A launcher that starts the real executable and
//!   a game that starts helpers are both covered by one rule.
//! - **Everything else makes room.** With a `[background]` table, programs
//!   no rule matched are moved to its cores, all the time or only while a
//!   game is running, and get back what they had when the last game is
//!   gone. Programs that Windows, games or graphics drivers depend on are
//!   left alone (see [`Skip`]).
//!
//! The engine does not look at the operating system. What it knows about a
//! process comes in as [`Facts`], what it does goes through an [`Applier`],
//! and what it did comes back as [`Notice`]s for whoever keeps the log.
//! That is what lets every decision here be tested without a process in
//! sight.
//!
//! Two things it cannot know limit the second promise. A process is taken
//! for a game's because of who started it, so a game counts as running
//! until the last process it started is gone, even one that stays behind
//! after the game itself has closed. And when the engine starts, a process
//! whose parent has already exited has nobody to be the child of.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::apply::{Applied, Applier, ApplyError, Release};
use crate::config::{Config, Matcher, PatternError, Placement, Priority, When};
use crate::journal::JournalError;
use crate::process::{ProcessError, ProcessKey, Processes, Property, Value};
use crate::topology::{Group, GroupExpr, Topology};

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
    /// The CPU Sets `[background]` gives and when, if it does anything
    /// here.
    background: Option<(Value, When)>,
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
    /// priority, if it has one. A rule that asks for a hard affinity gets
    /// its cores as CPU Sets, like every other.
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
        let background = config
            .background()
            .zip(plan.background.as_ref())
            .and_then(|(background, placement)| Some((cpu_sets(placement)?, background.when)));
        let windows = host.windows.trim_end_matches(['\\', '/']);
        let system = Matcher::path(&format!("{windows}/**"))?;
        let listed = LEFT_ALONE
            .iter()
            .map(|name| Matcher::name(name))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            config,
            rules,
            background,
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

    /// Why `[background]` leaves a process alone, if it does.
    fn skip(&self, facts: &Facts) -> Option<Skip> {
        let (Some(image), Some(session)) = (facts.image.as_deref(), facts.session) else {
            return Some(Skip::Unknown);
        };
        if session != self.host.session {
            Some(Skip::OtherSession)
        } else if self.system.matches(image) {
            Some(Skip::System)
        } else if self.listed.iter().any(|listed| listed.matches(image)) {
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

/// What the engine is told about a process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The process.
    pub process: ProcessKey,
    /// The id of the process that started it, if that is known. Like every
    /// bare id, it may have passed to another process since.
    pub parent: Option<u32>,
    /// The full path of its executable, such as `C:\Games\game.exe`; `None`
    /// when Windows would not say.
    pub image: Option<String>,
    /// The session it runs in; `None` when Windows would not say.
    pub session: Option<u32>,
}

/// Why `[background]` leaves a process alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// It is the process the engine runs in.
    Own,
    /// Its executable or its session could not be read, so there is no
    /// telling what it is.
    Unknown,
    /// It runs in another session than the engine: a service, or a program
    /// of another user.
    OtherSession,
    /// Its executable is in the Windows directory.
    System,
    /// It is a program games or graphics drivers depend on: an anti-cheat
    /// service, a game launcher, an overlay.
    Listed,
    /// Windows refused to let it be changed.
    Refused,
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
        /// The path of its executable, if it was known.
        image: Option<Arc<str>>,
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
        /// The path of the executable of the process, if it is still known.
        image: Option<Arc<str>>,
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

/// A process the engine knows to be running.
#[derive(Debug)]
struct Tracked {
    role: Role,
    image: Option<Arc<str>>,
}

/// A value a process is to get.
struct Request {
    process: ProcessKey,
    value: Value,
    source: Source,
}

/// Places processes as a configuration says, and remembers which ones are
/// running to do it.
#[derive(Debug)]
pub struct Engine<P> {
    setup: Setup,
    applier: Applier<P>,
    known: BTreeMap<ProcessKey, Tracked>,
    /// The process that has each id.
    by_pid: BTreeMap<u32, ProcessKey>,
    /// How many of the known processes are games or were started by one.
    games: usize,
    /// Whether `[background]` applies at the moment.
    background_on: bool,
}

impl<P: Processes> Engine<P> {
    /// Starts with no process known. Whatever the journal of `applier`
    /// still lists was left by a run that did not get to stop, and is
    /// undone first; the notices say what that came to.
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
            games: 0,
            background_on: false,
        };
        Ok((engine, recovered))
    }

    /// How many processes the engine knows to be running.
    #[must_use]
    pub fn known(&self) -> usize {
        self.known.len()
    }

    /// Whether `[background]` applies at the moment.
    #[must_use]
    pub fn background_applies(&self) -> bool {
        self.background_on
    }

    /// Takes note of a process that started, and places it.
    ///
    /// # Errors
    ///
    /// Returns a [`JournalError`] when the journal cannot be written. No
    /// process is changed without a record of it, so the engine cannot go
    /// on after that.
    pub fn started(&mut self, facts: Facts) -> Result<Vec<Notice>, JournalError> {
        let mut notices = Vec::new();
        let requests = self.admit(facts);
        self.give(requests, &mut notices)?;
        self.settle_background(&mut notices)?;
        Ok(notices)
    }

    /// Takes note of a process that exited. Without `created` it is the
    /// process the engine knows by that id.
    ///
    /// # Errors
    ///
    /// As for [`Engine::started`].
    pub fn exited(&mut self, pid: u32, created: Option<u64>) -> Result<Vec<Notice>, JournalError> {
        let mut notices = Vec::new();
        let process = match created {
            Some(created) => Some(ProcessKey { pid, created }),
            None => self.by_pid.get(&pid).copied(),
        };
        if let Some(process) = process {
            self.forget(process);
        }
        self.settle_background(&mut notices)?;
        Ok(notices)
    }

    /// Takes `running` for every process there is: what the engine does
    /// when it starts, and when it may have missed a start or an exit.
    /// Processes it knows that are not listed are taken to have exited, and
    /// listed ones it does not know to have started.
    ///
    /// # Errors
    ///
    /// As for [`Engine::started`].
    pub fn sync(&mut self, mut running: Vec<Facts>) -> Result<Vec<Notice>, JournalError> {
        let mut notices = Vec::new();
        let alive: BTreeSet<ProcessKey> = running.iter().map(|facts| facts.process).collect();
        let gone: Vec<ProcessKey> = self
            .known
            .keys()
            .filter(|process| !alive.contains(process))
            .copied()
            .collect();
        for process in gone {
            self.forget(process);
        }
        // A process is older than the processes it starts, so this puts
        // every parent in front of its children.
        running.sort_by_key(|facts| (facts.process.created, facts.process.pid));
        let mut requests = Vec::new();
        for facts in running {
            requests.extend(self.admit(facts));
        }
        self.give(requests, &mut notices)?;
        self.settle_background(&mut notices)?;
        Ok(notices)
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

    /// Records a process the engine did not know, and says what it is to
    /// get.
    fn admit(&mut self, facts: Facts) -> Vec<Request> {
        let process = facts.process;
        if self.known.contains_key(&process) {
            return Vec::new();
        }
        // Windows gives an id to one process at a time, so the one that had
        // it has exited without the engine being told.
        if let Some(&earlier) = self.by_pid.get(&process.pid) {
            self.forget(earlier);
        }
        let role = self.role_of(&facts);
        let requests = match role {
            Role::Rule(index) | Role::GameChild(index) => {
                let line = self.setup.config.rules()[index].line;
                let source = match role {
                    Role::Rule(_) => Source::Rule { line },
                    _ => Source::Game { line },
                };
                self.setup.rules[index]
                    .iter()
                    .map(|value| Request {
                        process,
                        value: value.clone(),
                        source,
                    })
                    .collect()
            }
            // Only while the background applies and is to go on applying.
            // If it is about to be switched, the switch deals with every
            // process at once, and moving this one now would be undone
            // or done twice.
            Role::Background if self.background_on && self.background_wanted() => {
                self.background_request(process).into_iter().collect()
            }
            Role::Background | Role::LeftAlone(_) => Vec::new(),
        };
        if self.is_game(role) {
            self.games += 1;
        }
        self.known.insert(
            process,
            Tracked {
                role,
                image: facts.image.map(Arc::from),
            },
        );
        self.by_pid.insert(process.pid, process);
        requests
    }

    /// Drops a process that is gone.
    fn forget(&mut self, process: ProcessKey) {
        if let Some(tracked) = self.known.remove(&process)
            && self.is_game(tracked.role)
        {
            self.games = self.games.saturating_sub(1);
        }
        if self.by_pid.get(&process.pid) == Some(&process) {
            self.by_pid.remove(&process.pid);
        }
        self.applier.forget_exited(process);
    }

    fn role_of(&self, facts: &Facts) -> Role {
        if facts.process.pid == self.setup.host.pid {
            return Role::LeftAlone(Skip::Own);
        }
        let own_rule = facts
            .image
            .as_deref()
            .and_then(|image| self.setup.config.rule_index_for(image));
        if let Some(rule) = own_rule {
            Role::Rule(rule)
        } else if let Some(rule) = self.game_above(facts) {
            Role::GameChild(rule)
        } else if let Some(skip) = self.setup.skip(facts) {
            Role::LeftAlone(skip)
        } else {
            Role::Background
        }
    }

    /// The position of the rule that placed the game a process was started
    /// by, if it was started by one.
    fn game_above(&self, facts: &Facts) -> Option<usize> {
        let parent = self.by_pid.get(&facts.parent?)?;
        // A process cannot have been started by one that is younger: the
        // id has passed to another process since.
        if parent.created > facts.process.created {
            return None;
        }
        match self.known.get(parent)?.role {
            Role::Rule(rule) if self.setup.config.rules()[rule].game => Some(rule),
            Role::GameChild(rule) => Some(rule),
            _ => None,
        }
    }

    fn is_game(&self, role: Role) -> bool {
        match role {
            Role::Rule(index) => self.setup.config.rules()[index].game,
            Role::GameChild(_) => true,
            Role::Background | Role::LeftAlone(_) => false,
        }
    }

    fn background_request(&self, process: ProcessKey) -> Option<Request> {
        let (value, _) = self.setup.background.as_ref()?;
        Some(Request {
            process,
            value: value.clone(),
            source: Source::Background,
        })
    }

    /// Gives processes their values, and says what came of each.
    fn give(
        &mut self,
        requests: Vec<Request>,
        notices: &mut Vec<Notice>,
    ) -> Result<(), JournalError> {
        if requests.is_empty() {
            return Ok(());
        }
        let asked: Vec<(ProcessKey, Value)> = requests
            .iter()
            .map(|request| (request.process, request.value.clone()))
            .collect();
        let outcomes = self.applier.apply(&asked)?;
        for (request, outcome) in requests.into_iter().zip(outcomes) {
            let Request {
                process,
                value,
                source,
            } = request;
            // A process that will not be moved out of the way is not asked
            // again every time a game starts.
            let refused =
                matches!(outcome, Err(ApplyError::Process(error)) if error != ProcessError::Gone);
            if refused
                && source == Source::Background
                && let Some(tracked) = self.known.get_mut(&process)
            {
                tracked.role = Role::LeftAlone(Skip::Refused);
            }
            notices.push(Notice::Placed {
                process,
                image: self.image(process),
                source,
                value,
                outcome,
            });
        }
        Ok(())
    }

    /// Whether `[background]` should apply, going by the games that are
    /// known to be running.
    fn background_wanted(&self) -> bool {
        match self.setup.background {
            None => false,
            Some((_, When::Always)) => true,
            Some((_, When::GameRunning)) => self.games > 0,
        }
    }

    /// Switches `[background]` on or off when the number of games says so.
    fn settle_background(&mut self, notices: &mut Vec<Notice>) -> Result<(), JournalError> {
        let wanted = self.background_wanted();
        if wanted == self.background_on {
            return Ok(());
        }
        self.background_on = wanted;
        let processes: Vec<ProcessKey> = self
            .known
            .iter()
            .filter(|(_, tracked)| tracked.role == Role::Background)
            .map(|(process, _)| *process)
            .collect();
        if wanted {
            notices.push(Notice::BackgroundOn);
            let requests = processes
                .into_iter()
                .filter_map(|process| self.background_request(process))
                .collect();
            self.give(requests, notices)
        } else {
            notices.push(Notice::BackgroundOff);
            let releases = self
                .applier
                .release_property(&processes, Property::CpuSets)?;
            notices.extend(releases.into_iter().map(|release| self.released(release)));
            Ok(())
        }
    }

    fn image(&self, process: ProcessKey) -> Option<Arc<str>> {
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
