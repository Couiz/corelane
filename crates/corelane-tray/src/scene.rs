//! One view of the latest sample for the icon, its tip and the core map.

use crate::model::{self, Status};
use crate::palette::Appearance;
use crate::spectrum::{Level, Spectrum};
use corelane_core::engine::{Reasserted, Reassertion};
use corelane_core::meter::{
    Alert, Assignment, Clock, CoreReading, Finding, Front, GameReading, Home, Load, Monitor, Past,
    Reading, Share, Split, Usage, Why,
};
use corelane_core::process::ProcessKey;
use corelane_core::skin::{BuiltIn, Look};
use std::time::{Duration, Instant, SystemTime};

/// A quick look at the cores for the moving bars, between two readings.
#[derive(Clone, Debug)]
pub struct Pulse {
    /// When it was taken.
    pub taken: Instant,
    /// Load bank by bank, in physical order.
    pub loads: Vec<Vec<Load>>,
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
    /// Debounced verdict and earlier alerts.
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
    },
    /// The reason the change was not confirmed.
    Failed(String),
}

impl BenchView {
    /// Ask only for the processes shown on the button the user pressed.
    pub fn begin(&mut self, button: &Repair, now: Instant) -> bool {
        if !button.enabled || compose(&Status::Running, self, now).repair.as_ref() != Some(button) {
            return false;
        }
        self.fix = Fix::Asked { since: now };
        true
    }

    /// The engine did not accept the request.
    pub fn refused(&mut self) -> &'static str {
        let why = "corelane could not take that just now";
        self.fix = Fix::Failed(why.into());
        why
    }

    /// Let the user try again after five seconds without an answer.
    pub fn expire(&mut self, now: Instant) -> Option<&'static str> {
        if let Fix::Asked { since } = self.fix
            && now.saturating_duration_since(since) > Duration::from_secs(5)
        {
            self.expired = self.expired.saturating_add(1);
            let why = "corelane did not answer";
            self.fix = Fix::Failed(why.into());
            return Some(why);
        }
        None
    }

    /// Record the first failure for the log, or retire the verified alert.
    pub fn answer(&mut self, results: &[Reasserted], now: Clock) -> Option<String> {
        if self.expired != 0 {
            self.expired -= 1;
            return None;
        }
        if !matches!(self.fix, Fix::Asked { .. }) {
            return None;
        }
        let failure = if results.is_empty() {
            Some("nothing to change".into())
        } else {
            results.iter().find_map(|r| match r.outcome {
                Reassertion::Verified => None,
                Reassertion::Failed(e) => Some(e.to_string()),
                Reassertion::NoTarget => Some("nothing to change".into()),
                Reassertion::Differs => Some("the cores read back differ".into()),
            })
        };
        if let Some(why) = &failure {
            self.fix = Fix::Failed(why.clone());
        } else {
            self.monitor.fixed(now);
            self.fix = Fix::Idle;
        }
        failure
    }

    /// Forget a visible error on closing the map. A pending request lives on.
    pub fn dismiss(&mut self) {
        self.monitor.dismiss();
        if matches!(self.fix, Fix::Failed(_)) {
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
    /// Button text.
    pub label: String,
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
    let (owner, cores, name, sets) = match &scene.finding {
        Finding::Alert(Alert::Contention { .. }) => {
            let name = game.app_sets.source()?;
            (Owner::Apps, names.other, name, &game.app_sets)
        }
        Finding::Alert(Alert::Spill { .. }) if !game.game_sets.offenders().is_empty() => {
            let name = scene.title.clone();
            (Owner::Game, names.home, name, &game.game_sets)
        }
        _ => return None,
    };
    let mut repair = Repair {
        owner,
        label: String::new(),
        cores,
        name,
        offenders: sets.offenders().iter().map(|o| o.process).collect(),
        enabled: !matches!(fix, Fix::Asked { .. }),
    };
    repair.label = repair.text(&repair.name);
    Some(repair)
}

impl BenchView {
    /// Nothing is measured any more: what was live ended now, and is not
    /// taken for live when measuring starts again.
    pub fn rest(&mut self, now: Clock) {
        self.reading = None;
        self.front = None;
        self.pulse = None;
        self.monitor.fixed(now);
    }

    /// Nothing is placed any more, so nothing is judged: what was live
    /// ended now. The cores are still measured.
    pub fn pause(&mut self, now: Clock) {
        self.monitor.fixed(now);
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

impl Mark {
    /// Caption beside the marks.
    pub fn label(&self) -> &'static str {
        if self.extra { "Extra" } else { "Assigned" }
    }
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
    /// Whether to show detached dashes.
    pub past: bool,
    /// Assigned first, extra second.
    pub marks: Vec<Mark>,
}

/// Text for a resolved alert.
#[derive(Clone, Debug)]
pub struct Review {
    /// Bank number.
    pub bank: usize,
    /// Local time.
    pub time: String,
    /// Short description.
    pub issue: String,
    /// Time and game for the expanded row.
    pub heading: String,
    /// What the counters showed.
    pub proof: String,
    /// Whether the alert still belongs in the tooltip.
    pub unread: bool,
}

/// All the data to display for one frame.
#[derive(Clone, Debug)]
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
    /// First line.
    pub title: String,
    /// Reason for stopping.
    pub subtitle: Option<String>,
    /// Tooltip and window verdict.
    pub verdict: Option<String>,
    /// Which badge to show.
    pub finding: Finding,
    /// Live alert with the time qualifier, if needed.
    pub note: Option<String>,
    /// Button in place of the live note.
    pub repair: Option<Repair>,
    /// An unsuccessful request, even if its process exited.
    pub failure: Option<String>,
    /// Caption of the app symbol.
    pub tag: Option<&'static str>,
    /// Whether a main program is running, even if time is missing.
    pub playing: bool,
    /// Whether the title is the program in front, for want of a main one.
    pub front: bool,
    /// Where the program of the title runs, and how much of that it takes.
    pub usage: Option<Usage>,
    /// Where the main programs belong.
    pub home: Home,
    /// When the program of the title was started, as [`GameReading::since`] counts.
    pub since: u64,
    /// How long it has been running, once [`Scene::time`] was told.
    pub played: Option<Duration>,
    /// What part of the stripe to fill.
    pub share: Option<Share>,
    /// Upper then lower, or all.
    pub banks: Vec<Bank>,
    /// Resolved alerts in bank order.
    pub history: Vec<Review>,
    /// Bank of the last resolved alert.
    pub latest: Option<usize>,
}

/// What there is to say while no main program runs.
const NO_MAIN: &str = "No main program";

fn issue(alert: &Alert, names: Names, program: &str) -> String {
    match alert {
        Alert::Parked { .. } => format!("{} parked", names.first),
        Alert::Spill { .. } => format!("{program} on {}", names.other),
        Alert::Contention { source, .. } => format!(
            "{} on {}",
            source.as_deref().unwrap_or("Other work"),
            names.home
        ),
    }
}

fn proof(alert: &Alert, names: Names) -> String {
    let Names { home, other, .. } = names;
    match alert {
        Alert::Parked { cores: 1 } => format!("One of the {other} was parked."),
        Alert::Parked { cores } => format!("{cores} {other} were parked."),
        Alert::Spill { percent } => {
            format!("At least {percent}% of its CPU time ran on {other}.")
        }
        Alert::Contention { source, percent } => format!(
            "{} used at least {percent}% of busy time on {home}.",
            source.as_deref().unwrap_or("Other work")
        ),
    }
}

fn review(bank: usize, past: &Past, unread: bool, split: Option<Split>) -> Review {
    let names = Names::of(split, past.home);
    let time = format!("{:02}:{:02}", past.at.hour, past.at.minute);
    Review {
        bank,
        heading: format!("{time} · {}", past.game),
        time,
        issue: issue(&past.alert, names, &past.game),
        proof: proof(&past.alert, names),
        unread,
    }
}

/// The cores the program of the title is held to, if there are any in this
/// bank.
fn held(usage: Option<Usage>, cores: &[CoreReading]) -> Option<Mark> {
    let to = usage?.cores?;
    let cells: Vec<_> = cores.iter().map(|core| to.has(core.number)).collect();
    cells.contains(&true).then_some(Mark {
        owner: Owner::Game,
        extra: false,
        cells,
    })
}

fn placed(game: &GameReading, bank: usize, finding: &Finding) -> Vec<Mark> {
    let mut marks = Vec::new();
    let home = Some(bank) != game.aside.bank();
    let (own, other, owner, visitor) = if home {
        (&game.game_sets, &game.app_sets, Owner::Game, Owner::Apps)
    } else {
        (&game.app_sets, &game.game_sets, Owner::Apps, Owner::Game)
    };
    if let Assignment::Known { assigned, .. } = own {
        marks.push(Mark {
            owner,
            extra: false,
            cells: assigned.clone(),
        });
    }
    if matches!(
        (home, finding),
        (true, Finding::Alert(Alert::Contention { .. }))
            | (false, Finding::Alert(Alert::Spill { .. }))
    ) && let Assignment::Known { extra, .. } = other
        && extra.contains(&true)
    {
        marks.push(Mark {
            owner: visitor,
            extra: true,
            cells: extra.clone(),
        });
    }
    marks
}

/// The marks of a bank: its number and its cores.
fn marks(
    game: Option<&GameReading>,
    usage: Option<Usage>,
    (bank, cores): (usize, &[CoreReading]),
    finding: &Finding,
) -> Vec<Mark> {
    let mut marks = game.map_or_else(Vec::new, |game| placed(game, bank, finding));
    let Some(mark) = held(usage, cores) else {
        return marks;
    };
    if game.is_none_or(|g| g.game_sets == Assignment::Absent) {
        // The program in front, or a main one without a bank of its own.
        marks.insert(0, mark);
    } else if let Some(own) = marks.first_mut().filter(|m| m.owner == Owner::Game) {
        // A hard affinity may leave less than the CPU Sets do.
        for (lit, held) in own.cells.iter_mut().zip(&mark.cells) {
            *lit &= held;
        }
    }
    marks
}

impl Scene {
    /// Accessible window title.
    pub fn summary(&self) -> String {
        self.verdict
            .as_ref()
            .or(self.subtitle.as_ref())
            .map_or_else(
                || self.title.clone(),
                |text| format!("{} · {text}", self.title),
            )
    }

    /// Works out how long the game has been running.
    pub fn time(&mut self, now: SystemTime) {
        // From 1601, where Windows starts to count, to 1970.
        const EPOCH: Duration = Duration::from_hours(134_774 * 24);
        self.played = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .filter(|_| self.playing || self.front)
            .and_then(|now| {
                let seconds = self.since / 10_000_000;
                (now + EPOCH).checked_sub(Duration::from_secs(seconds))
            });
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

    fn game(&mut self, game: &GameReading, monitor: &Monitor, names: Names, split: bool) {
        self.playing = true;
        self.since = game.since;
        self.home = game.home;
        self.usage = game.usage;
        self.title = game.title();
        if !split {
            return;
        }
        self.tag = (game.app_sets != Assignment::Absent).then_some("Managed apps");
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
            other => other.clone(),
        };
        self.verdict = Some(match &self.finding {
            Finding::Kept => format!("At least 90% of its CPU time on {}", names.home),
            Finding::Alert(alert) => {
                let text = issue(alert, names, &self.title);
                self.note = Some(if self.history.is_empty() {
                    text.clone()
                } else {
                    format!("Now · {text}")
                });
                text
            }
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
        title: title.into(),
        subtitle: match status {
            Status::Stopped(why) => why.lines().next().map(corelane_core::text::plain),
            _ => None,
        },
        verdict: None,
        finding: Finding::None,
        note: None,
        repair: None,
        failure: None,
        tag: None,
        playing: false,
        front: false,
        usage: None,
        home: Home::default(),
        since: 0,
        played: None,
        share: None,
        banks: Vec::new(),
        history: Vec::new(),
        latest: None,
    };
    let running = *status == Status::Running;
    // During a pause only the cores are shown. Nothing is placed, so there
    // is nothing to say about a main program.
    if !running && *status != Status::Paused {
        return scene;
    }
    let monitor = &bench.monitor;
    scene.latest = monitor.latest();
    scene.history = (0..2)
        .filter_map(|i| {
            let (past, unread) = (monitor.past(i)?, monitor.unreviewed(i));
            Some(review(i, past, unread, monitor.split()))
        })
        .collect();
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
        scene.game(game, monitor, names, reading.split.is_some());
        scene.repair = repair(&scene, game, &bench.fix, names);
        if scene.repair.is_some() {
            scene.note = None;
        }
    } else if running {
        NO_MAIN.clone_into(&mut scene.title);
        if let Some(front) = &bench.front {
            scene.title.clone_from(&front.name);
            scene.since = front.since;
            scene.usage = front.usage;
            scene.front = true;
        }
    }
    if let Fix::Failed(why) = &bench.fix
        && running
    {
        scene.failure = Some(format!("Not confirmed: {why}"));
    }
    let apart = game.filter(|_| reading.split.is_some());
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
            alert: matches!(&scene.finding,Finding::Alert(a) if a.bank(scene.home)==i),
            past: monitor.unreviewed(i),
            marks: marks(apart, scene.usage, (i, cores), &scene.finding),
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
    let mut tip = format!("corelane: {title}");
    if let Some(text) = &scene.verdict {
        tip.push_str(" · ");
        tip.push_str(text);
    }
    for past in scene.history.iter().filter(|p| p.unread) {
        tip.push_str(" · ");
        tip.push_str(&past.time);
        tip.push_str(" · ");
        tip.push_str(&past.issue);
    }
    tip
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::flyout::{self, Interaction, Measure, Pattern, Style};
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
                siblings: 2,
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
                inconsistent: false,
                game_sets: known.clone(),
                app_sets: known,
            }),
        }
    }

    pub(crate) fn take(bench: &mut BenchView, r: Reading) {
        for _ in 0..3 {
            bench.monitor.take(&r, Clock { hour: 8, minute: 5 });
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
            assert_eq!(scene.summary(), title);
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
        assert_eq!(scene.tag, Some("Managed apps"));
        assert_eq!(
            scene.summary(),
            "Game · At least 90% of its CPU time on V-Cache cores"
        );
        assert_eq!(scene.banks.last().unwrap().name, "Freq cores");
        assert_eq!(
            scene.banks.first().unwrap().marks.first().unwrap().label(),
            "Assigned"
        );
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
        let label = show(&bench).repair.unwrap().label;
        assert_eq!(label, "Move Render to E cores");
        // What is over keeps its names, though nothing is measured now.
        bench.rest(Clock { hour: 9, minute: 0 });
        let past = show(&bench).history.remove(0);
        assert_eq!(past.issue, "Other work on P cores");
        assert_eq!(
            tooltip(&scene),
            "corelane: Game +1 · At least 90% of its CPU time on P cores"
        );
        r.split = None;
        r.game.as_mut().unwrap().home = Home::Both;
        let scene = frame(r.clone());
        assert_eq!(scene.summary(), "Game +1");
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
        assert_eq!(scene.summary(), "No main program");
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
        assert_eq!(scene.summary(), "Game · App assignments unknown");
        assert_eq!(scene.banks.last().unwrap().marks.len(), 0);
        assert_eq!(scene.banks.first().unwrap().marks.len(), 1);
        r.game.as_mut().unwrap().game_sets = Assignment::Unrestricted;
        assert_eq!(frame(r.clone()).summary(), "Game · Not held to its cores");
        r.game.as_mut().unwrap().g = None;
        let scene = frame(r);
        assert_eq!(scene.summary(), "Game · Placement unclear");
        assert!(matches!(
            icon::picture(&scene),
            Picture::Bars(Bars {
                stripe: Some(Stripe::Missing),
                ..
            })
        ));
    }

    #[test]
    fn alerts_are_live_then_in_history_then_reviewed() {
        let mut bench = BenchView::default();
        let mut r = reading();
        r.game.as_mut().unwrap().a = Bounds { min: 80, max: 80 };
        take(&mut bench, r);
        let show = |b: &BenchView| compose(&Status::Running, b, Instant::now());
        let scene = show(&bench);
        assert_eq!(scene.note.as_deref(), Some("Game on freq cores"));
        assert!(scene.banks.last().unwrap().alert);
        let mut r = reading();
        r.game.as_mut().unwrap().a = Bounds { min: 150, max: 150 };
        take(&mut bench, r);
        let scene = show(&bench);
        assert_eq!(
            scene.note.as_deref(),
            Some("Now · Other work on V-Cache cores")
        );
        assert_eq!(
            tooltip(&scene),
            "corelane: Game · Other work on V-Cache cores · 08:05 · Game on freq cores"
        );
        assert_eq!(
            scene.history.first().unwrap().proof,
            "At least 20% of its CPU time ran on freq cores."
        );
        let mut r = reading();
        r.game = None;
        take(&mut bench, r);
        let mut scene = show(&bench);
        assert_eq!(
            tooltip(&scene),
            "corelane: No main program · 08:05 · Other work on V-Cache cores · 08:05 · Game on freq cores"
        );
        let past = scene.history.first().unwrap();
        assert_eq!(past.heading, "08:05 · Game");
        assert_eq!(
            past.proof,
            "Other work used at least 33% of busy time on V-Cache cores."
        );
        scene.title = "x".repeat(90);
        let tip = field::<128>(&tooltip(&scene));
        assert_eq!(tip.iter().position(|v| *v == 0), Some(127));
        bench.monitor.review();
        assert_eq!(tooltip(&show(&bench)), "corelane: No main program");
        assert!(show(&bench).banks.iter().all(|b| !b.past));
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
        assert_eq!(scene.usage.unwrap().cpus.to_string(), "0-15");

        let mut r = reading();
        r.game = None;
        take(&mut bench, r);
        let mut scene = show(&bench, Status::Running);
        assert!(!scene.playing && scene.front);
        assert_eq!(scene.title, "browser");
        assert_eq!(scene.usage, front().usage);
        scene.time(SystemTime::UNIX_EPOCH + Duration::from_secs(90));
        assert_eq!(scene.played, Some(Duration::from_secs(90)));
        // Nothing is placed or judged for it.
        assert_eq!(scene.finding, Finding::None);
        assert!(scene.share.is_none() && scene.tag.is_none());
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
        r.game.as_mut().unwrap().a = Bounds { min: 80, max: 80 };
        take(&mut bench, r);
        bench.pause(Clock { hour: 9, minute: 0 });
        let mut scene = compose(&Status::Paused, &bench, Instant::now());
        assert_eq!(scene.summary(), "Paused");
        assert!(!scene.playing && scene.share.is_none() && scene.tag.is_none());
        assert_eq!(scene.finding, Finding::None);
        assert!(scene.repair.is_none() && scene.note.is_none());
        assert_eq!(scene.banks.len(), 2);
        assert!(scene.banks.iter().all(|b| b.marks.is_empty() && !b.alert));
        assert_eq!(scene.history.first().unwrap().heading, "09:00 · Game");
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
    fn a_pause_ends_the_live_alert_at_that_time() {
        let mut bench = BenchView::default();
        let mut r = reading();
        r.game.as_mut().unwrap().a = Bounds { min: 80, max: 80 };
        take(&mut bench, r);
        bench.rest(Clock { hour: 9, minute: 0 });
        let later = Clock {
            hour: 15,
            minute: 0,
        };
        let healthy = reading();
        bench.monitor.take(&healthy, later);
        bench.reading = Some(healthy);
        let scene = compose(&Status::Running, &bench, Instant::now());
        assert!(!matches!(scene.finding, Finding::Alert(_)));
        assert!(scene.banks.iter().all(|b| !b.alert));
        let past = scene.history.first().unwrap();
        assert_eq!(past.heading, "09:00 · Game");
        assert!(past.unread);
    }

    #[test]
    fn proof_names_only_proven_work_and_counts_parked_cores() {
        let names = Names::of(Some(Split::Cache), Home::Upper);
        let alert = Alert::Contention {
            source: Some("Render".into()),
            percent: 21,
        };
        assert_eq!(issue(&alert, names, "Game"), "Render on V-Cache cores");
        assert_eq!(
            proof(&alert, names),
            "Render used at least 21% of busy time on V-Cache cores."
        );
        assert_eq!(
            issue(&Alert::Parked { cores: 1 }, names, "Game"),
            "Freq cores parked"
        );
        assert_eq!(
            proof(&Alert::Parked { cores: 1 }, names),
            "One of the freq cores was parked."
        );
        assert_eq!(
            proof(&Alert::Parked { cores: 4 }, names),
            "4 freq cores were parked."
        );
    }

    /// The same with the groups swapped, for a program on the lower one.
    fn on_lower(mut r: Reading) -> Reading {
        let game = r.game.as_mut().unwrap();
        game.home = Home::Lower;
        game.aside = Home::Upper;
        game.name = "Editor".into();
        r
    }

    #[test]
    fn a_program_on_the_lower_group_is_checked_the_same_way() {
        let scene = frame(on_lower(reading()));
        assert_eq!(
            scene.summary(),
            "Editor · At least 90% of its CPU time on freq cores"
        );
        let owners = |scene: &Scene| -> Vec<Vec<(Owner, bool)>> {
            let of = |b: &Bank| b.marks.iter().map(|m| (m.owner, m.extra)).collect();
            scene.banks.iter().map(of).collect()
        };
        let (game, apps) = ((Owner::Game, false), (Owner::Apps, false));
        assert_eq!(owners(&scene), [vec![apps], vec![game]]);

        let mut astray = on_lower(reading());
        astray.game.as_mut().unwrap().a = Bounds { min: 80, max: 80 };
        let scene = frame(astray);
        assert_eq!(scene.note.as_deref(), Some("Editor on V-Cache cores"));
        assert_eq!(
            scene.banks.iter().map(|b| b.alert).collect::<Vec<_>>(),
            [true, false]
        );

        let scene = frame(on_lower(contention(1)));
        assert_eq!(
            scene.repair.as_ref().unwrap().label,
            "Move Render to V-Cache cores"
        );
        assert_eq!(
            owners(&scene),
            [vec![apps], vec![game, (Owner::Apps, true)]]
        );

        let mut parked = on_lower(reading());
        parked.upper.first_mut().unwrap().parked = true;
        assert_eq!(frame(parked).note.as_deref(), Some("V-Cache cores parked"));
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
        assert_eq!(scene.summary(), "Game");
        assert_eq!(scene.finding, Finding::None);
        assert_eq!(scene.share, Some(Share { on: 100, of: 400 }));
        assert_eq!(scene.tag, Some("Managed apps"));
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
                vec![(Owner::Game, only(1)), (Owner::Apps, vec![true; 8])],
            ]
        );
        // Less than its CPU Sets allow.
        let mut r = reading();
        let usage = r.game.as_mut().unwrap().usage.as_mut().unwrap();
        usage.cores = Some(Cores::of([3]));
        assert_eq!(
            of(frame(r).banks.first().unwrap()),
            [(Owner::Game, only(3))]
        );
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
        let one = frame(contention(1)).repair.unwrap();
        assert_eq!(one.label, "Move Render to freq cores");
        assert_eq!(one.owner, Owner::Apps);
        assert_eq!(one.offenders, [ProcessKey { pid: 1, created: 1 }]);
        assert_eq!(
            frame(contention(2)).repair.unwrap().label,
            "Move 2 apps to freq cores"
        );
        assert_eq!(frame(contention(0)).repair, None);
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
        assert_eq!(scene.note, None);
        assert_eq!(scene.repair.unwrap().label, "Keep Game on V-Cache cores");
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
    fn only_a_nonempty_verified_reply_retires_the_alert() {
        use corelane_core::apply::ApplyError;
        let mut bench = BenchView::default();
        take(&mut bench, contention(1));
        let now = Instant::now();
        let clock = Clock {
            hour: 12,
            minute: 34,
        };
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
            assert_eq!(bench.answer(&answers, clock), Some(why.clone()));
            assert_eq!(bench.fix, Fix::Failed(why));
            assert_eq!(bench.monitor.latest(), None);
        }
        assert!(bench.begin(&button, now));
        bench.dismiss();
        assert_eq!(bench.answer(&[verified], clock), None);
        assert_eq!(bench.fix, Fix::Idle);
        assert_eq!(bench.monitor.past(0).unwrap().at, clock);
        assert_eq!(bench.monitor.shown(), &Finding::None);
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
        let clock = Clock::default();
        assert_eq!(bench.answer(&[result(Reassertion::Verified)], clock), None);
        assert_eq!(bench.fix, Fix::Asked { since: later });
        assert_eq!(bench.monitor.latest(), None);
        bench.reading.as_mut().unwrap().game = None;
        assert_eq!(bench.answer(&[], clock), Some("nothing to change".into()));
        let scene = compose(&Status::Running, &bench, later);
        assert_eq!(
            scene.failure.as_deref(),
            Some("Not confirmed: nothing to change")
        );
        bench.dismiss();
        assert_eq!(bench.fix, Fix::Idle);
    }
}
