//! One view of the latest sample for the icon, its tip and the core map.

use crate::BRAND;
use crate::flyout::Turned;
use crate::model::{self, Status};
use crate::palette::Appearance;
use crate::spectrum::{Level, Spectrum};
use corelane_core::engine::{Reasserted, Reassertion};
use corelane_core::meter::{
    Alert, Assignment, Busy, CoreReading, Finding, Front, GameReading, Home, Load, Monitor,
    Reading, Share, Split, Usage, Why,
};
use corelane_core::process::ProcessKey;
use corelane_core::skin::{BuiltIn, Look};
use std::collections::VecDeque;
use std::time::{Duration, Instant, SystemTime};

/// A quick look at the cores for the moving bars, between two readings.
#[derive(Clone, Debug)]
pub struct Pulse {
    /// When it was taken.
    pub taken: Instant,
    /// Load bank by bank, in physical order.
    pub loads: Vec<Vec<Load>>,
}

/// The load of the banks over the last minute or so.
#[derive(Clone, Debug, Default)]
pub struct Past {
    /// When the newest one was taken.
    last: Option<Instant>,
    /// In percent, the upper bank and then the lower one, oldest first.
    loads: VecDeque<[u8; 2]>,
    /// What came since the newest one, for the next.
    open: [Load; 2],
}

impl Past {
    /// How many there are at most: one a second, and a column each on the
    /// display.
    pub const MOST: usize = 76;
    /// Samples come sooner than after a second when something has changed.
    /// Those in between go into the next column, or the minute would run
    /// faster.
    const APART: Duration = Duration::from_millis(750);
    /// After this long without one, what is known is not the last minute.
    const GAP: Duration = Duration::from_secs(5);

    /// Adds a reading, and with it a column if that is due.
    pub fn take(&mut self, reading: &Reading) {
        let since = |last| reading.taken.saturating_duration_since(last);
        let since = self.last.map(since);
        if since.is_some_and(|since| since > Self::GAP) {
            self.loads.clear();
            self.open = <[Load; 2]>::default();
        }
        for (open, cores) in self.open.iter_mut().zip([&reading.upper, &reading.lower]) {
            let both = total(cores).and_then(|load| open.combine(load));
            *open = both.unwrap_or(*open);
        }
        if since.is_some_and(|since| since < Self::APART) {
            return;
        }
        let open = std::mem::take(&mut self.open);
        let percent = |load: Load| u8::try_from(load.percent()).unwrap_or(100);
        if self.loads.len() == Self::MOST {
            self.loads.pop_front();
        }
        self.loads.push_back(open.map(percent));
        self.last = Some(reading.taken);
    }

    /// The loads there are, oldest first.
    pub fn loads(&self) -> impl ExactSizeIterator<Item = [u8; 2]> {
        self.loads.iter().copied()
    }
}

/// The load of these cores together.
pub(crate) fn total<'a>(cores: impl IntoIterator<Item = &'a CoreReading>) -> Option<Load> {
    let mut cores = cores.into_iter();
    cores.try_fold(Load::default(), |sum, core| sum.combine(core.load))
}

/// Meter state copied while holding the lock.
#[derive(Clone, Debug, Default)]
pub struct BenchView {
    /// Last interval, if one was available.
    pub reading: Option<Reading>,
    /// Newer loads, only while the core map is open.
    pub pulse: Option<Pulse>,
    /// The program in front, only while the core map is open.
    pub front: Option<Front>,
    /// What takes the most apart from the program of the title, only while
    /// the core map says so.
    pub busiest: Option<Busy>,
    /// The loads of the last minute.
    pub past: Past,
    /// Debounced verdict.
    pub monitor: Monitor,
    /// Taskbar and system colours.
    pub appearance: Appearance,
    /// Last request to place again.
    pub fix: Fix,
    // Replies come in request order, including ones we stopped waiting for.
    expired: usize,
}

/// A request stays pending until the engine has checked the result.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Fix {
    /// Ready to ask.
    #[default]
    Idle,
    /// Waiting for readback.
    Asked {
        /// When the button was pressed.
        since: Instant,
        /// What it said.
        what: Repair,
    },
    /// The change was not confirmed.
    Failed {
        /// The program the button named.
        name: String,
        /// The reason for each process it was not confirmed for.
        whys: Vec<(ProcessKey, String)>,
    },
}

impl Fix {
    /// A request that failed as a whole.
    pub fn failed(what: &Repair, why: &str) -> Self {
        let all = what.offenders.iter();
        Self::Failed {
            name: what.name.clone(),
            whys: all.map(|process| (*process, why.to_owned())).collect(),
        }
    }
}

impl BenchView {
    /// Ask only for the processes shown on the button the user pressed.
    pub fn begin(&mut self, button: &Repair, now: Instant) -> bool {
        if !button.enabled || compose(&Status::Running, self, now).repair.as_ref() != Some(button) {
            return false;
        }
        self.fix = Fix::Asked {
            since: now,
            what: button.clone(),
        };
        true
    }

    fn fail(&mut self, why: &str) {
        if let Fix::Asked { what, .. } = std::mem::take(&mut self.fix) {
            self.fix = Fix::failed(&what, why);
        }
    }

    /// What to say of the last request, beside the button there is now.
    fn failure(&self, button: Option<&Repair>) -> Option<String> {
        let Fix::Failed { name, whys } = &self.fix else {
            return None;
        };
        let Some(button) = button else {
            let (_, why) = whys.first()?;
            return Some(format!("Not confirmed: {why} ({name})"));
        };
        // Not what went wrong with a program that the button is not about.
        let mut whys = whys.iter();
        let (_, why) = whys.find(|(process, _)| button.offenders.contains(process))?;
        Some(format!("Not confirmed: {why}"))
    }

    /// The engine did not accept the request.
    pub fn refused(&mut self) -> &'static str {
        let why = "corelane could not take that just now";
        self.fail(why);
        why
    }

    /// Let the user try again after five seconds without an answer.
    pub fn expire(&mut self, now: Instant) -> Option<&'static str> {
        if let Fix::Asked { since, .. } = self.fix
            && now.saturating_duration_since(since) > Duration::from_secs(5)
        {
            self.expired = self.expired.saturating_add(1);
            let why = "corelane did not answer";
            self.fail(why);
            return Some(why);
        }
        None
    }

    /// Record the first failure for the log, or retire the verified alert.
    pub fn answer(&mut self, results: &[Reasserted]) -> Option<String> {
        if self.expired != 0 {
            self.expired -= 1;
            return None;
        }
        let Fix::Asked { what, .. } = &self.fix else {
            return None;
        };
        if results.is_empty() {
            let why = "nothing to change";
            self.fail(why);
            return Some(why.into());
        }
        let why = |r: &Reasserted| match r.outcome {
            Reassertion::Verified => None,
            Reassertion::Failed(e) => Some((r.process, e.to_string())),
            Reassertion::NoTarget => Some((r.process, "nothing to change".into())),
            Reassertion::Differs => Some((r.process, "the cores read back differ".into())),
        };
        let whys: Vec<_> = results.iter().filter_map(why).collect();
        let first = whys.first().map(|(_, why)| why.clone());
        self.fix = if first.is_some() {
            let (failed, asked) = (whys.len(), what.offenders.len());
            // Then the name is how many there were.
            let some = what.owner == Owner::Apps && failed < asked;
            let name = if some {
                format!("{failed} of {}", what.name)
            } else {
                what.name.clone()
            };
            Fix::Failed { name, whys }
        } else {
            let game = self.reading.as_ref().and_then(|r| r.game.as_ref());
            let (alert, sets) = match what.owner {
                Owner::Apps => (Alert::Contention, game.map(|game| &game.app_sets)),
                Owner::Game => (Alert::Spill, game.map(|game| &game.game_sets)),
            };
            // By now it may be about another program, which this did not move.
            let mut now = sets.into_iter().flat_map(Assignment::offenders);
            if now.all(|one| what.offenders.contains(&one.process)) {
                self.monitor.repaired(alert);
            }
            Fix::Idle
        };
        first
    }

    /// Forget a visible error on closing the map. A pending request lives on.
    pub fn dismiss(&mut self) {
        if matches!(self.fix, Fix::Failed { .. }) {
            self.fix = Fix::Idle;
        }
    }

    /// A new engine cannot answer requests left with the previous one.
    pub fn reset_requests(&mut self) {
        self.expired = 0;
        self.fix = Fix::Idle;
    }
}

/// The single repair offered for a live alert.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repair {
    /// Whose defaults are wrong.
    pub owner: Owner,
    /// The cores it says they belong on.
    pub cores: &'static str,
    /// The program named in the text, which gives way first when the text
    /// is too long.
    pub name: String,
    /// Only the processes responsible for the extra marks.
    pub offenders: Vec<ProcessKey>,
    /// False while an answer is outstanding.
    pub enabled: bool,
}

impl Repair {
    /// The button text with the whole name.
    pub fn label(&self) -> String {
        self.text(&self.name)
    }

    /// The button text for a program name, whole or shortened.
    pub fn text(&self, name: &str) -> String {
        match self.owner {
            Owner::Apps => format!("Move {name} to {}", self.cores),
            Owner::Game => format!("Keep {name} on {}", self.cores),
        }
    }
}

/// What the groups of cores are called. They are named after what the
/// processor has there, because that is what they are chosen by, whatever
/// the configuration puts on them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Names {
    /// Where the main programs belong.
    home: &'static str,
    /// The other one.
    other: &'static str,
    /// The other one at the start of a sentence.
    first: &'static str,
}

impl Names {
    /// The upper and the lower group, at the start of a sentence.
    fn banks(split: Option<Split>) -> [&'static str; 2] {
        match split {
            Some(Split::Hybrid) => ["P cores", "E cores"],
            // Without a split there are no alerts to name them in.
            Some(Split::Cache) | None => ["V-Cache cores", "Freq cores"],
        }
    }

    fn of(split: Option<Split>, home: Home) -> Self {
        let [upper, lower] = Self::banks(split);
        let (home, first) = match home {
            Home::Upper | Home::Both => (upper, lower),
            Home::Lower => (lower, upper),
        };
        let inside = |name| {
            if name == "Freq cores" {
                "freq cores"
            } else {
                name
            }
        };
        Self {
            home: inside(home),
            other: inside(first),
            first,
        }
    }
}

fn repair(scene: &Scene, game: &GameReading, fix: &Fix, names: Names) -> Option<Repair> {
    let (owner, cores, name, sets) = match scene.finding {
        Finding::Alert(Alert::Contention) => {
            let name = game.app_sets.source()?;
            (Owner::Apps, names.other, name, &game.app_sets)
        }
        Finding::Alert(Alert::Spill) if !game.game_sets.offenders().is_empty() => {
            let name = scene.title.clone();
            (Owner::Game, names.home, name, &game.game_sets)
        }
        _ => return None,
    };
    Some(Repair {
        owner,
        cores,
        name,
        offenders: sets.offenders().iter().map(|o| o.process).collect(),
        enabled: !matches!(fix, Fix::Asked { .. }),
    })
}

impl BenchView {
    /// Nothing is measured any more: what was live ended now, and is not
    /// taken for live when measuring starts again.
    pub fn rest(&mut self) {
        self.reading = None;
        self.front = None;
        self.busiest = None;
        self.past = Past::default();
        self.pulse = None;
        self.monitor.fixed();
    }

    /// Nothing is placed any more, so nothing is judged: what was live
    /// ended now. The cores are still measured.
    pub fn pause(&mut self) {
        self.monitor.fixed();
    }
}

/// Which process class a mark belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// A main program and its children.
    Game,
    /// Programs moved out of its way.
    Apps,
}

/// One row of permissions, in physical core order.
#[derive(Clone, Debug)]
pub struct Mark {
    /// Which symbol to use.
    pub owner: Owner,
    /// Whether these are unexpected defaults.
    pub extra: bool,
    /// Which cells to light.
    pub cells: Vec<bool>,
}

/// One row of loads and the marks under it.
#[derive(Clone, Debug)]
pub struct Bank {
    /// Name of this group.
    pub name: &'static str,
    /// Load and parking in physical order.
    pub cores: Vec<CoreReading>,
    /// The bars of these cores, the same on both surfaces.
    pub levels: Vec<Level>,
    /// Whether the live alert concerns this group.
    pub alert: bool,
    /// Assigned first, extra second.
    pub marks: Vec<Mark>,
}

/// All the data to display for one frame.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // Each says something of its own.
pub struct Scene {
    /// Status for the static looks.
    pub status: Status,
    /// Theme of both surfaces.
    pub appearance: Appearance,
    /// The skin of both surfaces.
    pub look: Look,
    /// Whether to use the larger letters, if the skin has two sizes.
    pub large: bool,
    /// What is wrong with the file of the skin.
    pub flaw: Option<String>,
    /// What the window LOGS tells while it is open, the newest first: when,
    /// what, and whether something went wrong.
    pub logs: Vec<(String, String, bool)>,
    /// Whether something went wrong that nobody has seen there.
    pub unseen: bool,
    /// First line.
    pub title: String,
    /// What the map has for it: a program by what it calls itself or, if that
    /// is not known, by its file.
    pub song: String,
    /// The file of the program, if that is not the song already.
    pub file: Option<String>,
    /// Reason for stopping.
    pub subtitle: Option<String>,
    /// Tooltip and window verdict.
    pub verdict: Option<String>,
    /// Which badge to show.
    pub finding: Finding,
    /// The button that puts right what the verdict says, if corelane can.
    pub repair: Option<Repair>,
    /// An unsuccessful request, even if its process exited.
    pub failure: Option<String>,
    /// Whether a main program is running, even if time is missing.
    pub playing: bool,
    /// Whether the title is the program in front, for want of a main one.
    pub front: bool,
    /// Where the program of the title runs, and how much of that it takes.
    pub usage: Option<Usage>,
    /// When the program of the title was started, as [`GameReading::since`] counts.
    pub since: u64,
    /// How long it has been running, once [`Scene::time`] was told.
    pub played: Option<Duration>,
    /// The program that takes the most apart from that one.
    pub busiest: Option<Busy>,
    /// The mean load of the whole processor.
    pub load: Option<Load>,
    /// The loads of the last minute.
    pub past: Past,
    /// What part of the stripe to fill.
    pub share: Option<Share>,
    /// Upper then lower, or all.
    pub banks: Vec<Bank>,
}

/// What there is to say while no main program runs.
const NO_MAIN: &str = "No main program";

/// What an alert says of the main programs. Who else is on their cores is not
/// known. The ones that could be are named, and a button is about them.
fn issue(alert: Alert, names: Names, game: &GameReading) -> String {
    match alert {
        Alert::Parked => format!("{} parked", names.first),
        Alert::Spill => format!("{} on {}", game.title(), names.other),
        Alert::Contention => match game.app_sets.source() {
            Some(name) => format!("{name} may use {}", names.home),
            None => format!("Other work on {}", names.home),
        },
    }
}

/// The marks of a bank: its number and its cores.
fn marks(
    game: Option<&GameReading>,
    usage: Option<Usage>,
    (bank, cores): (usize, &[CoreReading]),
    finding: Finding,
) -> Vec<Mark> {
    let mut marks = Vec::new();
    let mut mark = |owner, extra: bool, cells: Vec<bool>| {
        if cells.contains(&true) {
            marks.push(Mark {
                owner,
                extra,
                cells,
            });
        }
    };
    let aside = game.is_some_and(|game| Some(bank) == game.aside.bank());
    // What the main program has on the wrong bank, while that is a problem.
    let astray = game.and_then(|game| match (&game.game_sets, finding) {
        (Assignment::Known { extra, .. }, Finding::Alert(Alert::Spill)) if aside => {
            Some(extra.clone())
        }
        _ => None,
    });
    // Where the program of the title may run, if that is not everywhere. The
    // one in front is marked like a main one.
    if let Some(to) = usage.and_then(|usage| usage.cores) {
        let extra = |at| astray.as_ref().and_then(|extra| extra.get(at)) == Some(&true);
        let cells: Vec<_> = cores
            .iter()
            .enumerate()
            .map(|(at, core)| to.has(core.number) && !extra(at))
            .collect();
        mark(Owner::Game, false, cells);
    }
    let apart = game.and_then(|game| game.apart);
    if let Some(Assignment::Known {
        assigned, extra, ..
    }) = game.map(|game| &game.app_sets)
    {
        if aside && apart.is_none() {
            // Not what a program on parts of both banks may use as well.
            let theirs = game.filter(|game| game.home == Home::Both);
            let theirs = theirs.and_then(|game| game.usage?.cores);
            let free = |core: &CoreReading| !theirs.is_some_and(|cores| cores.has(core.number));
            let cells = assigned.iter().zip(cores);
            let cells = cells.map(|(lit, core)| *lit && free(core)).collect();
            mark(Owner::Apps, false, cells);
        } else if finding == Finding::Alert(Alert::Contention) {
            mark(Owner::Apps, true, extra.clone());
        }
    }
    // Beside a main program on parts of both banks, they have the rest of
    // both.
    if let Some(apart) = apart {
        let cells = cores.iter().map(|core| apart.has(core.number)).collect();
        mark(Owner::Apps, false, cells);
    }
    if let Some(extra) = astray {
        mark(Owner::Game, true, extra);
    }
    marks
}

/// The time since 1601, from where Windows counts.
pub(crate) fn since_1601(now: SystemTime) -> Option<Duration> {
    const TO_1970: Duration = Duration::from_hours(134_774 * 24);
    let since = now.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    Some(since + TO_1970)
}

impl Scene {
    /// Accessible window title, with the program called as the map does.
    pub fn summary(&self, turned: Turned) -> String {
        // The file of a program in front is not cut off there.
        let name = if self.front { &self.song } else { &self.title };
        let (name, file) = turned.title(name, self.file.as_deref());
        let more = self.verdict.as_deref().or(self.subtitle.as_deref());
        // Beside the window of an installed corelane it says which one it is.
        let brand = cfg!(all(feature = "demo", not(test))).then_some(BRAND);
        let parts = [brand, Some(name), file, more];
        parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    /// Works out how long the game has been running.
    pub fn time(&mut self, now: SystemTime) {
        self.played = since_1601(now)
            .filter(|_| self.playing || self.front)
            .and_then(|now| now.checked_sub(Duration::from_secs(self.since / 10_000_000)));
    }

    /// Puts the bars in motion, for the icon and the core map alike. Loads
    /// newer than the reading are used while they last.
    pub fn animate(&mut self, spectrum: &mut Spectrum, pulse: Option<&Pulse>, now: Instant) {
        let fresh = pulse.filter(|p| {
            now.saturating_duration_since(p.taken) <= Duration::from_millis(500)
                && p.loads.len() == self.banks.len()
                && p.loads
                    .iter()
                    .zip(&self.banks)
                    .all(|(loads, bank)| loads.len() == bank.cores.len())
        });
        let loads = fresh.map_or_else(
            || {
                let loads = |b: &Bank| b.cores.iter().map(|c| c.load).collect();
                self.banks.iter().map(loads).collect()
            },
            |p| p.loads.clone(),
        );
        for (bank, levels) in self.banks.iter_mut().zip(spectrum.follow(&loads, now)) {
            bank.levels = levels;
        }
    }

    fn game(&mut self, game: &GameReading, monitor: &Monitor, names: Names) {
        self.playing = true;
        self.since = game.since;
        self.usage = game.usage;
        self.title = game.title();
        self.song = game.files();
        if game.home == Home::Both {
            return;
        }
        self.finding = match monitor.shown() {
            Finding::None => Finding::Unclear(Why::Inconclusive),
            Finding::Kept
                if !matches!(game.game_sets, Assignment::Known { .. })
                    || game.app_sets == Assignment::Unknown
                    || game.g.is_none() =>
            {
                Finding::Unclear(Why::Inconclusive)
            }
            other => other,
        };
        self.verdict = Some(match self.finding {
            Finding::Kept => format!("At least 90% of its CPU time on {}", names.home),
            Finding::Alert(alert) => issue(alert, names, game),
            Finding::Unclear(Why::GameUnrestricted) => "Not held to its cores".into(),
            Finding::Unclear(Why::AppsUnknown) => "App assignments unknown".into(),
            Finding::Unclear(Why::OthersBusy) => format!("{} too busy to tell", names.first),
            Finding::Unclear(Why::Inconclusive) | Finding::None => "Placement unclear".into(),
        });
    }
}

/// Composes a frame, discarding measurements more than three seconds old.
pub fn compose(status: &Status, bench: &BenchView, now: Instant) -> Scene {
    let title = match status {
        Status::Starting => "Starting",
        Status::Paused => "Paused",
        Status::Stopped(_) => "Stopped",
        Status::Running => "Running",
    };
    let mut scene = Scene {
        status: status.clone(),
        appearance: bench.appearance,
        look: *BuiltIn::default().look(),
        large: true,
        flaw: None,
        logs: Vec::new(),
        unseen: false,
        title: title.into(),
        song: title.into(),
        file: None,
        subtitle: match status {
            Status::Stopped(why) => why.lines().next().map(corelane_core::text::plain),
            _ => None,
        },
        verdict: None,
        finding: Finding::None,
        repair: None,
        failure: None,
        playing: false,
        front: false,
        usage: None,
        since: 0,
        played: None,
        busiest: None,
        load: None,
        past: Past::default(),
        share: None,
        banks: Vec::new(),
    };
    let running = *status == Status::Running;
    // During a pause only the cores are shown. Nothing is placed, so there
    // is nothing to say about a main program.
    if !running && *status != Status::Paused {
        return scene;
    }
    let monitor = &bench.monitor;
    let Some(reading) = bench
        .reading
        .as_ref()
        .filter(|r| now.saturating_duration_since(r.taken) <= Duration::from_secs(3))
    else {
        return scene;
    };
    let [upper, lower] = match reading.split {
        Some(_) => Names::banks(reading.split),
        None => ["All cores", ""],
    };
    let game = reading.game.as_ref().filter(|_| running);
    if let Some(game) = game {
        scene.share = reading.share();
        let names = Names::of(reading.split, game.home);
        scene.game(game, monitor, names);
        scene.repair = repair(&scene, game, &bench.fix, names);
    } else if running {
        NO_MAIN.clone_into(&mut scene.title);
        NO_MAIN.clone_into(&mut scene.song);
        if let Some(front) = &bench.front {
            scene.title.clone_from(&front.name);
            scene.song.clone_from(&front.file);
            if let Some(about) = &front.about {
                scene.title.clone_from(about);
                scene.song.clone_from(about);
                scene.file = Some(front.file.clone());
            }
            scene.since = front.since;
            scene.usage = front.usage;
            scene.front = true;
        }
    }
    scene.load = total(reading.upper.iter().chain(&reading.lower));
    scene.past = bench.past.clone();
    if running {
        scene.busiest.clone_from(&bench.busiest);
        scene.failure = bench.failure(scene.repair.as_ref());
    }
    for (i, (name, cores)) in [(upper, &reading.upper), (lower, &reading.lower)]
        .into_iter()
        .enumerate()
    {
        if name.is_empty() {
            continue;
        }
        scene.banks.push(Bank {
            name,
            cores: cores.clone(),
            levels: cores.iter().map(|c| Level::of(c.load)).collect(),
            alert: matches!(
                (scene.finding, game),
                (Finding::Alert(alert), Some(game)) if alert.bank(game.home) == i
            ),
            marks: marks(game, scene.usage, (i, cores), scene.finding),
        });
    }
    scene
}

/// The shell field is cut at a UTF-16 character boundary by [`crate::wide::field`].
pub fn tooltip(scene: &Scene) -> String {
    if scene.status != Status::Running {
        return model::tooltip(&scene.status);
    }
    // It is about what corelane does. The program in front is on the map.
    let title = if scene.front { NO_MAIN } else { &scene.title };
    let mut tip = format!("{BRAND}: {title}");
    if let Some(text) = &scene.verdict {
        tip.push_str(" · ");
        tip.push_str(text);
    }
    tip
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::flyout::{self, Interaction, Measure, Pattern, Style, View};
    use crate::icon::{self, Bars, Picture, Rows, Stripe};
    use crate::wide::field;
    use corelane_core::meter::{Bounds, Cores, Load};
    use corelane_core::topology::Cpus;

    pub(crate) fn reading() -> Reading {
        let known = Assignment::Known {
            assigned: vec![true; 8],
            extra: vec![false; 8],
            offenders: vec![],
        };
        let bank = |first: u8| {
            (0..8).map(move |i| CoreReading {
                number: first + i,
                load: Load { busy: 1, total: 2 },
                parked: false,
            })
        };
        Reading {
            taken: Instant::now(),
            split: Some(Split::Cache),
            upper: bank(0).collect(),
            lower: bank(8).collect(),
            game: Some(GameReading {
                home: Home::Upper,
                shared: false,
                aside: Home::Lower,
                root: None,
                name: "Game".into(),
                file: "Game.exe".into(),
                more: 0,
                since: 0,
                g: Some(100),
                usage: Some(Usage {
                    cpus: Cpus::of(0..16).unwrap(),
                    cores: Some(Cores::of(0..8)),
                    load: Some(Load {
                        busy: 46,
                        total: 200,
                    }),
                }),
                x: None,
                a: Bounds { min: 100, max: 100 },
                b: Bounds { min: 5, max: 5 },
                game_sets: known.clone(),
                app_sets: known,
                apart: None,
            }),
        }
    }

    pub(crate) fn take(bench: &mut BenchView, r: Reading) {
        for _ in 0..3 {
            bench.monitor.take(&r);
        }
        bench.reading = Some(r);
    }

    pub(crate) fn frame(r: Reading) -> Scene {
        let mut bench = BenchView::default();
        take(&mut bench, r);
        compose(&Status::Running, &bench, Instant::now())
    }

    #[test]
    fn static_states_and_old_readings() {
        let r = reading();
        let now = r.taken + Duration::from_secs(4);
        let bench = BenchView {
            reading: Some(r),
            ..Default::default()
        };
        for (status, title, picture) in [
            (Status::Starting, "Starting", Picture::Lanes),
            (Status::Paused, "Paused", Picture::Pause),
            (
                Status::Stopped("Bad file\nMore".into()),
                "Stopped · Bad file",
                Picture::Stop,
            ),
            (Status::Running, "Running", Picture::Lanes),
        ] {
            let scene = compose(&status, &bench, now);
            assert_eq!(scene.summary(Turned::default()), title);
            assert_eq!(icon::picture(&scene), picture);
            if status == Status::Running {
                assert_eq!(tooltip(&scene), "corelane: Running");
            } else {
                assert_eq!(tooltip(&scene), model::tooltip(&status));
            }
        }
    }

    #[test]
    fn playing_on_two_banks_or_one_and_then_leaving() {
        let mut r = reading();
        let scene = frame(r.clone());
        assert_eq!(
            scene.summary(Turned::default()),
            "Game · At least 90% of its CPU time on V-Cache cores"
        );
        assert_eq!(scene.banks.last().unwrap().name, "Freq cores");
        assert!(!scene.banks.first().unwrap().marks.first().unwrap().extra);
        assert!(matches!(
            icon::picture(&scene),
            Picture::Bars(Bars {
                stripe: Some(Stripe::Share { on: 95, of: 100 }),
                ..
            })
        ));
        r.split = Some(Split::Hybrid);
        r.game.as_mut().unwrap().more = 1;
        let scene = frame(r.clone());
        assert_eq!(scene.banks.last().unwrap().name, "E cores");
        let mut hybrid = contention(1);
        hybrid.split = Some(Split::Hybrid);
        let mut bench = BenchView::default();
        take(&mut bench, hybrid);
        let show = |b: &BenchView| compose(&Status::Running, b, Instant::now());
        let label = show(&bench).repair.unwrap().label();
        assert_eq!(label, "Move Render to E cores");
        assert_eq!(
            tooltip(&scene),
            "corelane: Game +1 · At least 90% of its CPU time on P cores"
        );
        r.split = None;
        r.game.as_mut().unwrap().home = Home::Both;
        let scene = frame(r.clone());
        assert_eq!(scene.summary(Turned::default()), "Game +1");
        assert_eq!(scene.banks.first().unwrap().name, "All cores");
        assert!(matches!(
            icon::picture(&scene),
            Picture::Bars(Bars {
                rows: Rows::One(_),
                ..
            })
        ));
        r.game = None;
        let scene = frame(r);
        assert_eq!(scene.summary(Turned::default()), "No main program");
        assert!(matches!(
            icon::picture(&scene),
            Picture::Bars(Bars { stripe: None, .. })
        ));
    }

    #[test]
    fn uncertain_placement_hides_only_affected_rows() {
        let mut r = reading();
        r.game.as_mut().unwrap().app_sets = Assignment::Unknown;
        let scene = frame(r.clone());
        assert_eq!(
            scene.summary(Turned::default()),
            "Game · App assignments unknown"
        );
        assert_eq!(scene.banks.last().unwrap().marks.len(), 0);
        assert_eq!(scene.banks.first().unwrap().marks.len(), 1);
        r.game.as_mut().unwrap().game_sets = Assignment::Unrestricted;
        assert_eq!(
            frame(r.clone()).summary(Turned::default()),
            "Game · Not held to its cores"
        );
        r.game.as_mut().unwrap().g = None;
        let scene = frame(r);
        assert_eq!(scene.summary(Turned::default()), "Game · Placement unclear");
        assert!(matches!(
            icon::picture(&scene),
            Picture::Bars(Bars {
                stripe: Some(Stripe::Missing),
                ..
            })
        ));
    }

    #[test]
    fn an_alert_is_gone_when_it_is_over() {
        let mut bench = BenchView::default();
        let mut r = reading();
        let game = r.game.as_mut().unwrap();
        game.a = Bounds { min: 80, max: 80 };
        game.b = Bounds { min: 20, max: 20 };
        take(&mut bench, r);
        let show = |b: &BenchView| compose(&Status::Running, b, Instant::now());
        let mut scene = show(&bench);
        assert!(scene.banks.last().unwrap().alert);
        assert_eq!(tooltip(&scene), "corelane: Game · Game on freq cores");
        scene.title = "x".repeat(150);
        let tip = field::<128>(&tooltip(&scene));
        assert_eq!(tip.iter().position(|v| *v == 0), Some(127));
        take(&mut bench, reading());
        let scene = show(&bench);
        assert!(scene.banks.iter().all(|b| !b.alert));
        assert_eq!(scene.finding, Finding::Kept);
        let mut r = reading();
        r.game = None;
        take(&mut bench, r);
        assert_eq!(tooltip(&show(&bench)), "corelane: No main program");
    }

    pub(crate) fn busy() -> Busy {
        Busy {
            name: "backup".into(),
            load: Load {
                busy: 6,
                total: 100,
            },
        }
    }

    #[test]
    fn the_whole_processor_and_the_busiest_program_are_shown() {
        let mut r = reading();
        r.upper.iter_mut().for_each(|core| core.load.busy = 0);
        let mut bench = BenchView {
            busiest: Some(busy()),
            ..BenchView::default()
        };
        take(&mut bench, r);
        let show = |status| compose(&status, &bench, Instant::now());
        let scene = show(Status::Running);
        assert_eq!(scene.load.map(Load::percent), Some(25));
        assert_eq!(scene.busiest, Some(busy()));
        // Nothing about programs during a pause.
        let scene = show(Status::Paused);
        assert_eq!(scene.load.map(Load::percent), Some(25));
        assert_eq!(scene.busiest, None);
        assert_eq!(show(Status::Starting).load, None);
    }

    #[test]
    fn the_last_minute_has_one_reading_a_second() {
        let mut r = reading();
        r.lower.iter_mut().for_each(|core| core.load.busy = 0);
        let start = r.taken;
        let mut past = Past::default();
        let mut take = |after| {
            r.taken = start + Duration::from_millis(after);
            past.take(&r);
            past.loads().len()
        };
        assert_eq!(take(0), 1);
        // One that was asked for early.
        assert_eq!(take(250), 1);
        assert_eq!(take(1000), 2);
        for second in 2..200 {
            take(second * 1000);
        }
        assert_eq!(take(200_000), Past::MOST);
        // The computer was asleep.
        assert_eq!(take(300_000), 1);
        assert_eq!(past.loads().next(), Some([50, 0]));
    }

    #[test]
    fn a_reading_that_comes_early_counts_in_the_next_column() {
        let mut r = reading();
        r.lower.clear();
        let start = r.taken;
        let mut past = Past::default();
        for (after, busy) in [(0, 0), (250, 100), (500, 100), (750, 0), (1000, 0)] {
            r.taken = start + Duration::from_millis(after);
            let load = Load { busy, total: 100 };
            r.upper.iter_mut().for_each(|core| core.load = load);
            past.take(&r);
        }
        assert_eq!(past.loads().collect::<Vec<_>>(), [[0, 0], [67, 0]]);
        // What was left over is not carried over a gap.
        r.taken = start + Duration::from_mins(1);
        past.take(&r);
        assert_eq!(past.loads().collect::<Vec<_>>(), [[0, 0]]);
    }

    #[test]
    fn a_game_has_been_running_since_it_was_started() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let mut r = reading();
        r.game.as_mut().unwrap().since = (11_644_473_600 + 1_000_000 - 111) * 10_000_000;
        let mut scene = frame(r.clone());
        scene.time(now);
        assert_eq!(scene.played, Some(Duration::from_secs(111)));
        // A clock that was put back does not count below zero.
        scene.time(now - Duration::from_secs(500));
        assert_eq!(scene.played, None);
        r.game = None;
        let mut scene = frame(r);
        scene.time(now);
        assert_eq!(scene.played, None);
    }

    pub(crate) fn front() -> Front {
        Front {
            name: "browser".into(),
            file: "browser.exe".into(),
            about: None,
            since: 11_644_473_600 * 10_000_000,
            usage: Some(Usage {
                cpus: Cpus::of(0..32).unwrap(),
                cores: None,
                load: Some(Load { busy: 1, total: 20 }),
            }),
        }
    }

    #[test]
    fn without_a_main_program_the_one_in_front_is_shown() {
        let mut bench = BenchView {
            front: Some(front()),
            ..BenchView::default()
        };
        take(&mut bench, reading());
        let show = |b: &BenchView, status| compose(&status, b, Instant::now());
        // The main program comes first.
        let scene = show(&bench, Status::Running);
        assert!(scene.playing && !scene.front);
        assert_eq!(scene.title, "Game");
        assert_eq!((scene.song.as_str(), &scene.file), ("Game.exe", &None));
        assert_eq!(scene.usage.unwrap().cpus.to_string(), "0-15");

        let mut r = reading();
        r.game = None;
        take(&mut bench, r);
        let mut scene = show(&bench, Status::Running);
        assert!(!scene.playing && scene.front);
        assert_eq!(scene.title, "browser");
        assert_eq!((scene.song.as_str(), &scene.file), ("browser.exe", &None));
        assert_eq!(scene.summary(Turned::default()), "browser.exe");
        // Once it says what it is, that comes first.
        let named = Front {
            about: Some("A Browser".into()),
            ..front()
        };
        let named = BenchView {
            front: Some(named),
            ..bench.clone()
        };
        let named = show(&named, Status::Running);
        assert_eq!(named.summary(Turned::default()), "A Browser");
        let called = |view| {
            let mut turned = Turned::default();
            turned.show(view);
            named.summary(turned)
        };
        assert_eq!(called(View::File), "browser.exe");
        assert_eq!(called(View::Both), "A Browser · browser.exe");
        assert_eq!(named.song, "A Browser");
        assert_eq!(named.file.as_deref(), Some("browser.exe"));
        assert_eq!(scene.usage, front().usage);
        scene.time(SystemTime::UNIX_EPOCH + Duration::from_secs(90));
        assert_eq!(scene.played, Some(Duration::from_secs(90)));
        // Nothing is placed or judged for it.
        assert_eq!(scene.finding, Finding::None);
        assert!(scene.share.is_none());
        assert_eq!(tooltip(&scene), "corelane: No main program");

        let scene = show(&bench, Status::Paused);
        assert_eq!((scene.title.as_str(), scene.front), ("Paused", false));
        bench.front = None;
        assert_eq!(show(&bench, Status::Running).title, "No main program");
    }

    #[test]
    fn a_pause_shows_the_cores_and_nothing_about_the_game() {
        let mut bench = BenchView::default();
        let mut r = reading();
        let game = r.game.as_mut().unwrap();
        game.a = Bounds { min: 80, max: 80 };
        game.b = Bounds { min: 20, max: 20 };
        take(&mut bench, r);
        bench.pause();
        let mut scene = compose(&Status::Paused, &bench, Instant::now());
        assert_eq!(scene.summary(Turned::default()), "Paused");
        assert!(!scene.playing && scene.share.is_none());
        assert_eq!(scene.finding, Finding::None);
        assert!(scene.repair.is_none() && scene.verdict.is_none());
        assert_eq!(scene.banks.len(), 2);
        assert!(scene.banks.iter().all(|b| b.marks.is_empty() && !b.alert));
        // The bars go on moving, and the icon still says that it is paused.
        let pulse = Pulse {
            taken: Instant::now(),
            loads: vec![vec![Load { busy: 1, total: 1 }; 8]; 2],
        };
        scene.animate(&mut Spectrum::default(), Some(&pulse), pulse.taken);
        let full = Level { bar: 15, cap: 16 };
        assert!(scene.banks.iter().all(|b| b.levels.contains(&full)));
        assert_eq!(icon::picture(&scene), Picture::Pause);
        assert_eq!(tooltip(&scene), model::tooltip(&Status::Paused));
    }

    struct NoText;
    impl Measure for NoText {
        fn size(&self, _: &str, _: Style, _: Option<i32>) -> (i32, i32) {
            (0, 0)
        }
    }

    #[test]
    fn both_surfaces_move_with_the_newest_loads() {
        let bench = BenchView {
            reading: Some(reading()),
            ..BenchView::default()
        };
        let start = bench.reading.as_ref().unwrap().taken;
        let mut spectrum = Spectrum::default();
        let mut show = |pulse: Option<&Pulse>, ms| {
            let now = start + Duration::from_millis(ms);
            let mut scene = compose(&Status::Running, &bench, now);
            scene.animate(&mut spectrum, pulse, now);
            let levels: Vec<_> = scene.banks.iter().map(|b| b.levels.clone()).collect();
            let Picture::Bars(Bars {
                rows: Rows::Two { upper, lower },
                ..
            }) = icon::picture(&scene)
            else {
                unreachable!()
            };
            assert_eq!([upper.cores, lower.cores].as_slice(), levels);
            let map = flyout::layout(&scene, 96, Interaction::default(), &NoText);
            let bars: Vec<_> = map
                .shapes
                .iter()
                .filter_map(|s| match s.pattern {
                    Pattern::Bar { level, .. } => Some(level),
                    _ => None,
                })
                .collect();
            // Once under the clock and once in the windows of the banks.
            assert_eq!(bars, [levels.concat(), levels.concat()].concat());
            *levels.first().unwrap().last().unwrap()
        };
        assert_eq!(show(None, 0).bar, 8);
        let mut pulse = Pulse {
            taken: start + Duration::from_millis(100),
            loads: vec![vec![Load { busy: 1, total: 1 }; 8]; 2],
        };
        assert_eq!(show(Some(&pulse), 100), Level { bar: 15, cap: 16 });
        // An old one gives way to the reading, and so does one for a
        // different processor.
        assert_eq!(show(Some(&pulse), 1500).bar, 8);
        pulse.taken = start + Duration::from_millis(1600);
        pulse.loads.pop();
        assert_eq!(show(Some(&pulse), 1600).bar, 8);
    }

    #[test]
    fn a_stop_ends_the_live_alert() {
        let mut bench = BenchView::default();
        let mut r = reading();
        let game = r.game.as_mut().unwrap();
        game.a = Bounds { min: 80, max: 80 };
        game.b = Bounds { min: 20, max: 20 };
        take(&mut bench, r);
        bench.rest();
        let healthy = reading();
        bench.monitor.take(&healthy);
        bench.reading = Some(healthy);
        let scene = compose(&Status::Running, &bench, Instant::now());
        assert!(!matches!(scene.finding, Finding::Alert(_)));
        assert!(scene.banks.iter().all(|b| !b.alert));
    }

    /// The same with the groups swapped, for a program on the lower one.
    fn on_lower(mut r: Reading) -> Reading {
        let game = r.game.as_mut().unwrap();
        game.home = Home::Lower;
        game.aside = Home::Upper;
        game.name = "Editor".into();
        game.usage = Some(Usage {
            cpus: Cpus::of(16..32).unwrap(),
            cores: Some(Cores::of(8..16)),
            load: None,
        });
        r
    }

    #[test]
    fn a_program_on_the_lower_group_is_checked_the_same_way() {
        let scene = frame(on_lower(reading()));
        assert_eq!(
            scene.summary(Turned::default()),
            "Editor · At least 90% of its CPU time on freq cores"
        );
        let owners = |scene: &Scene| -> Vec<Vec<(Owner, bool)>> {
            let of = |b: &Bank| b.marks.iter().map(|m| (m.owner, m.extra)).collect();
            scene.banks.iter().map(of).collect()
        };
        let (game, apps) = ((Owner::Game, false), (Owner::Apps, false));
        assert_eq!(owners(&scene), [vec![apps], vec![game]]);

        let mut astray = on_lower(reading());
        let editor = astray.game.as_mut().unwrap();
        editor.a = Bounds { min: 80, max: 80 };
        editor.b = Bounds { min: 20, max: 20 };
        let scene = frame(astray);
        assert_eq!(scene.verdict.as_deref(), Some("Editor on V-Cache cores"));
        assert_eq!(
            scene.banks.iter().map(|b| b.alert).collect::<Vec<_>>(),
            [true, false]
        );

        let scene = frame(on_lower(contention(1)));
        assert_eq!(
            scene.repair.as_ref().unwrap().label(),
            "Move Render to V-Cache cores"
        );
        assert_eq!(
            owners(&scene),
            [vec![apps], vec![game, (Owner::Apps, true)]]
        );

        let mut parked = on_lower(reading());
        parked.upper.first_mut().unwrap().parked = true;
        let scene = frame(parked);
        assert_eq!(scene.verdict.as_deref(), Some("V-Cache cores parked"));
        assert_eq!(scene.repair, None);
    }

    #[test]
    fn a_program_on_every_core_is_measured_and_not_checked() {
        let mut r = reading();
        let game = r.game.as_mut().unwrap();
        game.home = Home::Both;
        game.game_sets = Assignment::Absent;
        game.usage.as_mut().unwrap().cores = None;
        game.a = Bounds { min: 400, max: 400 };
        game.b = Bounds::default();
        // Parked cores are none of its trouble either.
        r.lower.first_mut().unwrap().parked = true;
        let scene = frame(r.clone());
        assert_eq!(scene.summary(Turned::default()), "Game");
        assert_eq!(scene.finding, Finding::None);
        assert_eq!(scene.share, Some(Share { on: 100, of: 400 }));
        assert!(scene.banks.iter().all(|b| !b.alert));
        // What was moved out of its way is still shown.
        let marks: Vec<_> = scene.banks.iter().map(|b| b.marks.len()).collect();
        assert_eq!(marks, [0, 1]);
        r.game.as_mut().unwrap().aside = Home::Upper;
        let marks: Vec<_> = frame(r.clone())
            .banks
            .iter()
            .map(|b| b.marks.len())
            .collect();
        assert_eq!(marks, [1, 0]);
        // One that somebody else holds to some cores has those marked, beside
        // what was moved out of its way.
        let game = r.game.as_mut().unwrap();
        game.aside = Home::Lower;
        game.usage.as_mut().unwrap().cores = Some(Cores::of([0, 9]));
        let only = |lit: usize| (0..8).map(|i| i == lit).collect::<Vec<_>>();
        let banks = frame(r).banks;
        let of =
            |b: &Bank| -> Vec<_> { b.marks.iter().map(|m| (m.owner, m.cells.clone())).collect() };
        assert_eq!(
            banks.iter().map(of).collect::<Vec<_>>(),
            [
                vec![(Owner::Game, only(0))],
                vec![
                    (Owner::Game, only(1)),
                    (Owner::Apps, (0..8).map(|i| i != 1).collect())
                ],
            ]
        );
        // The rest has what it leaves on its own bank as well.
        let mut r = reading();
        let game = r.game.as_mut().unwrap();
        game.home = Home::Both;
        game.usage.as_mut().unwrap().cores = Some(Cores::of(1..15));
        game.apart = Some(Cores::of([0, 15]));
        let banks = frame(r).banks;
        assert_eq!(of(&banks[0])[1], (Owner::Apps, only(0)));
        // Not what both may use.
        assert_eq!(of(&banks[1])[1], (Owner::Apps, only(7)));
        // What counts is where it may run, not what its rule asks for: a hard
        // affinity may leave less, or even the other bank.
        let marked = |cores| {
            let mut r = reading();
            r.game.as_mut().unwrap().usage.as_mut().unwrap().cores = cores;
            frame(r).banks.iter().map(of).collect::<Vec<_>>()
        };
        let apps = (Owner::Apps, vec![true; 8]);
        assert_eq!(
            marked(Some(Cores::of([3]))),
            [vec![(Owner::Game, only(3))], vec![apps.clone()]]
        );
        assert_eq!(
            marked(Some(Cores::of([9]))),
            [vec![], vec![(Owner::Game, only(1)), apps.clone()]]
        );
        assert_eq!(marked(None), [vec![], vec![apps]]);
        // One without cores there has no row.
        let mut r = reading();
        if let Assignment::Known { assigned, .. } = &mut r.game.as_mut().unwrap().app_sets {
            assigned.fill(false);
        }
        assert_eq!(frame(r).banks[1].marks.len(), 0);
    }

    #[test]
    fn extra_marks_are_those_the_repair_is_about() {
        let known = |extra: Vec<bool>| Assignment::Known {
            assigned: vec![true; 8],
            offenders: extra
                .contains(&true)
                .then(|| corelane_core::meter::Offender {
                    process: ProcessKey { pid: 4, created: 1 },
                    name: "Game".into(),
                })
                .into_iter()
                .collect(),
            extra,
        };
        let two = [vec![true; 2], vec![false; 6]].concat();
        for apps in [Assignment::Absent, known(vec![false; 8])] {
            let mut r = reading();
            let game = r.game.as_mut().unwrap();
            game.a = Bounds { min: 80, max: 80 };
            game.b = Bounds { min: 20, max: 20 };
            game.game_sets = known(two.clone());
            game.app_sets = apps;
            game.usage.as_mut().unwrap().cores = Some(Cores::of([0, 8]));
            let own = |r: &Reading| -> Vec<_> {
                let scene = frame(r.clone());
                assert_eq!(scene.repair.unwrap().label(), "Keep Game on V-Cache cores");
                let marks = &scene.banks.last().unwrap().marks;
                let own = marks.iter().filter(|m| m.owner == Owner::Game);
                own.map(|m| (m.extra, m.cells.clone())).collect()
            };
            assert_eq!(own(&r), [(true, two.clone())]);
            // A hard affinity leaves it another one there.
            let game = r.game.as_mut().unwrap();
            game.usage.as_mut().unwrap().cores = Some(Cores::of([10]));
            let third = (0..8).map(|at| at == 2).collect();
            assert_eq!(own(&r), [(false, third), (true, two.clone())]);
        }
    }

    #[test]
    fn the_cores_of_the_program_in_front_are_marked_if_it_is_held_to_some() {
        let mut r = reading();
        r.game = None;
        for split in [Some(Split::Cache), None] {
            r.split = split;
            let mut bench = BenchView::default();
            take(&mut bench, r.clone());
            let mut marks = |cores| {
                let mut front = front();
                front.usage.as_mut().unwrap().cores = cores;
                bench.front = Some(front);
                let scene = compose(&Status::Running, &bench, Instant::now());
                let lit = |m: &Mark| m.cells.iter().filter(|lit| **lit).count();
                let of = |b: &Bank| b.marks.iter().map(lit).collect::<Vec<_>>();
                scene.banks.iter().map(of).collect::<Vec<_>>()
            };
            let banks = if split.is_some() { 2 } else { 1 };
            let held = Some(Cores::of([0].into_iter().chain(8..16)));
            assert_eq!(marks(held), [vec![1], vec![8]].get(..banks).unwrap());
            assert_eq!(marks(None), vec![Vec::<usize>::new(); banks]);
        }
    }

    pub(crate) fn contention(count: u32) -> Reading {
        let mut r = reading();
        let game = r.game.as_mut().unwrap();
        game.a = Bounds { min: 150, max: 150 };
        game.app_sets = Assignment::Known {
            assigned: vec![true; 8],
            extra: vec![count > 0; 8],
            offenders: (1..=count)
                .map(|pid| corelane_core::meter::Offender {
                    process: ProcessKey {
                        pid,
                        created: u64::from(pid),
                    },
                    name: "Render".into(),
                })
                .collect(),
        };
        r
    }

    #[test]
    fn only_a_matching_live_alert_can_offer_a_repair() {
        let scene = frame(contention(1));
        assert_eq!(
            scene.verdict.as_deref(),
            Some("Render may use V-Cache cores")
        );
        let one = scene.repair.unwrap();
        let mut proven = contention(1);
        proven.game.as_mut().unwrap().x = Some(50);
        let scene = frame(proven);
        assert_eq!(
            scene.verdict.as_deref(),
            Some("Render may use V-Cache cores")
        );
        // Another one has the wrong cores now. The text and the button are
        // about the same program, whatever the alert was raised for, and also
        // while it is not sure that it is over.
        for (a, g) in [(150, Some(100)), (100, Some(100)), (150, None)] {
            let mut bench = BenchView::default();
            take(&mut bench, contention(1));
            let mut r = contention(1);
            let game = r.game.as_mut().unwrap();
            (game.a, game.g) = (Bounds { min: a, max: a }, g);
            if let Assignment::Known { offenders, .. } = &mut game.app_sets {
                offenders[0].name = "Encode".into();
            }
            bench.monitor.take(&r);
            bench.reading = Some(r);
            let scene = compose(&Status::Running, &bench, Instant::now());
            assert_eq!(scene.repair.unwrap().label(), "Move Encode to freq cores");
            assert_eq!(
                scene.verdict.as_deref(),
                Some("Encode may use V-Cache cores")
            );
        }
        assert_eq!(one.label(), "Move Render to freq cores");
        assert_eq!(one.owner, Owner::Apps);
        assert_eq!(one.offenders, [ProcessKey { pid: 1, created: 1 }]);
        assert_eq!(
            frame(contention(2)).repair.unwrap().label(),
            "Move 2 apps to freq cores"
        );
        // Nothing to press, so the map says nothing. The tip does.
        let scene = frame(contention(0));
        assert_eq!(scene.repair, None);
        assert_eq!(
            tooltip(&scene),
            "corelane: Game · Other work on V-Cache cores"
        );
        let mut r = contention(1);
        r.game.as_mut().unwrap().a = Bounds { min: 100, max: 100 };
        assert_eq!(frame(r.clone()).repair, None);
        let game = r.game.as_mut().unwrap();
        game.a = Bounds { min: 75, max: 75 };
        game.b.max = 30;
        assert_eq!(frame(r.clone()).repair, None);
        let game = r.game.as_mut().unwrap();
        std::mem::swap(&mut game.app_sets, &mut game.game_sets);
        let scene = frame(r.clone());
        assert_eq!(scene.verdict.as_deref(), Some("Game on freq cores"));
        assert_eq!(scene.repair.unwrap().label(), "Keep Game on V-Cache cores");
        r.lower.first_mut().unwrap().parked = true;
        assert_eq!(frame(r).repair, None);
    }

    fn result(outcome: Reassertion) -> Reasserted {
        Reasserted {
            process: ProcessKey { pid: 1, created: 1 },
            outcome,
        }
    }

    #[test]
    fn a_repair_that_failed_for_some_is_not_said_to_have_failed_for_all() {
        for (outcomes, name) in [
            ([Reassertion::Verified, Reassertion::Differs], "1 of 2 apps"),
            ([Reassertion::Differs, Reassertion::Differs], "2 apps"),
        ] {
            let mut bench = BenchView::default();
            take(&mut bench, contention(2));
            let now = Instant::now();
            let button = compose(&Status::Running, &bench, now).repair.unwrap();
            assert!(bench.begin(&button, now));
            assert!(bench.answer(&outcomes.map(result)).is_some());
            let text = format!("Not confirmed: the cores read back differ ({name})");
            assert_eq!(bench.failure(None), Some(text));
        }
    }

    #[test]
    fn only_a_nonempty_verified_reply_retires_the_alert() {
        use corelane_core::apply::ApplyError;
        let mut bench = BenchView::default();
        take(&mut bench, contention(1));
        let now = Instant::now();
        let button = compose(&Status::Running, &bench, now).repair.unwrap();
        let mut other = button.clone();
        other.offenders.first_mut().unwrap().created = 2;
        assert!(!bench.begin(&other, now));
        assert!(!bench.begin(&button, now + Duration::from_secs(4)));
        assert!(bench.begin(&button, now));
        assert!(!bench.begin(&button, now));
        assert_eq!(bench.refused(), "corelane could not take that just now");
        let verified = result(Reassertion::Verified);
        let differs = result(Reassertion::Differs);
        let error = ApplyError::Interfered;
        for (answers, why) in [
            (vec![], "nothing to change".to_string()),
            (
                vec![result(Reassertion::NoTarget)],
                "nothing to change".into(),
            ),
            (vec![verified, differs], "the cores read back differ".into()),
            (
                vec![result(Reassertion::Failed(error)), differs],
                error.to_string(),
            ),
        ] {
            assert!(bench.begin(&button, now));
            assert_eq!(bench.answer(&answers), Some(why.clone()));
            let failure = compose(&Status::Running, &bench, now).failure;
            assert_eq!(failure, Some(format!("Not confirmed: {why}")));
            assert_ne!(bench.monitor.shown(), Finding::None);
        }
        assert!(bench.begin(&button, now));
        bench.dismiss();
        assert_eq!(bench.answer(&[verified]), None);
        assert_eq!(bench.fix, Fix::Idle);
        assert_eq!(bench.monitor.shown(), Finding::None);
        let scene = compose(&Status::Running, &bench, now);
        assert_eq!(scene.repair, None);
        assert_ne!(scene.finding, Finding::Kept);
    }

    #[test]
    fn a_late_reply_cannot_confirm_a_retry() {
        let mut bench = BenchView::default();
        take(&mut bench, contention(1));
        let now = Instant::now();
        let button = compose(&Status::Running, &bench, now).repair.unwrap();
        assert!(bench.begin(&button, now));
        assert_eq!(bench.expire(now + Duration::from_secs(5)), None);
        let later = now + Duration::from_secs(6);
        assert_eq!(bench.expire(later), Some("corelane did not answer"));
        assert_eq!(bench.expire(later), None);
        bench.reading.as_mut().unwrap().taken = later;
        assert!(bench.begin(&button, later));
        assert_eq!(bench.answer(&[result(Reassertion::Verified)]), None);
        assert!(matches!(bench.fix, Fix::Asked { since, .. } if since == later));
        bench.reading.as_mut().unwrap().game = None;
        assert_eq!(bench.answer(&[]), Some("nothing to change".into()));
        let scene = compose(&Status::Running, &bench, later);
        assert_eq!(
            scene.failure.as_deref(),
            Some("Not confirmed: nothing to change (Render)")
        );
        // Beside a button for others it would seem to be about them.
        let failure = |count, created| {
            let mut bench = bench.clone();
            let mut r = contention(count);
            if let Assignment::Known { offenders, .. } = &mut r.game.as_mut().unwrap().app_sets {
                offenders[0].process.created = created;
            }
            take(&mut bench, r);
            let scene = compose(&Status::Running, &bench, Instant::now());
            assert!(scene.repair.is_some());
            scene.failure
        };
        let same = Some("Not confirmed: nothing to change".to_owned());
        assert_eq!(failure(1, 1), same);
        assert_eq!(failure(2, 1), same);
        assert_eq!(failure(1, 7), None);
        // A repair that worked does not hide that others are astray by now.
        let mut bench = BenchView::default();
        take(&mut bench, contention(1));
        let now = Instant::now();
        let button = compose(&Status::Running, &bench, now).repair.unwrap();
        assert!(bench.begin(&button, now));
        bench.reading = Some(contention(2));
        assert_eq!(bench.answer(&[result(Reassertion::Verified)]), None);
        assert_ne!(bench.monitor.shown(), Finding::None);
        // Each process has a reason of its own.
        let mut bench = BenchView::default();
        take(&mut bench, contention(2));
        let now = Instant::now();
        let button = compose(&Status::Running, &bench, now).repair.unwrap();
        assert!(bench.begin(&button, now));
        let differs = Reasserted {
            process: ProcessKey { pid: 2, created: 2 },
            outcome: Reassertion::Differs,
        };
        bench.answer(&[result(Reassertion::NoTarget), differs]);
        let mut r = contention(2);
        if let Assignment::Known { offenders, .. } = &mut r.game.as_mut().unwrap().app_sets {
            offenders.remove(0);
        }
        take(&mut bench, r);
        assert_eq!(
            compose(&Status::Running, &bench, now).failure.as_deref(),
            Some("Not confirmed: the cores read back differ")
        );
        bench.dismiss();
        assert_eq!(bench.fix, Fix::Idle);
    }
}
