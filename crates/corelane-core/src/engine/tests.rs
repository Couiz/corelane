//! Tests of the engine against processes that exist only in memory.

use std::cell::{Cell, RefCell};

use super::*;
use crate::apply::Released;
use crate::journal::Journal;
use crate::process::PriorityClass;
use crate::testing::{TempDir, priority_at_start};
use crate::topology::testing::{ryzen_9800x3d, ryzen_9950x3d};

/// The session the engine runs in, in these tests.
const SESSION: u32 = 1;
/// The process the engine runs in.
const OWN: u32 = 4;

const CONFIG: &str = r#"
[[rule]]
name = "game.exe"
cores = "cache"
priority = "above-normal"
game = true

[[rule]]
name = "encoder.exe"
cores = "freq:no-smt"

[[rule]]
name = "voice.exe"
cores = "all"

[background]
cores = "freq"
"#;

/// Line of the rule for `game.exe` in [`CONFIG`].
const GAME_LINE: usize = 2;

const NORMAL: Value = Value::Priority(PriorityClass::Normal);
const ABOVE: Value = Value::Priority(PriorityClass::AboveNormal);
const BELOW: Value = Value::Priority(PriorityClass::BelowNormal);

/// Processes that exist only in memory.
#[derive(Default)]
struct Fake {
    ignore_writes: Cell<bool>,
    values: RefCell<BTreeMap<(ProcessKey, Property), Value>>,
    /// Ids of processes that refuse every change.
    refusing: RefCell<BTreeSet<u32>>,
    /// What those processes refuse with, if not with
    /// [`ProcessError::Denied`].
    refusal: Cell<Option<ProcessError>>,
    /// How many of the next changes are refused, whichever process they
    /// are for.
    refuse_next: Cell<u32>,
    /// Ids that belong to something that cannot be looked at: every read
    /// of a process with such an id is denied, whether or not the process
    /// is still there.
    closed: RefCell<BTreeSet<u32>>,
}

impl Fake {
    fn get(&self, pid: u32, property: Property) -> Value {
        self.values.borrow()[&(key(pid), property)].clone()
    }

    /// Changes a value the way the user or another program would.
    fn set(&self, pid: u32, value: Value) {
        self.values
            .borrow_mut()
            .insert((key(pid), value.property()), value);
    }

    fn exit(&self, pid: u32) {
        self.values
            .borrow_mut()
            .retain(|(process, _), _| process.pid != pid);
    }
}

impl Processes for Fake {
    fn read(&self, process: ProcessKey, property: Property) -> Result<Value, ProcessError> {
        if self.closed.borrow().contains(&process.pid) {
            return Err(ProcessError::Denied);
        }
        self.values
            .borrow()
            .get(&(process, property))
            .cloned()
            .ok_or(ProcessError::Gone)
    }

    fn write(&self, process: ProcessKey, value: &Value) -> Result<(), ProcessError> {
        let mut values = self.values.borrow_mut();
        let slot = values
            .get_mut(&(process, value.property()))
            .ok_or(ProcessError::Gone)?;
        if self.refusing.borrow().contains(&process.pid) {
            return Err(self.refusal.get().unwrap_or(ProcessError::Denied));
        }
        if self.refuse_next.get() > 0 {
            self.refuse_next.set(self.refuse_next.get() - 1);
            return Err(ProcessError::Denied);
        }
        if !self.ignore_writes.get() {
            *slot = value.clone();
        }
        Ok(())
    }
}

/// A process is as old as its id is low, so that one with a lower id can
/// have started one with a higher.
fn key(pid: u32) -> ProcessKey {
    ProcessKey {
        pid,
        created: u64::from(pid) * 10,
    }
}

/// The CPU Sets a core group stands for on the processor of these tests.
fn sets(group: &str) -> Value {
    let topology = ryzen_9950x3d();
    let selection = topology.resolve(group.parse().unwrap()).unwrap();
    Value::cpu_sets(selection.ids().into_iter().map(|id| id.0))
}

/// No CPU Sets: what a process has that nobody placed.
fn anywhere() -> Value {
    Value::cpu_sets([])
}

/// The program whose executable is at `path`.
fn at(path: &str) -> Image {
    Image::Path(path.into())
}

/// An ordinary program of the user: in the engine's session, outside the
/// Windows directory.
fn program(pid: u32, name: &str) -> Facts {
    Facts {
        process: key(pid),
        // Created in the order of their ids.
        sequence: Some(u64::from(pid)),
        parent: None,
        image: Some(at(&format!(r"C:\Programs\{name}"))),
        session: Some(SESSION),
    }
}

/// A process Windows made without an executable file, as it makes the
/// virtual machine of WSL 2: known by `name` alone, and in the session of
/// the services.
fn without_file(pid: u32, name: &str) -> Facts {
    Facts {
        image: Some(Image::Name(name.into())),
        session: Some(0),
        ..program(pid, name)
    }
}

fn child_of(parent: u32, facts: Facts) -> Facts {
    Facts {
        parent: Some(parent),
        ..facts
    }
}

/// A machine for one test: its processes and the directory of the journal.
struct Machine {
    fake: Fake,
    dir: TempDir,
}

impl Machine {
    fn new(name: &str) -> Self {
        Self {
            fake: Fake::default(),
            dir: TempDir::new(name),
        }
    }

    fn applier(&self) -> Applier<&Fake> {
        let (journal, problem) = Journal::open(self.dir.path()).unwrap();
        assert_eq!(problem, None);
        Applier::new(&self.fake, journal)
    }

    /// An engine with [`CONFIG`] and nothing to recover.
    fn engine(&self) -> Engine<&Fake> {
        self.engine_with(CONFIG, &ryzen_9950x3d())
    }

    fn engine_with(&self, config: &str, topology: &Topology) -> Engine<&Fake> {
        let (engine, recovered) = Engine::new(setup(config, topology), self.applier()).unwrap();
        assert_eq!(recovered, []);
        engine
    }

    /// A process as Windows starts it: no CPU Sets, and the priority of
    /// the process that starts it if that is below normal, normal
    /// otherwise.
    fn start(&self, facts: &Facts) {
        let creator = facts
            .parent
            .and_then(|parent| self.fake.read(key(parent), Property::Priority).ok())
            .and_then(|priority| match priority {
                Value::Priority(class) => Some(class),
                Value::CpuSets(_) => None,
            });
        self.fake.set(facts.process.pid, anywhere());
        self.fake.set(
            facts.process.pid,
            Value::Priority(priority_at_start(creator)),
        );
    }

    fn cores(&self, pid: u32) -> Value {
        self.fake.get(pid, Property::CpuSets)
    }

    fn priority(&self, pid: u32) -> Value {
        self.fake.get(pid, Property::Priority)
    }
}

fn setup(config: &str, topology: &Topology) -> Setup {
    let host = Host {
        pid: OWN,
        session: SESSION,
        windows: r"C:\Windows".to_owned(),
    };
    Setup::new(Config::parse(config).unwrap(), topology, host).unwrap()
}

/// Starts a process on the machine and tells the engine.
fn run(machine: &Machine, engine: &mut Engine<&Fake>, facts: Facts) -> Vec<Notice> {
    machine.start(&facts);
    engine.started(facts).unwrap()
}

/// Ends a process on the machine and tells the engine.
fn end(machine: &Machine, engine: &mut Engine<&Fake>, pid: u32) -> Vec<Notice> {
    machine.fake.exit(pid);
    engine.exited(pid, Some(key(pid).created)).unwrap()
}

fn placed(
    facts: &Facts,
    source: Source,
    value: Value,
    outcome: Result<Applied, ApplyError>,
) -> Notice {
    Notice::Placed {
        process: facts.process,
        image: facts.image.clone(),
        source,
        value,
        outcome,
    }
}

fn released(facts: &Facts, property: Property, outcome: Released) -> Notice {
    Notice::Released {
        release: Release {
            process: facts.process,
            property,
            outcome: Ok(outcome),
        },
        image: facts.image.clone(),
    }
}

#[test]
fn a_rule_places_the_program_it_matches() {
    let machine = Machine::new("engine-rule");
    let mut engine = machine.engine();
    let encoder = program(100, "encoder.exe");

    let notices = run(&machine, &mut engine, encoder.clone());

    assert_eq!(machine.cores(100), sets("freq:no-smt"));
    assert_eq!(machine.priority(100), NORMAL);
    assert_eq!(
        notices,
        [placed(
            &encoder,
            Source::Rule { line: 8 },
            sets("freq:no-smt"),
            Ok(Applied::Changed)
        )]
    );
    assert_eq!(engine.known(), 1);

    assert_eq!(end(&machine, &mut engine, 100), []);
    assert_eq!(engine.known(), 0);
}

#[test]
fn a_rule_gives_its_priority_too() {
    let machine = Machine::new("engine-priority");
    let mut engine = machine.engine();
    let game = program(100, "game.exe");

    let notices = run(&machine, &mut engine, game.clone());

    assert_eq!(machine.cores(100), sets("cache"));
    assert_eq!(machine.priority(100), ABOVE);
    let source = Source::Rule { line: GAME_LINE };
    assert_eq!(
        notices,
        [
            placed(&game, source, sets("cache"), Ok(Applied::Changed)),
            placed(&game, source, ABOVE, Ok(Applied::Changed)),
            Notice::BackgroundOn,
        ]
    );
}

#[test]
fn a_rule_for_all_cores_leaves_the_cores_alone() {
    let machine = Machine::new("engine-all");
    let mut engine = machine.engine();
    // It has CPU Sets someone else gave it.
    let voice = program(100, "voice.exe");
    machine.start(&voice);
    machine.fake.set(100, sets("ccd1"));

    assert_eq!(engine.started(voice).unwrap(), []);
    assert_eq!(machine.cores(100), sets("ccd1"));

    // Nor is it background when a game starts.
    run(&machine, &mut engine, program(200, "game.exe"));
    assert_eq!(machine.cores(100), sets("ccd1"));
}

#[test]
fn a_rule_whose_cores_do_not_exist_here_does_nothing_at_all() {
    let machine = Machine::new("engine-inactive");
    // One core complex: no `cache`, no `freq`.
    let mut engine = machine.engine_with(CONFIG, &ryzen_9800x3d());
    let game = program(100, "game.exe");
    let other = program(101, "browser.exe");

    assert_eq!(run(&machine, &mut engine, other), []);
    assert_eq!(run(&machine, &mut engine, game), []);

    // Not even the priority, and the background has nowhere to go.
    assert_eq!(machine.priority(100), NORMAL);
    assert_eq!(machine.cores(100), anywhere());
    assert_eq!(machine.cores(101), anywhere());
    assert!(!engine.background_applies());
}

#[test]
fn a_game_brings_along_what_it_starts() {
    let machine = Machine::new("engine-tree");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(100, "game.exe"));

    let helper = child_of(100, program(110, "crash-handler.exe"));
    let notices = run(&machine, &mut engine, helper.clone());

    let source = Source::Game { line: GAME_LINE };
    assert_eq!(
        notices,
        [
            placed(&helper, source, sets("cache"), Ok(Applied::Changed)),
            placed(&helper, source, ABOVE, Ok(Applied::Changed)),
        ]
    );

    // And what that starts in turn, even without a readable path.
    let grandchild = Facts {
        image: None,
        ..child_of(110, program(120, "unreadable.exe"))
    };
    run(&machine, &mut engine, grandchild);
    assert_eq!(machine.cores(120), sets("cache"));
    assert_eq!(machine.priority(120), ABOVE);
}

#[test]
fn a_game_reported_after_what_it_started_still_brings_it_along() {
    let machine = Machine::new("engine-child-first");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    // Windows reports the game last: after what it started, and after
    // what that started in turn.
    let game = program(200, "game.exe");
    let real = child_of(200, program(210, "game-win64.exe"));
    let helper = child_of(210, program(220, "crash-handler.exe"));
    machine.start(&game);
    assert_eq!(run(&machine, &mut engine, helper.clone()), []);
    assert_eq!(run(&machine, &mut engine, real.clone()), []);

    let notices = engine.started(game.clone()).unwrap();

    // All three are placed as the game, and none of them is moved out of
    // the way of its own game first.
    let rule = Source::Rule { line: GAME_LINE };
    let started = Source::Game { line: GAME_LINE };
    assert_eq!(
        notices,
        [
            placed(&game, rule, sets("cache"), Ok(Applied::Changed)),
            placed(&game, rule, ABOVE, Ok(Applied::Changed)),
            placed(&real, started, sets("cache"), Ok(Applied::Changed)),
            placed(&real, started, ABOVE, Ok(Applied::Changed)),
            placed(&helper, started, sets("cache"), Ok(Applied::Changed)),
            placed(&helper, started, ABOVE, Ok(Applied::Changed)),
            Notice::BackgroundOn,
            placed(
                &browser,
                Source::Background,
                sets("freq"),
                Ok(Applied::Changed)
            ),
        ]
    );
    // And they count as the game when the launcher is gone.
    end(&machine, &mut engine, 200);
    end(&machine, &mut engine, 210);
    assert!(engine.background_applies());
    end(&machine, &mut engine, 220);
    assert!(!engine.background_applies());
}

#[test]
fn a_game_reported_late_takes_what_it_started_back_from_the_background() {
    let machine = Machine::new("engine-child-first-moved");
    let mut engine = machine.engine();
    // Another game is running, so what is reported ahead of its own game
    // makes room like any other program.
    run(&machine, &mut engine, program(150, "game.exe"));
    let game = program(200, "game.exe");
    let real = child_of(200, program(210, "game-win64.exe"));
    machine.start(&game);
    run(&machine, &mut engine, real.clone());
    assert_eq!(machine.cores(210), sets("freq"));

    let notices = engine.started(game).unwrap();

    let started = Source::Game { line: GAME_LINE };
    assert_eq!(
        notices[2..],
        [
            placed(&real, started, sets("cache"), Ok(Applied::Changed)),
            placed(&real, started, ABOVE, Ok(Applied::Changed)),
        ]
    );
    // What it goes back to in the end is what it had before corelane.
    engine.stop().unwrap();
    assert_eq!(machine.cores(210), anywhere());
    assert_eq!(machine.priority(210), NORMAL);
}

#[test]
fn a_game_reported_late_leaves_a_program_its_own_rule() {
    let machine = Machine::new("engine-child-first-own-rule");
    let mut engine = machine.engine();
    let game = program(200, "game.exe");
    let encoder = child_of(200, program(210, "encoder.exe"));
    let tool = child_of(210, program(220, "tool.exe"));
    machine.start(&game);
    run(&machine, &mut engine, tool);
    run(&machine, &mut engine, encoder);

    engine.started(game).unwrap();

    assert_eq!(machine.cores(210), sets("freq:no-smt"));
    assert_eq!(machine.priority(210), NORMAL);
    // Its rule does not make the encoder a game, so what it started is
    // nobody's but the background's.
    assert_eq!(machine.cores(220), sets("freq"));
    assert_eq!(machine.priority(220), NORMAL);
}

#[test]
fn a_game_reported_late_is_held_to_the_same_proof() {
    let machine = Machine::new("engine-child-first-proof");
    let mut engine = machine.engine();
    // A program that names the id of the game as its parent, but was
    // created before the game: the id was another process's then.
    let older = child_of(200, program(150, "tool.exe"));
    // One whose place among the others Windows would not give.
    let unordered = Facts {
        sequence: None,
        ..child_of(200, program(210, "helper.exe"))
    };
    run(&machine, &mut engine, older);
    run(&machine, &mut engine, unordered);

    run(&machine, &mut engine, program(200, "game.exe"));

    for pid in [150, 210] {
        assert_eq!(machine.cores(pid), sets("freq"), "process {pid}");
        assert_eq!(machine.priority(pid), NORMAL, "process {pid}");
    }

    // Nor does a game that is gone by the time it is reported bring
    // anything along.
    let machine = Machine::new("engine-child-first-gone");
    let mut engine = machine.engine();
    let real = child_of(200, program(210, "game-win64.exe"));
    run(&machine, &mut engine, real);
    engine.started(program(200, "game.exe")).unwrap();
    assert_eq!(machine.cores(210), anywhere());
    assert_eq!(machine.priority(210), NORMAL);
    assert!(!engine.background_applies());
}

#[test]
fn a_rule_of_its_own_beats_the_game_that_started_a_program() {
    let machine = Machine::new("engine-own-rule");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(100, "game.exe"));

    run(
        &machine,
        &mut engine,
        child_of(100, program(110, "encoder.exe")),
    );

    assert_eq!(machine.cores(110), sets("freq:no-smt"));
    assert_eq!(machine.priority(110), NORMAL);
    // It is not a game, so what it starts is nobody's but the background's.
    run(
        &machine,
        &mut engine,
        child_of(110, program(120, "tool.exe")),
    );
    assert_eq!(machine.cores(120), sets("freq"));
}

#[test]
fn only_games_bring_along_what_they_start() {
    let machine = Machine::new("engine-not-a-game");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(100, "encoder.exe"));

    run(
        &machine,
        &mut engine,
        child_of(100, program(110, "tool.exe")),
    );

    assert_eq!(machine.cores(110), anywhere());
}

#[test]
fn a_parent_id_that_passed_to_a_younger_process_is_not_a_parent() {
    let machine = Machine::new("engine-reused-id");
    let mut engine = machine.engine();
    // The game is younger than the program whose parent had the same id.
    run(&machine, &mut engine, program(200, "game.exe"));

    run(
        &machine,
        &mut engine,
        child_of(200, program(150, "tool.exe")),
    );

    // It is background, not the game's.
    assert_eq!(machine.cores(150), sets("freq"));
    assert_eq!(machine.priority(150), NORMAL);
}

#[test]
fn the_background_makes_room_while_a_game_runs() {
    let machine = Machine::new("engine-background");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    let chat = program(101, "chat.exe");
    assert_eq!(run(&machine, &mut engine, browser.clone()), []);
    assert_eq!(run(&machine, &mut engine, chat.clone()), []);
    assert_eq!(machine.cores(100), anywhere());
    assert!(!engine.background_applies());

    // The game starts: both move.
    let game = program(200, "game.exe");
    let notices = run(&machine, &mut engine, game);
    assert!(engine.background_applies());
    assert_eq!(
        notices[2..],
        [
            Notice::BackgroundOn,
            placed(
                &browser,
                Source::Background,
                sets("freq"),
                Ok(Applied::Changed)
            ),
            placed(
                &chat,
                Source::Background,
                sets("freq"),
                Ok(Applied::Changed)
            ),
        ]
    );
    assert_eq!(machine.cores(100), sets("freq"));
    assert_eq!(machine.cores(101), sets("freq"));

    // A program that starts meanwhile moves at once.
    let editor = program(300, "editor.exe");
    assert_eq!(
        run(&machine, &mut engine, editor.clone()),
        [placed(
            &editor,
            Source::Background,
            sets("freq"),
            Ok(Applied::Changed)
        )]
    );

    // The game exits: all three get back what they had.
    let notices = end(&machine, &mut engine, 200);
    assert!(!engine.background_applies());
    assert_eq!(
        notices,
        [
            Notice::BackgroundOff,
            released(&browser, Property::CpuSets, Released::Restored),
            released(&chat, Property::CpuSets, Released::Restored),
            released(&editor, Property::CpuSets, Released::Restored),
        ]
    );
    for pid in [100, 101, 300] {
        assert_eq!(machine.cores(pid), anywhere());
    }

    // And what starts afterwards is left where it is.
    assert_eq!(run(&machine, &mut engine, program(400, "late.exe")), []);
    assert_eq!(machine.cores(400), anywhere());
}

#[test]
fn a_game_is_running_until_the_last_process_it_started_is_gone() {
    let machine = Machine::new("engine-last-game");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(100, "browser.exe"));
    // A launcher that is the game as far as the rule goes, and the real
    // executable it starts.
    run(&machine, &mut engine, program(200, "game.exe"));
    run(
        &machine,
        &mut engine,
        child_of(200, program(210, "game-win64.exe")),
    );

    // The launcher exits; the game goes on.
    assert_eq!(end(&machine, &mut engine, 200), []);
    assert!(engine.background_applies());
    assert_eq!(machine.cores(100), sets("freq"));

    // A second game, then the end of the first.
    run(&machine, &mut engine, program(300, "game.exe"));
    assert_eq!(end(&machine, &mut engine, 210), []);
    assert!(engine.background_applies());

    assert_eq!(end(&machine, &mut engine, 300)[0], Notice::BackgroundOff);
    assert_eq!(machine.cores(100), anywhere());
}

#[test]
fn a_background_for_all_times_applies_from_the_first_process() {
    let config = r#"
[[rule]]
name = "game.exe"
cores = "cache"

[background]
cores = "freq"
when = "always"
"#;
    let machine = Machine::new("engine-always");
    let mut engine = machine.engine_with(config, &ryzen_9950x3d());
    let browser = program(100, "browser.exe");

    let notices = run(&machine, &mut engine, browser.clone());

    assert_eq!(
        notices,
        [
            Notice::BackgroundOn,
            placed(
                &browser,
                Source::Background,
                sets("freq"),
                Ok(Applied::Changed)
            ),
        ]
    );
    // The program a rule is for is not background.
    run(&machine, &mut engine, program(200, "game.exe"));
    assert_eq!(machine.cores(200), sets("cache"));
    // Nothing switches it off.
    end(&machine, &mut engine, 200);
    assert!(engine.background_applies());
    assert_eq!(machine.cores(100), sets("freq"));
}

#[test]
fn the_background_leaves_alone_what_it_must_not_touch() {
    let machine = Machine::new("engine-left-alone");
    let mut engine = machine.engine();
    let ordinary = program(100, "browser.exe");
    let own = Facts {
        process: key(OWN),
        ..program(OWN, "corelane.exe")
    };
    let service = Facts {
        session: Some(0),
        ..program(101, "updater.exe")
    };
    let system = Facts {
        image: Some(at(r"c:\WINDOWS\System32\dwm.exe")),
        ..program(102, "dwm.exe")
    };
    let launcher = Facts {
        image: Some(at(r"D:\Steam\STEAM.EXE")),
        ..program(103, "steam.exe")
    };
    let anti_cheat = program(104, "EasyAntiCheat_EOS.exe");
    let nameless = Facts {
        image: None,
        ..program(105, "unknown.exe")
    };
    let sessionless = Facts {
        session: None,
        ..program(106, "unknown.exe")
    };
    // Next to the Windows directory, not in it.
    let neighbour = Facts {
        image: Some(at(r"C:\Windows.old\tool.exe")),
        ..program(107, "tool.exe")
    };
    let everyone = [
        ordinary,
        own,
        service,
        system,
        launcher,
        anti_cheat,
        nameless,
        sessionless,
        neighbour,
    ];
    for facts in &everyone {
        run(&machine, &mut engine, facts.clone());
    }

    run(&machine, &mut engine, program(200, "game.exe"));

    let moved: Vec<u32> = everyone
        .iter()
        .map(|facts| facts.process.pid)
        .filter(|&pid| machine.cores(pid) == sets("freq"))
        .collect();
    assert_eq!(moved, [100, 107]);
    for facts in &everyone {
        let pid = facts.process.pid;
        if !moved.contains(&pid) {
            assert_eq!(machine.cores(pid), anywhere(), "process {pid}");
        }
    }
}

#[test]
fn a_rule_reaches_what_the_background_leaves_alone() {
    let machine = Machine::new("engine-rule-reaches");
    let mut engine = machine.engine();
    let service = Facts {
        session: Some(0),
        image: Some(at(r"C:\Windows\encoder.exe")),
        ..program(100, "encoder.exe")
    };

    run(&machine, &mut engine, service);

    assert_eq!(machine.cores(100), sets("freq:no-smt"));
}

#[test]
fn a_program_that_refuses_is_reported_and_not_asked_again() {
    let machine = Machine::new("engine-refused");
    let mut engine = machine.engine();
    let stubborn = program(100, "stubborn.exe");
    run(&machine, &mut engine, stubborn.clone());
    machine.fake.refusing.borrow_mut().insert(100);

    let notices = run(&machine, &mut engine, program(200, "game.exe"));
    assert_eq!(
        notices[3],
        placed(
            &stubborn,
            Source::Background,
            sets("freq"),
            Err(ApplyError::Process(ProcessError::Denied))
        )
    );
    end(&machine, &mut engine, 200);

    // The next game does not try it again, although it would now work.
    machine.fake.refusing.borrow_mut().clear();
    let notices = run(&machine, &mut engine, program(300, "game.exe"));
    assert_eq!(notices.len(), 3, "{notices:?}");
    assert_eq!(machine.cores(100), anywhere());
}

#[test]
fn a_game_that_refuses_still_counts_as_running() {
    let machine = Machine::new("engine-refusing-game");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(100, "browser.exe"));
    let game = program(200, "game.exe");
    machine.start(&game);
    machine.fake.refusing.borrow_mut().insert(200);

    let notices = engine.started(game.clone()).unwrap();

    let denied = Err(ApplyError::Process(ProcessError::Denied));
    let source = Source::Rule { line: GAME_LINE };
    assert_eq!(
        notices[..3],
        [
            placed(&game, source, sets("cache"), denied),
            placed(&game, source, ABOVE, denied),
            Notice::BackgroundOn,
        ]
    );
    assert_eq!(machine.cores(200), anywhere());
    assert_eq!(machine.cores(100), sets("freq"));
}

#[test]
fn what_someone_else_changed_meanwhile_is_left_as_it_is() {
    let machine = Machine::new("engine-foreign");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, program(200, "game.exe"));
    // The user moves the browser somewhere else while the game runs.
    machine.fake.set(100, sets("ccd0"));

    let notices = end(&machine, &mut engine, 200);

    assert_eq!(
        notices,
        [
            Notice::BackgroundOff,
            released(&browser, Property::CpuSets, Released::Foreign),
        ]
    );
    assert_eq!(machine.cores(100), sets("ccd0"));
}

#[test]
fn an_exit_without_a_creation_time_is_the_process_known_by_that_id() {
    let machine = Machine::new("engine-bare-exit");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(100, "browser.exe"));
    run(&machine, &mut engine, program(200, "game.exe"));
    machine.fake.exit(200);

    let notices = engine.exited(200, None).unwrap();

    assert_eq!(notices[0], Notice::BackgroundOff);
    assert_eq!(engine.known(), 1);
    // An id nobody has is nobody's exit.
    assert_eq!(engine.exited(999, None).unwrap(), []);
}

#[test]
fn an_exit_of_an_earlier_holder_of_an_id_does_not_end_the_later_one() {
    let machine = Machine::new("engine-stale-exit");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(200, "game.exe"));

    // The exit of a process that had the id before the game did.
    assert_eq!(engine.exited(200, Some(5)).unwrap(), []);

    assert_eq!(engine.known(), 1);
    assert!(engine.background_applies());
}

#[test]
fn an_id_that_shows_up_again_means_its_last_holder_exited_unseen() {
    let machine = Machine::new("engine-missed-exit");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(100, "browser.exe"));
    run(&machine, &mut engine, program(200, "game.exe"));
    assert!(engine.background_applies());

    // The game exited without the engine being told, and its id went to a
    // new program.
    machine.fake.exit(200);
    let successor = Facts {
        process: ProcessKey {
            pid: 200,
            created: 9000,
        },
        ..program(200, "tool.exe")
    };
    machine.fake.values.borrow_mut().extend([
        ((successor.process, Property::CpuSets), anywhere()),
        ((successor.process, Property::Priority), NORMAL),
    ]);
    let notices = engine.started(successor).unwrap();

    assert_eq!(notices[0], Notice::BackgroundOff);
    assert!(!engine.background_applies());
    assert_eq!(engine.known(), 2);
    assert_eq!(machine.cores(100), anywhere());
}

#[test]
fn a_process_reported_twice_is_placed_once() {
    let machine = Machine::new("engine-twice");
    let mut engine = machine.engine();
    let game = program(200, "game.exe");
    run(&machine, &mut engine, game.clone());

    assert_eq!(engine.started(game).unwrap(), []);
    assert_eq!(engine.known(), 1);
    // One exit is still enough.
    end(&machine, &mut engine, 200);
    assert!(!engine.background_applies());
}

#[test]
fn starting_up_places_what_is_already_running() {
    let machine = Machine::new("engine-sync");
    let mut engine = machine.engine();
    // Listed with the child first: the order Windows lists them in says
    // nothing about who started whom.
    let running = [
        child_of(200, program(210, "game-win64.exe")),
        program(100, "browser.exe"),
        program(200, "game.exe"),
        child_of(100, program(110, "browser-helper.exe")),
    ];
    for facts in &running {
        machine.start(facts);
    }

    let notices = engine.sync(running.to_vec()).unwrap();

    assert_eq!(engine.known(), 4);
    assert_eq!(machine.cores(200), sets("cache"));
    assert_eq!(machine.cores(210), sets("cache"));
    assert_eq!(machine.priority(210), ABOVE);
    assert_eq!(machine.cores(100), sets("freq"));
    assert_eq!(machine.cores(110), sets("freq"));
    // The games first, in one go, then the background in another.
    let switch = notices
        .iter()
        .position(|notice| *notice == Notice::BackgroundOn)
        .unwrap();
    assert_eq!((switch, notices.len()), (4, 7));
}

#[test]
fn syncing_again_finds_what_was_missed() {
    let machine = Machine::new("engine-resync");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    let game = program(200, "game.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, game.clone());

    // Nothing changed: nothing is done.
    assert_eq!(
        engine.sync(vec![browser.clone(), game.clone()]).unwrap(),
        []
    );

    // The game exited and an editor started, and neither was reported.
    machine.fake.exit(200);
    let editor = program(300, "editor.exe");
    machine.start(&editor);
    let notices = engine.sync(vec![editor.clone(), browser.clone()]).unwrap();

    assert_eq!(
        notices,
        // The editor is not moved only to be moved back.
        [
            Notice::BackgroundOff,
            released(&browser, Property::CpuSets, Released::Restored),
        ]
    );
    assert_eq!(engine.known(), 2);
    assert_eq!(machine.cores(100), anywhere());
    assert_eq!(machine.cores(300), anywhere());
}

#[test]
fn stopping_puts_everything_back() {
    let machine = Machine::new("engine-stop");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    let game = program(200, "game.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, game.clone());

    let notices = engine.stop().unwrap();

    assert_eq!(
        notices,
        [
            released(&browser, Property::CpuSets, Released::Restored),
            released(&game, Property::CpuSets, Released::Restored),
            released(&game, Property::Priority, Released::Restored),
        ]
    );
    assert_eq!(machine.cores(100), anywhere());
    assert_eq!(machine.cores(200), anywhere());
    assert_eq!(machine.priority(200), NORMAL);
    // Nothing is left for the next run to find.
    assert!(machine.applier().journal().is_empty());
}

#[test]
fn a_new_engine_first_undoes_what_a_dead_one_left() {
    let machine = Machine::new("engine-recover");
    let game = program(200, "game.exe");
    {
        let mut engine = machine.engine();
        run(&machine, &mut engine, game.clone());
        // Dropped without stopping, as a run that was killed.
    }
    assert_eq!(machine.cores(200), sets("cache"));

    let (engine, recovered) =
        Engine::new(setup(CONFIG, &ryzen_9950x3d()), machine.applier()).unwrap();

    let release = |property| {
        Notice::Recovered(Release {
            process: game.process,
            property,
            outcome: Ok(Released::Restored),
        })
    };
    assert_eq!(
        recovered,
        [release(Property::CpuSets), release(Property::Priority)]
    );
    assert_eq!(machine.cores(200), anywhere());
    assert_eq!(machine.priority(200), NORMAL);
    assert_eq!(engine.known(), 0);
}

#[test]
fn a_journal_that_cannot_be_written_stops_everything() {
    let machine = Machine::new("engine-journal");
    let mut engine = machine.engine();
    let game = program(200, "game.exe");
    machine.start(&game);
    // A folder where the journal's scratch file belongs.
    std::fs::create_dir(machine.dir.path().join("journal.new")).unwrap();

    assert!(matches!(engine.started(game), Err(JournalError::Io { .. })));
    // Nothing was changed that is not on record.
    assert_eq!(machine.cores(200), anywhere());
    assert_eq!(machine.priority(200), NORMAL);
}

#[test]
fn every_program_left_alone_by_name_is_a_valid_name() {
    for name in LEFT_ALONE {
        assert!(Matcher::name(name).is_ok(), "{name}");
    }
}

#[test]
fn a_windows_directory_that_is_not_a_full_path_is_refused() {
    let host = Host {
        pid: OWN,
        session: SESSION,
        windows: "Windows".to_owned(),
    };
    let config = Config::parse(CONFIG).unwrap();
    assert!(Setup::new(config.clone(), &ryzen_9950x3d(), host.clone()).is_err());
    // A separator at the end is no obstacle.
    let host = Host {
        windows: r"C:\Windows\".to_owned(),
        ..host
    };
    assert!(Setup::new(config, &ryzen_9950x3d(), host).is_ok());
}

/// What putting a value back comes to when the process will not have it.
fn not_released(facts: &Facts, property: Property, error: ProcessError) -> Notice {
    Notice::Released {
        release: Release {
            process: facts.process,
            property,
            outcome: Err(error),
        },
        image: facts.image.clone(),
    }
}

/// A process with an id that an older process of these tests has had, as
/// Windows starts it.
fn successor(machine: &Machine, pid: u32, created: u64, name: &str) -> Facts {
    let facts = Facts {
        process: ProcessKey { pid, created },
        // After everything the tests start by its id.
        sequence: Some(created),
        ..program(pid, name)
    };
    machine.fake.values.borrow_mut().extend([
        ((facts.process, Property::CpuSets), anywhere()),
        ((facts.process, Property::Priority), NORMAL),
    ]);
    facts
}

fn cores_of(machine: &Machine, facts: &Facts) -> Value {
    machine.fake.values.borrow()[&(facts.process, Property::CpuSets)].clone()
}

#[test]
fn an_exit_that_names_no_process_does_not_forget_one_that_is_alive() {
    let machine = Machine::new("engine-nameless-exit");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(200, "game.exe"));

    // The late exit of a process that had the id before the game did.
    assert_eq!(engine.exited(200, None).unwrap(), []);

    assert_eq!(engine.known(), 1);
    assert!(engine.background_applies());
    // The record of what the game had is still there to be acted on.
    engine.stop().unwrap();
    assert_eq!(machine.cores(200), anywhere());
    assert_eq!(machine.priority(200), NORMAL);
}

#[test]
fn a_start_overtaken_by_a_younger_holder_of_the_id_is_ignored() {
    let machine = Machine::new("engine-late-start");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(200, "game.exe"));

    // The late start of a process that had the id before the game did.
    let earlier = Facts {
        process: ProcessKey {
            pid: 200,
            created: 5,
        },
        ..program(200, "tool.exe")
    };
    assert_eq!(engine.started(earlier).unwrap(), []);

    assert_eq!(engine.known(), 1);
    assert!(engine.background_applies());
    engine.stop().unwrap();
    assert_eq!(machine.cores(200), anywhere());
}

#[test]
fn an_exit_of_a_younger_holder_of_an_id_means_the_known_one_is_gone() {
    let machine = Machine::new("engine-younger-exit");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(200, "game.exe"));
    machine.fake.exit(200);

    engine.exited(200, Some(9000)).unwrap();

    assert_eq!(engine.known(), 0);
    assert!(!engine.background_applies());
}

#[test]
fn a_game_that_is_gone_before_it_is_placed_does_not_count() {
    let machine = Machine::new("engine-gone-game");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(100, "browser.exe"));
    // Reported, but no longer there.
    let game = program(200, "game.exe");

    let notices = engine.started(game.clone()).unwrap();

    let gone = Err(ApplyError::Process(ProcessError::Gone));
    let source = Source::Rule { line: GAME_LINE };
    assert_eq!(
        notices,
        [
            placed(&game, source, sets("cache"), gone),
            placed(&game, source, ABOVE, gone),
        ]
    );
    assert_eq!(engine.known(), 1);
    assert!(!engine.background_applies());
    assert_eq!(machine.cores(100), anywhere());
}

#[test]
fn going_over_everything_finds_the_game_whose_start_went_unreported() {
    let machine = Machine::new("engine-missed-game");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    // The game started unseen; what it started was reported.
    let game = program(200, "game.exe");
    machine.start(&game);
    let child = child_of(200, program(210, "game-win64.exe"));
    assert_eq!(run(&machine, &mut engine, child.clone()), []);

    engine.sync(vec![child, browser, game]).unwrap();

    assert_eq!(machine.cores(200), sets("cache"));
    assert_eq!(machine.cores(210), sets("cache"));
    assert_eq!(machine.priority(210), ABOVE);
    assert_eq!(machine.cores(100), sets("freq"));
    // Both count as the game.
    end(&machine, &mut engine, 200);
    assert!(engine.background_applies());
    end(&machine, &mut engine, 210);
    assert!(!engine.background_applies());
}

#[test]
fn a_game_replaced_by_another_unseen_keeps_the_background_moved() {
    let machine = Machine::new("engine-replaced-game");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, program(200, "game.exe"));

    // The game exits, an editor starts, another game starts: all unseen.
    machine.fake.exit(200);
    let editor = program(300, "editor.exe");
    let second = program(400, "game.exe");
    machine.start(&editor);
    machine.start(&second);
    let notices = engine.sync(vec![browser, editor.clone(), second]).unwrap();

    // The background never stopped applying, and the editor is part of it.
    assert!(engine.background_applies());
    assert!(!notices.contains(&Notice::BackgroundOff));
    assert!(!notices.contains(&Notice::BackgroundOn));
    assert_eq!(
        notices.last(),
        Some(&placed(
            &editor,
            Source::Background,
            sets("freq"),
            Ok(Applied::Changed)
        ))
    );
    assert_eq!(machine.cores(100), sets("freq"));
    assert_eq!(machine.cores(400), sets("cache"));
}

#[test]
fn a_program_that_would_not_move_back_is_asked_again_later() {
    let machine = Machine::new("engine-stuck");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, program(200, "game.exe"));
    machine.fake.refusing.borrow_mut().insert(100);

    assert_eq!(
        end(&machine, &mut engine, 200),
        [
            Notice::BackgroundOff,
            not_released(&browser, Property::CpuSets, ProcessError::Denied),
        ]
    );
    assert_eq!(machine.cores(100), sets("freq"));

    // Not at every start and exit...
    let editor = program(300, "editor.exe");
    assert_eq!(run(&machine, &mut engine, editor.clone()), []);
    // ...but when the engine goes over everything.
    machine.fake.refusing.borrow_mut().clear();
    assert_eq!(
        engine.sync(vec![browser.clone(), editor.clone()]).unwrap(),
        [released(&browser, Property::CpuSets, Released::Restored)]
    );
    assert_eq!(machine.cores(100), anywhere());
    // Once is enough.
    assert_eq!(engine.sync(vec![browser, editor]).unwrap(), []);
}

#[test]
fn a_program_that_will_not_move_back_is_said_once() {
    let machine = Machine::new("engine-stuck-once");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, program(200, "game.exe"));
    machine.fake.refusing.borrow_mut().insert(100);
    assert_eq!(
        end(&machine, &mut engine, 200),
        [
            Notice::BackgroundOff,
            not_released(&browser, Property::CpuSets, ProcessError::Denied),
        ]
    );

    // It is tried every time everything is gone over, for as long as the
    // browser runs, and that is not said every time.
    for _ in 0..3 {
        assert_eq!(engine.sync(vec![browser.clone()]).unwrap(), []);
        assert_eq!(machine.cores(100), sets("freq"));
    }

    // Another reason is news, once.
    let full = ProcessError::Os(1450);
    machine.fake.refusal.set(Some(full));
    assert_eq!(
        engine.sync(vec![browser.clone()]).unwrap(),
        [not_released(&browser, Property::CpuSets, full)]
    );
    assert_eq!(engine.sync(vec![browser.clone()]).unwrap(), []);
    // And so is the first one, when it is the reason again.
    machine.fake.refusal.set(None);
    assert_eq!(
        engine.sync(vec![browser.clone()]).unwrap(),
        [not_released(
            &browser,
            Property::CpuSets,
            ProcessError::Denied
        )]
    );
    assert_eq!(engine.sync(vec![browser.clone()]).unwrap(), []);

    // That it went back at last is said.
    machine.fake.refusing.borrow_mut().clear();
    assert_eq!(
        engine.sync(vec![browser.clone()]).unwrap(),
        [released(&browser, Property::CpuSets, Released::Restored)]
    );

    // After that, the same reason as before is news again.
    run(&machine, &mut engine, program(300, "game.exe"));
    assert_eq!(machine.cores(100), sets("freq"));
    machine.fake.refusing.borrow_mut().insert(100);
    assert_eq!(
        end(&machine, &mut engine, 300),
        [
            Notice::BackgroundOff,
            not_released(&browser, Property::CpuSets, ProcessError::Denied),
        ]
    );
    assert_eq!(engine.sync(vec![browser]).unwrap(), []);
}

#[test]
fn each_value_that_will_not_go_back_is_said_once() {
    let machine = Machine::new("engine-stuck-once-each");
    let mut engine = machine.engine();
    let game = program(200, "game.exe");
    run(&machine, &mut engine, game.clone());
    // Started by the game, and unreadable at first: placed as the game's,
    // cores and priority.
    let voice = child_of(200, program(210, "voice.exe"));
    let unreadable = Facts {
        image: None,
        ..voice.clone()
    };
    run(&machine, &mut engine, unreadable);

    // Its own rule asks for nothing, but it gives nothing back.
    machine.fake.refusing.borrow_mut().insert(210);
    let running = vec![game, voice.clone()];
    assert_eq!(
        engine.sync(running.clone()).unwrap(),
        [
            not_released(&voice, Property::CpuSets, ProcessError::Denied),
            not_released(&voice, Property::Priority, ProcessError::Denied),
        ]
    );
    assert_eq!(engine.sync(running.clone()).unwrap(), []);
    assert_eq!(engine.sync(running).unwrap(), []);
}

#[test]
fn what_was_said_before_a_pause_is_not_said_again_after_it() {
    let machine = Machine::new("engine-stuck-once-pause");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, program(200, "game.exe"));
    machine.fake.refusing.borrow_mut().insert(100);
    end(&machine, &mut engine, 200);
    let stuck = not_released(&browser, Property::CpuSets, ProcessError::Denied);

    // The pause gives its own account of what did not go back...
    assert_eq!(engine.release().unwrap(), [stuck]);
    // ...and going on finds nothing new to say about it,
    assert_eq!(engine.sync(vec![browser.clone()]).unwrap(), []);
    assert_eq!(engine.sync(vec![browser.clone()]).unwrap(), []);
    // until it goes back.
    machine.fake.refusing.borrow_mut().clear();
    assert_eq!(
        engine.sync(vec![browser.clone()]).unwrap(),
        [released(&browser, Property::CpuSets, Released::Restored)]
    );
    // Nothing is kept about a value that is no longer on record.
    assert!(engine.unreturned.is_empty());
}

#[test]
fn what_is_said_of_a_value_is_forgotten_with_its_process() {
    let machine = Machine::new("engine-stuck-once-gone");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, program(200, "game.exe"));
    machine.fake.refusing.borrow_mut().insert(100);
    end(&machine, &mut engine, 200);
    assert_eq!(engine.unreturned.len(), 1);

    end(&machine, &mut engine, 100);

    assert!(engine.unreturned.is_empty());
}

#[test]
fn a_program_that_never_moved_back_is_in_place_for_the_next_game() {
    let machine = Machine::new("engine-stuck-next");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, program(200, "game.exe"));
    machine.fake.refusing.borrow_mut().insert(100);
    end(&machine, &mut engine, 200);
    machine.fake.refusing.borrow_mut().clear();

    // The next game finds it where it should be and does not move it.
    let notices = run(&machine, &mut engine, program(300, "game.exe"));
    assert_eq!(notices.len(), 3, "{notices:?}");
    assert_eq!(machine.cores(100), sets("freq"));

    // And it goes back to what it had before the first game.
    assert_eq!(
        end(&machine, &mut engine, 300),
        [
            Notice::BackgroundOff,
            released(&browser, Property::CpuSets, Released::Restored),
        ]
    );
    assert_eq!(machine.cores(100), anywhere());
}

#[test]
fn what_a_game_started_stays_the_games_when_the_game_is_gone() {
    let machine = Machine::new("engine-sticky");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, program(200, "game.exe"));
    let child = child_of(200, program(210, "game-win64.exe"));
    run(&machine, &mut engine, child.clone());
    // The launcher exits, and its id goes to a program that has nothing to
    // do with the game.
    end(&machine, &mut engine, 200);
    let heir = successor(&machine, 200, 9000, "tool.exe");

    let notices = engine.sync(vec![browser, child, heir.clone()]).unwrap();

    // Only the newcomer is dealt with.
    assert_eq!(
        notices,
        [placed(
            &heir,
            Source::Background,
            sets("freq"),
            Ok(Applied::Changed)
        )]
    );
    assert_eq!(machine.cores(210), sets("cache"));
    assert_eq!(machine.priority(210), ABOVE);
    assert!(engine.background_applies());
}

#[test]
fn a_program_that_can_be_read_at_last_gets_its_rule() {
    let machine = Machine::new("engine-better-facts");
    let mut engine = machine.engine();
    let encoder = program(100, "encoder.exe");
    let unreadable = Facts {
        image: None,
        session: None,
        ..encoder.clone()
    };
    assert_eq!(run(&machine, &mut engine, unreadable.clone()), []);

    let notices = engine.sync(vec![encoder.clone()]).unwrap();

    assert_eq!(
        notices,
        [placed(
            &encoder,
            Source::Rule { line: 8 },
            sets("freq:no-smt"),
            Ok(Applied::Changed)
        )]
    );
    // What was read once holds when it cannot be read again.
    assert_eq!(engine.sync(vec![unreadable]).unwrap(), []);
    assert_eq!(machine.cores(100), sets("freq:no-smt"));
}

#[test]
fn a_program_someone_moved_is_not_moved_again_by_going_over_everything() {
    let machine = Machine::new("engine-no-fight");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    let game = program(200, "game.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, game.clone());
    // The user decides otherwise about both.
    machine.fake.set(100, sets("ccd0"));
    machine.fake.set(200, sets("ccd1"));

    assert_eq!(engine.sync(vec![browser, game]).unwrap(), []);

    assert_eq!(machine.cores(100), sets("ccd0"));
    assert_eq!(machine.cores(200), sets("ccd1"));
}

#[test]
fn a_list_that_lacks_a_live_process_does_not_make_it_forgotten() {
    let machine = Machine::new("engine-old-list");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(200, "game.exe"));

    // A list taken too early to have the game in it.
    let game = program(200, "game.exe");
    assert_eq!(engine.sync(Vec::new()).unwrap(), [Notice::BackgroundOff]);
    // Its record is kept, though it no longer counts as running...
    assert_eq!(engine.known(), 1);
    assert!(!engine.background_applies());
    // ...until a list has it again.
    assert_eq!(engine.sync(vec![game]).unwrap(), [Notice::BackgroundOn]);
    assert!(engine.background_applies());
    engine.stop().unwrap();
    assert_eq!(machine.cores(200), anywhere());
    assert_eq!(machine.priority(200), NORMAL);
}

#[test]
fn an_id_that_passed_on_unseen_does_not_make_a_stranger_a_games_child() {
    let machine = Machine::new("engine-stale-parent");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(200, "game.exe"));

    // The game exits and its id goes to another program, both unreported;
    // then that program starts one of its own, which is reported before
    // anyone knows that reports are missing.
    machine.fake.exit(200);
    successor(&machine, 200, 9000, "tool.exe");
    let stranger = child_of(200, successor(&machine, 300, 9500, "tool-helper.exe"));
    engine.started(stranger.clone()).unwrap();
    // Background at most, while the game still seems to run; never the
    // cores of the game or its priority.
    assert_eq!(cores_of(&machine, &stranger), sets("freq"));

    // The exit of the heir shows that the game is gone, not that the game
    // started anything.
    engine.exited(200, Some(9000)).unwrap();
    assert_eq!(engine.known(), 1);
    assert!(!engine.background_applies());
    assert_eq!(cores_of(&machine, &stranger), anywhere());

    // Nor does going over everything make it the game's.
    assert_eq!(engine.sync(vec![stranger.clone()]).unwrap(), []);
    assert_eq!(cores_of(&machine, &stranger), anywhere());
}

#[test]
fn a_stranger_stays_a_stranger_when_everything_is_gone_over() {
    let machine = Machine::new("engine-stale-parent-sync");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(200, "game.exe"));
    machine.fake.exit(200);
    let heir = successor(&machine, 200, 9000, "tool.exe");
    let stranger = child_of(200, successor(&machine, 300, 9500, "tool-helper.exe"));
    engine.started(stranger.clone()).unwrap();

    // The list has the heir where the game was.
    engine.sync(vec![heir.clone(), stranger.clone()]).unwrap();

    assert_eq!(engine.known(), 2);
    assert!(!engine.background_applies());
    assert_eq!(cores_of(&machine, &stranger), anywhere());
    assert_eq!(cores_of(&machine, &heir), anywhere());
}

#[test]
fn a_parent_read_once_is_remembered_when_a_list_leaves_it_out() {
    let machine = Machine::new("engine-parent-kept");
    let mut engine = machine.engine();
    // The game started unseen; what it started was reported, parent and
    // all.
    let game = program(200, "game.exe");
    machine.start(&game);
    let child = child_of(200, program(210, "game-win64.exe"));
    assert_eq!(run(&machine, &mut engine, child.clone()), []);

    // The list knows the game, but not who started the child.
    let orphan = Facts {
        parent: None,
        ..child
    };
    engine.sync(vec![game, orphan]).unwrap();

    assert_eq!(machine.cores(210), sets("cache"));
    assert_eq!(machine.priority(210), ABOVE);
}

#[test]
fn what_could_not_be_taken_back_on_a_change_of_hands_is_asked_for_again() {
    let machine = Machine::new("engine-owed");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(200, "game.exe"));
    // Started by the game, and unreadable at first.
    let voice = child_of(200, program(210, "voice.exe"));
    let unreadable = Facts {
        image: None,
        ..voice.clone()
    };
    run(&machine, &mut engine, unreadable);
    assert_eq!(machine.cores(210), sets("cache"));
    assert_eq!(machine.priority(210), ABOVE);

    // It turns out to have a rule of its own, which asks for nothing; but
    // it will not give back what it got.
    machine.fake.refusing.borrow_mut().insert(210);
    let game = program(200, "game.exe");
    assert_eq!(
        engine.sync(vec![game.clone(), voice.clone()]).unwrap(),
        [
            not_released(&voice, Property::CpuSets, ProcessError::Denied),
            not_released(&voice, Property::Priority, ProcessError::Denied),
        ]
    );
    // Not at every start and exit...
    assert_eq!(
        run(&machine, &mut engine, program(300, "editor.exe")).len(),
        1
    );
    assert_eq!(machine.cores(210), sets("cache"));

    // ...but the next time everything is gone over.
    machine.fake.refusing.borrow_mut().clear();
    let editor = program(300, "editor.exe");
    assert_eq!(
        engine
            .sync(vec![game.clone(), voice.clone(), editor.clone()])
            .unwrap(),
        [
            released(&voice, Property::CpuSets, Released::Restored),
            released(&voice, Property::Priority, Released::Restored),
        ]
    );
    assert_eq!(machine.cores(210), anywhere());
    assert_eq!(machine.priority(210), NORMAL);
    assert_eq!(engine.sync(vec![game, voice, editor]).unwrap(), []);
}

#[test]
fn learning_why_a_program_is_placed_does_not_place_it_again() {
    let machine = Machine::new("engine-provenance");
    let mut engine = machine.engine();
    let launcher = program(200, "game.exe");
    run(&machine, &mut engine, launcher.clone());
    // Started by the game and unreadable: placed as the game's.
    let second = child_of(200, program(210, "game.exe"));
    let unreadable = Facts {
        image: None,
        ..second.clone()
    };
    run(&machine, &mut engine, unreadable);
    // The user decides otherwise about it.
    machine.fake.set(210, sets("ccd1"));
    machine.fake.set(210, NORMAL);

    // Its name turns out to match the same rule the game was placed by.
    assert_eq!(engine.sync(vec![launcher, second]).unwrap(), []);

    assert_eq!(machine.cores(210), sets("ccd1"));
    assert_eq!(machine.priority(210), NORMAL);
}

#[test]
fn a_change_of_hands_keeps_what_both_hands_agree_on() {
    let config = r#"
[[rule]]
name = "game.exe"
cores = "cache"
priority = "above-normal"
game = true

[[rule]]
name = "helper.exe"
cores = "cache"
"#;
    let machine = Machine::new("engine-partial-change");
    let mut engine = machine.engine_with(config, &ryzen_9950x3d());
    let game = program(200, "game.exe");
    run(&machine, &mut engine, game.clone());
    let helper = child_of(200, program(210, "helper.exe"));
    let unreadable = Facts {
        image: None,
        ..helper.clone()
    };
    run(&machine, &mut engine, unreadable);

    // Its own rule gives the same cores and no priority: only the priority
    // goes back, and the cores are not asked for a second time.
    assert_eq!(
        engine.sync(vec![game, helper.clone()]).unwrap(),
        [released(&helper, Property::Priority, Released::Restored)]
    );
    assert_eq!(machine.cores(210), sets("cache"));
    assert_eq!(machine.priority(210), NORMAL);
}

#[test]
fn a_program_put_back_and_found_gone_is_forgotten() {
    let machine = Machine::new("engine-gone-on-release");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(100, "browser.exe"));
    run(&machine, &mut engine, program(200, "game.exe"));
    // The browser exits unseen, then the game exits.
    machine.fake.exit(100);

    end(&machine, &mut engine, 200);

    assert_eq!(engine.known(), 0);
}

#[test]
fn a_launcher_that_is_gone_before_its_child_is_reported_proves_nothing() {
    let machine = Machine::new("engine-quick-launcher");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(100, "browser.exe"));
    // A launcher that starts the game and is gone before the engine hears
    // of the game.
    run(&machine, &mut engine, program(200, "game.exe"));
    machine.fake.exit(200);
    let real = child_of(200, program(210, "game-win64.exe"));

    // Something else may have had the id since, so the game is nobody's.
    let notices = run(&machine, &mut engine, real.clone());
    assert_eq!(
        notices,
        [placed(
            &real,
            Source::Background,
            sets("freq"),
            Ok(Applied::Changed)
        )]
    );

    // Nor does the exit of the launcher change that.
    let notices = end(&machine, &mut engine, 200);
    assert_eq!(notices[0], Notice::BackgroundOff);
    assert!(!engine.background_applies());
    assert_eq!(machine.cores(210), anywhere());
    assert_eq!(machine.priority(210), NORMAL);
}

#[test]
fn a_game_gone_before_it_is_placed_leaves_no_trace_for_what_it_started() {
    let machine = Machine::new("engine-gone-launcher");
    let mut engine = machine.engine();
    // Reported in the order they happened, after both were over: the game
    // started, started a child, and exited.
    let game = program(200, "game.exe");
    let child = child_of(200, program(210, "game-win64.exe"));
    machine.start(&child);

    engine.started(game).unwrap();
    assert_eq!(engine.known(), 0);
    assert_eq!(engine.started(child).unwrap(), []);
    assert_eq!(engine.exited(200, Some(key(200).created)).unwrap(), []);

    assert_eq!(machine.cores(210), anywhere());
    assert!(!engine.background_applies());
}

#[test]
fn what_a_dead_run_left_and_could_not_be_put_back_is_put_back_later() {
    let machine = Machine::new("engine-recover-later");
    let browser = program(100, "browser.exe");
    {
        let mut engine = machine.engine();
        run(&machine, &mut engine, browser.clone());
        run(&machine, &mut engine, program(200, "game.exe"));
        // Dropped without stopping, as a run that was killed.
    }
    machine.fake.exit(200);
    machine.fake.refusing.borrow_mut().insert(100);

    // The new engine cannot put the browser back yet.
    let (mut engine, recovered) =
        Engine::new(setup(CONFIG, &ryzen_9950x3d()), machine.applier()).unwrap();
    assert_eq!(recovered.len(), 3, "{recovered:?}");
    assert_eq!(machine.cores(100), sets("freq"));

    // It tries when it first goes over everything, and fails again...
    assert_eq!(
        engine.sync(vec![browser.clone()]).unwrap(),
        [not_released(
            &browser,
            Property::CpuSets,
            ProcessError::Denied
        )]
    );
    // ...and succeeds the next time, once the browser lets it.
    machine.fake.refusing.borrow_mut().clear();
    assert_eq!(
        engine.sync(vec![browser.clone()]).unwrap(),
        [released(&browser, Property::CpuSets, Released::Restored)]
    );
    assert_eq!(machine.cores(100), anywhere());
    assert_eq!(engine.sync(vec![browser]).unwrap(), []);
}

#[test]
fn what_a_dead_run_left_is_kept_when_the_new_one_wants_it_too() {
    let machine = Machine::new("engine-recover-wanted");
    let browser = program(100, "browser.exe");
    let game = program(200, "game.exe");
    {
        let mut engine = machine.engine();
        run(&machine, &mut engine, browser.clone());
        run(&machine, &mut engine, game.clone());
    }
    // Neither lets the new engine put it back.
    machine.fake.refusing.borrow_mut().extend([100, 200]);
    let (mut engine, _) = Engine::new(setup(CONFIG, &ryzen_9950x3d()), machine.applier()).unwrap();

    // Both are still running, and still have what they should have.
    assert_eq!(
        engine.sync(vec![browser.clone(), game.clone()]).unwrap(),
        [Notice::BackgroundOn]
    );
    machine.fake.refusing.borrow_mut().clear();

    // And all of it goes back to what it was before the first run.
    engine.stop().unwrap();
    assert_eq!(machine.cores(100), anywhere());
    assert_eq!(machine.cores(200), anywhere());
    assert_eq!(machine.priority(200), NORMAL);
}

#[test]
fn a_value_that_was_to_be_replaced_and_could_not_be_is_taken_back() {
    let machine = Machine::new("engine-refused-replacement");
    let mut engine = machine.engine();
    let game = program(200, "game.exe");
    run(&machine, &mut engine, game.clone());
    // Started by the game, and unreadable at first: placed as the game's.
    let encoder = child_of(200, program(210, "encoder.exe"));
    let unreadable = Facts {
        image: None,
        ..encoder.clone()
    };
    run(&machine, &mut engine, unreadable);
    assert_eq!(machine.cores(210), sets("cache"));

    // It has a rule of its own, for other cores and no priority, but lets
    // nothing be changed.
    machine.fake.refusing.borrow_mut().insert(210);
    let denied = Err(ApplyError::Process(ProcessError::Denied));
    assert_eq!(
        engine.sync(vec![game.clone(), encoder.clone()]).unwrap(),
        [
            placed(
                &encoder,
                Source::Rule { line: 8 },
                sets("freq:no-smt"),
                denied
            ),
            // Clearing up after the request that failed is tried at once.
            not_released(&encoder, Property::CpuSets, ProcessError::Denied),
            not_released(&encoder, Property::Priority, ProcessError::Denied),
        ]
    );

    // Once it does, the cores of the game are not left on it: it gets back
    // what it had, and is not asked again for what it refused.
    machine.fake.refusing.borrow_mut().clear();
    assert_eq!(
        engine.sync(vec![game.clone(), encoder.clone()]).unwrap(),
        [
            released(&encoder, Property::CpuSets, Released::Restored),
            released(&encoder, Property::Priority, Released::Restored),
        ]
    );
    assert_eq!(machine.cores(210), anywhere());
    assert_eq!(machine.priority(210), NORMAL);
    assert_eq!(engine.sync(vec![game, encoder]).unwrap(), []);
}

#[test]
fn the_background_makes_room_for_one_game_after_another() {
    let machine = Machine::new("engine-two-games");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());

    for game in [200, 300, 400] {
        // Nothing else happens between one game and the next.
        let notices = run(&machine, &mut engine, program(game, "game.exe"));
        assert_eq!(
            notices[2..],
            [
                Notice::BackgroundOn,
                placed(
                    &browser,
                    Source::Background,
                    sets("freq"),
                    Ok(Applied::Changed)
                ),
            ]
        );
        assert_eq!(machine.cores(100), sets("freq"));
        assert_eq!(
            end(&machine, &mut engine, game),
            [
                Notice::BackgroundOff,
                released(&browser, Property::CpuSets, Released::Restored),
            ]
        );
        assert_eq!(machine.cores(100), anywhere());
    }
}

#[test]
fn a_program_that_had_the_cores_already_is_asked_again_the_next_time() {
    let machine = Machine::new("engine-already-set");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    // Someone put it on the cores the background goes to.
    machine.fake.set(100, sets("freq"));

    let notices = run(&machine, &mut engine, program(200, "game.exe"));
    assert_eq!(
        notices[3],
        placed(
            &browser,
            Source::Background,
            sets("freq"),
            Ok(Applied::AlreadySet)
        )
    );
    // It is not the engine's to take back.
    assert_eq!(end(&machine, &mut engine, 200), [Notice::BackgroundOff]);
    assert_eq!(machine.cores(100), sets("freq"));

    // Moved elsewhere since, it is moved like any other for the next game.
    machine.fake.set(100, sets("ccd0"));
    run(&machine, &mut engine, program(300, "game.exe"));
    assert_eq!(machine.cores(100), sets("freq"));
    end(&machine, &mut engine, 300);
    assert_eq!(machine.cores(100), sets("ccd0"));
}

#[test]
fn a_replacement_that_fails_is_cleared_up_in_the_same_go() {
    let machine = Machine::new("engine-refused-same-go");
    let mut engine = machine.engine();
    let game = program(200, "game.exe");
    run(&machine, &mut engine, game.clone());
    // Started by the game, and unreadable at first: placed as the game's.
    let encoder = child_of(200, program(210, "encoder.exe"));
    let unreadable = Facts {
        image: None,
        ..encoder.clone()
    };
    run(&machine, &mut engine, unreadable);
    assert_eq!(machine.cores(210), sets("cache"));

    // The next change, which asks for the cores of its own rule, fails;
    // the ones after it, which put things back, do not.
    machine.fake.refuse_next.set(1);
    let notices = engine.sync(vec![game.clone(), encoder.clone()]).unwrap();

    assert_eq!(
        notices,
        [
            placed(
                &encoder,
                Source::Rule { line: 8 },
                sets("freq:no-smt"),
                Err(ApplyError::Process(ProcessError::Denied))
            ),
            released(&encoder, Property::CpuSets, Released::Restored),
            released(&encoder, Property::Priority, Released::Restored),
        ]
    );
    // Nothing of the game is left on it, without waiting for anything else
    // to happen.
    assert_eq!(machine.cores(210), anywhere());
    assert_eq!(machine.priority(210), NORMAL);
    // And it is not asked again for what it refused.
    assert_eq!(engine.sync(vec![game, encoder]).unwrap(), []);
}

/// The journal of a run that died while it was replacing the cores of a
/// process: it had given `cache` and was about to give `freq:no-smt`.
fn in_the_middle_of_a_replacement(machine: &Machine, process: ProcessKey) {
    let ids = |value: Value| match value {
        Value::CpuSets(ids) => ids
            .ids()
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(","),
        Value::Priority(_) => unreachable!(),
    };
    let text = format!(
        "corelane-journal 1\n{} {} cpu-sets - {} {}\n",
        process.pid,
        process.created,
        ids(sets("cache")),
        ids(sets("freq:no-smt"))
    );
    std::fs::write(machine.dir.path().join("journal"), text).unwrap();
}

#[test]
fn a_replacement_a_dead_run_left_unfinished_is_finished() {
    // The process may have either value: the one that was there, or the
    // one that was about to replace it.
    for had in ["cache", "freq:no-smt"] {
        let machine = Machine::new("engine-pending");
        let encoder = program(210, "encoder.exe");
        machine.start(&encoder);
        machine.fake.set(210, sets(had));
        in_the_middle_of_a_replacement(&machine, encoder.process);
        // The new run cannot put it back at first.
        machine.fake.refusing.borrow_mut().insert(210);
        let (mut engine, recovered) =
            Engine::new(setup(CONFIG, &ryzen_9950x3d()), machine.applier()).unwrap();
        assert_eq!(
            recovered,
            [Notice::Recovered(Release {
                process: encoder.process,
                property: Property::CpuSets,
                outcome: Err(ProcessError::Denied),
            })],
            "had {had}"
        );
        machine.fake.refusing.borrow_mut().clear();

        // The rule for the encoder asks for the value that was pending.
        // That the journal names it does not show it is in place.
        engine.sync(vec![encoder.clone()]).unwrap();
        assert_eq!(machine.cores(210), sets("freq:no-smt"), "had {had}");
        assert_eq!(engine.sync(vec![encoder.clone()]).unwrap(), [], "had {had}");

        // And it goes back to what it had before corelane.
        engine.stop().unwrap();
        assert_eq!(machine.cores(210), anywhere(), "had {had}");
    }
}

#[test]
fn an_unfinished_replacement_nothing_asks_for_is_taken_back() {
    for had in ["cache", "freq:no-smt"] {
        let machine = Machine::new("engine-pending-unwanted");
        // A program no rule is for, and no game running.
        let tool = program(210, "tool.exe");
        machine.start(&tool);
        machine.fake.set(210, sets(had));
        in_the_middle_of_a_replacement(&machine, tool.process);
        machine.fake.refusing.borrow_mut().insert(210);
        let (mut engine, _) =
            Engine::new(setup(CONFIG, &ryzen_9950x3d()), machine.applier()).unwrap();
        machine.fake.refusing.borrow_mut().clear();

        assert_eq!(
            engine.sync(vec![tool.clone()]).unwrap(),
            [released(&tool, Property::CpuSets, Released::Restored)],
            "had {had}"
        );
        assert_eq!(machine.cores(210), anywhere(), "had {had}");
    }
}

#[test]
fn a_list_that_names_a_game_that_is_gone_makes_nobody_its_child() {
    let machine = Machine::new("engine-stale-list");
    let mut engine = machine.engine();
    // A list put together while ids changed hands: it still names the
    // game, which has exited, and next to it a program whose parent has
    // the id the game had.
    let game = program(100, "game.exe");
    let stranger = child_of(100, program(200, "tool.exe"));
    machine.start(&stranger);

    engine.sync(vec![game, stranger]).unwrap();

    // The game is not running, so it started nothing that is.
    assert_eq!(machine.cores(200), anywhere());
    assert_eq!(machine.priority(200), NORMAL);
    assert_eq!(engine.known(), 1);
    assert!(!engine.background_applies());
}

#[test]
fn a_game_that_only_looks_older_is_nobodys_parent() {
    let machine = Machine::new("engine-clock-back");
    let mut engine = machine.engine();
    // An ordinary program started a tool and exited. Then the clock was
    // set back, and a game got the id the program had: going by creation
    // times the game is the older of the two, but Windows created it long
    // after the tool.
    let tool = child_of(100, program(200, "tool.exe"));
    machine.start(&tool);
    let game = Facts {
        sequence: Some(900),
        ..successor(&machine, 100, 5, "game.exe")
    };
    assert!(game.process.created < tool.process.created);

    engine.sync(vec![game.clone(), tool.clone()]).unwrap();

    // The game is running and has the id the tool names as its parent,
    // and still the tool is not the game's: it makes room like any other.
    assert_eq!(cores_of(&machine, &game), sets("cache"));
    assert_eq!(machine.cores(200), sets("freq"));
    assert_eq!(machine.priority(200), NORMAL);

    // A report of a start is judged the same way: created before the game,
    // not its child...
    let earlier = child_of(100, program(300, "tool.exe"));
    run(&machine, &mut engine, earlier);
    assert_eq!(machine.cores(300), sets("freq"));
    // ...created after it, its child.
    let later = Facts {
        sequence: Some(950),
        ..child_of(100, program(400, "helper.exe"))
    };
    run(&machine, &mut engine, later);
    assert_eq!(machine.cores(400), sets("cache"));
    assert_eq!(machine.priority(400), ABOVE);
}

#[test]
fn where_the_order_of_creation_is_not_known_nobody_is_a_games_child() {
    let machine = Machine::new("engine-no-order");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(200, "game.exe"));

    // Windows would not say when this one was created among the others.
    let unordered = Facts {
        sequence: None,
        ..child_of(200, program(210, "helper.exe"))
    };
    run(&machine, &mut engine, unordered);
    assert_eq!(machine.cores(210), sets("freq"));

    // Nor does it help when it is the game whose place is not known.
    let machine = Machine::new("engine-no-order-game");
    let mut engine = machine.engine();
    let game = Facts {
        sequence: None,
        ..program(200, "game.exe")
    };
    run(&machine, &mut engine, game);
    run(
        &machine,
        &mut engine,
        child_of(200, program(210, "helper.exe")),
    );
    assert_eq!(machine.cores(210), sets("freq"));
}

#[test]
fn reports_about_another_holder_of_an_id_cost_a_live_process_nothing() {
    let machine = Machine::new("engine-other-holder");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(100, "browser.exe"));
    run(&machine, &mut engine, program(200, "game.exe"));

    // After the clock was set back, a process that had the id before the
    // game can have a later creation time than the game. Neither its exit
    // nor its start, reported late, says anything about the game.
    assert_eq!(engine.exited(200, Some(9000)).unwrap(), []);
    let other = Facts {
        process: ProcessKey {
            pid: 200,
            created: 9000,
        },
        ..program(200, "tool.exe")
    };
    assert_eq!(engine.started(other).unwrap(), []);

    assert_eq!(engine.known(), 2);
    assert!(engine.background_applies());
    // The record of what the game had is still there to be acted on.
    engine.stop().unwrap();
    assert_eq!(machine.cores(200), anywhere());
    assert_eq!(machine.priority(200), NORMAL);
}

#[test]
fn a_game_whose_exit_cannot_be_confirmed_does_not_keep_the_background_away() {
    let machine = Machine::new("engine-unconfirmed-exit");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, program(200, "game.exe"));
    assert_eq!(machine.cores(100), sets("freq"));

    // The game exits unreported, and its id goes to a process that cannot
    // be looked at: whether the game is gone cannot be told, and the
    // process that has its id is in no list.
    machine.fake.exit(200);
    machine.fake.closed.borrow_mut().insert(200);

    let notices = engine.sync(vec![browser.clone()]).unwrap();

    // The browser gets its cores back all the same.
    assert_eq!(
        notices,
        [
            Notice::BackgroundOff,
            released(&browser, Property::CpuSets, Released::Restored),
        ]
    );
    assert!(!engine.background_applies());
    // What the game had stays on record for as long as nothing shows that
    // it is gone, and nothing more is made of it.
    assert_eq!(engine.known(), 2);
    assert_eq!(engine.sync(vec![browser.clone()]).unwrap(), []);
    assert_eq!(run(&machine, &mut engine, program(300, "editor.exe")), []);

    // Once the id is free again, the game is seen to be gone.
    machine.fake.closed.borrow_mut().clear();
    let editor = program(300, "editor.exe");
    assert_eq!(engine.sync(vec![browser, editor]).unwrap(), []);
    assert_eq!(engine.known(), 2);
}

#[test]
fn a_game_that_cannot_be_looked_at_but_is_listed_still_counts() {
    let machine = Machine::new("engine-closed-but-listed");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    let game = program(200, "game.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, game.clone());

    // The game stops letting itself be looked at, but whoever lists the
    // processes still finds it.
    machine.fake.closed.borrow_mut().insert(200);

    assert_eq!(engine.sync(vec![browser, game]).unwrap(), []);
    assert!(engine.background_applies());
    assert_eq!(machine.cores(100), sets("freq"));
}

/// [`CONFIG`] with the game on other cores, without a priority, and the
/// encoder left out.
const CHANGED: &str = r#"
[[rule]]
name = "game.exe"
cores = "ccd1"
game = true

[background]
cores = "freq"
"#;

#[test]
fn a_new_configuration_changes_only_what_differs() {
    let machine = Machine::new("engine-reconfigure");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    let game = program(200, "game.exe");
    let encoder = program(300, "encoder.exe");
    for facts in [&browser, &game, &encoder] {
        run(&machine, &mut engine, facts.clone());
    }

    let notices = engine
        .reconfigure(setup(CHANGED, &ryzen_9950x3d()))
        .unwrap();

    assert_eq!(
        notices,
        [
            // The game moves, and gives back the priority it is no longer
            // to have.
            placed(
                &game,
                Source::Rule { line: 2 },
                sets("ccd1"),
                Ok(Applied::Changed)
            ),
            released(&game, Property::Priority, Released::Restored),
            // The encoder, which nothing is said about any more, is now
            // one more program that makes room.
            placed(
                &encoder,
                Source::Background,
                sets("freq"),
                Ok(Applied::Changed)
            ),
        ]
    );
    // The browser has what it should have and is not touched, and nobody
    // was forgotten.
    assert_eq!(machine.cores(100), sets("freq"));
    assert_eq!(machine.priority(200), NORMAL);
    assert_eq!(engine.known(), 3);
    assert!(engine.background_applies());

    // What everything goes back to is still what it had before corelane.
    engine.stop().unwrap();
    for pid in [100, 200, 300] {
        assert_eq!(machine.cores(pid), anywhere(), "process {pid}");
    }
}

#[test]
fn the_same_configuration_again_changes_nothing() {
    let machine = Machine::new("engine-reconfigure-same");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    let game = program(200, "game.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, game.clone());
    // The user decides otherwise about the browser.
    machine.fake.set(100, sets("ccd0"));

    let notices = engine.reconfigure(setup(CONFIG, &ryzen_9950x3d())).unwrap();

    assert_eq!(notices, []);
    assert_eq!(machine.cores(100), sets("ccd0"));
    assert_eq!(machine.cores(200), sets("cache"));
    // Nor does going over everything afterwards.
    assert_eq!(engine.sync(vec![browser, game]).unwrap(), []);
    assert_eq!(machine.cores(100), sets("ccd0"));
}

#[test]
fn a_value_a_program_had_already_is_not_asked_for_again_by_a_reload() {
    let machine = Machine::new("engine-reconfigure-already");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    // Someone put the browser on the cores the background goes to, so
    // there is nothing for corelane to change, and nothing on record.
    machine.fake.set(100, sets("freq"));
    let game = program(200, "game.exe");
    run(&machine, &mut engine, game.clone());
    // Then the user moves it elsewhere.
    machine.fake.set(100, sets("ccd0"));

    // The same configuration, and one that differs only for the game.
    for config in [CONFIG, CHANGED] {
        engine.reconfigure(setup(config, &ryzen_9950x3d())).unwrap();
        assert_eq!(machine.cores(100), sets("ccd0"), "{config}");
        engine.sync(vec![browser.clone(), game.clone()]).unwrap();
        assert_eq!(machine.cores(100), sets("ccd0"), "{config}");
    }
}

#[test]
fn a_value_a_program_refused_is_not_asked_for_again_by_a_reload() {
    let machine = Machine::new("engine-reconfigure-refused");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    machine.fake.refusing.borrow_mut().insert(100);
    run(&machine, &mut engine, program(200, "game.exe"));
    machine.fake.refusing.borrow_mut().clear();

    let notices = engine.reconfigure(setup(CONFIG, &ryzen_9950x3d())).unwrap();

    assert_eq!(notices, []);
    assert_eq!(machine.cores(100), anywhere());
}

#[test]
fn a_configuration_without_rules_takes_everything_back() {
    let machine = Machine::new("engine-reconfigure-empty");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    let game = program(200, "game.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, game.clone());

    let notices = engine.reconfigure(setup("", &ryzen_9950x3d())).unwrap();

    assert_eq!(
        notices,
        [
            Notice::BackgroundOff,
            released(&browser, Property::CpuSets, Released::Restored),
            released(&game, Property::CpuSets, Released::Restored),
            released(&game, Property::Priority, Released::Restored),
        ]
    );
    // Nothing is left on record.
    drop(engine);
    assert!(machine.applier().journal().is_empty());
}

#[test]
fn a_games_child_stays_the_games_through_a_reload() {
    let machine = Machine::new("engine-reconfigure-child");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(200, "game.exe"));
    run(
        &machine,
        &mut engine,
        child_of(200, program(210, "helper.exe")),
    );
    assert_eq!(machine.cores(210), sets("cache"));

    // The game is on other cores in the new configuration, and so is what
    // it started.
    engine
        .reconfigure(setup(CHANGED, &ryzen_9950x3d()))
        .unwrap();
    assert_eq!(machine.cores(200), sets("ccd1"));
    assert_eq!(machine.cores(210), sets("ccd1"));
    assert_eq!(machine.priority(210), NORMAL);

    // That the game is gone makes the helper no less the game's: it is
    // placed as the configuration that comes in places the game.
    end(&machine, &mut engine, 200);
    engine.reconfigure(setup(CONFIG, &ryzen_9950x3d())).unwrap();
    assert_eq!(machine.cores(210), sets("cache"));
    assert_eq!(machine.priority(210), ABOVE);
    assert!(engine.background_applies());
}

/// A launcher that a rule makes a game, the real executable it started,
/// and a browser, with the launcher gone again: what is left when a game
/// is started through a launcher that does not stay.
fn after_the_launcher(machine: &Machine, engine: &mut Engine<&Fake>) -> (Facts, Facts) {
    let browser = program(100, "browser.exe");
    let real = child_of(200, program(210, "game-win64.exe"));
    run(machine, engine, browser.clone());
    run(machine, engine, program(200, "game.exe"));
    run(machine, engine, real.clone());
    end(machine, engine, 200);
    assert_eq!(machine.cores(210), sets("cache"));
    assert_eq!(machine.cores(100), sets("freq"));
    (browser, real)
}

#[test]
fn the_same_configuration_again_leaves_a_game_without_its_launcher_alone() {
    let machine = Machine::new("engine-reconfigure-orphan");
    let mut engine = machine.engine();
    after_the_launcher(&machine, &mut engine);

    let notices = engine.reconfigure(setup(CONFIG, &ryzen_9950x3d())).unwrap();

    // Only what differs is touched, and nothing differs.
    assert_eq!(notices, []);
    assert_eq!(machine.cores(210), sets("cache"));
    assert_eq!(machine.priority(210), ABOVE);
    assert_eq!(machine.cores(100), sets("freq"));
    assert!(engine.background_applies());
}

#[test]
fn a_games_child_is_the_games_for_as_long_as_the_program_is_a_game() {
    /// [`CONFIG`] with the rule for `game.exe` no longer a game's.
    const NO_GAME: &str = r#"
[[rule]]
name = "game.exe"
cores = "cache"

[[rule]]
name = "launcher.exe"
cores = "cache"
game = true

[background]
cores = "freq"
"#;
    let machine = Machine::new("engine-reconfigure-no-game");
    let mut engine = machine.engine();
    let (browser, real) = after_the_launcher(&machine, &mut engine);

    // The program that started it is no game any more, so it is a program
    // like any other, and no game is running.
    let notices = engine
        .reconfigure(setup(NO_GAME, &ryzen_9950x3d()))
        .unwrap();
    assert_eq!(
        notices,
        [
            Notice::BackgroundOff,
            released(&browser, Property::CpuSets, Released::Restored),
            released(&real, Property::CpuSets, Released::Restored),
            released(&real, Property::Priority, Released::Restored),
        ]
    );
    assert!(!engine.background_applies());

    // What started it has not changed, only what the configuration makes
    // of it: once the program is a game again, so is what it started.
    engine.reconfigure(setup(CONFIG, &ryzen_9950x3d())).unwrap();
    assert_eq!(machine.cores(210), sets("cache"));
    assert_eq!(machine.priority(210), ABOVE);
    assert_eq!(machine.cores(100), sets("freq"));
}

#[test]
fn a_rule_of_its_own_beats_the_game_after_a_reload_too() {
    /// [`CONFIG`] with a rule for the executable the launcher starts.
    const OWN_RULE: &str = r#"
[[rule]]
name = "game.exe"
cores = "cache"
priority = "above-normal"
game = true

[[rule]]
name = "game-win64.exe"
cores = "ccd1"

[background]
cores = "freq"
"#;
    let machine = Machine::new("engine-reconfigure-own-rule");
    let mut engine = machine.engine();
    after_the_launcher(&machine, &mut engine);

    engine
        .reconfigure(setup(OWN_RULE, &ryzen_9950x3d()))
        .unwrap();

    assert_eq!(machine.cores(210), sets("ccd1"));
    assert_eq!(machine.priority(210), NORMAL);
    // Its rule does not make it a game, and the launcher is gone.
    assert!(!engine.background_applies());
    assert_eq!(machine.cores(100), anywhere());
}

#[test]
fn a_child_follows_the_process_that_started_it_while_that_one_is_there() {
    /// [`CONFIG`] with a rule that makes a game of what the game starts.
    const SECOND_GAME: &str = r#"
[[rule]]
name = "game.exe"
cores = "cache"
priority = "above-normal"
game = true

[[rule]]
name = "second.exe"
cores = "ccd1"
game = true

[background]
cores = "freq"
"#;
    let machine = Machine::new("engine-reconfigure-chain");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(200, "game.exe"));
    run(
        &machine,
        &mut engine,
        child_of(200, program(210, "second.exe")),
    );
    run(
        &machine,
        &mut engine,
        child_of(210, program(220, "helper.exe")),
    );
    assert_eq!(machine.cores(220), sets("cache"));

    // What started the helper is a game by a rule of its own now, and the
    // helper is placed like it, as one that starts after this would be.
    engine
        .reconfigure(setup(SECOND_GAME, &ryzen_9950x3d()))
        .unwrap();
    assert_eq!(machine.cores(210), sets("ccd1"));
    assert_eq!(machine.cores(220), sets("ccd1"));
    assert_eq!(machine.priority(220), NORMAL);

    // And it stays with that one when both of the others are gone.
    end(&machine, &mut engine, 200);
    end(&machine, &mut engine, 210);
    engine
        .reconfigure(setup(SECOND_GAME, &ryzen_9950x3d()))
        .unwrap();
    assert_eq!(machine.cores(220), sets("ccd1"));
    assert!(engine.background_applies());
}

#[test]
fn releasing_puts_everything_back_and_leaves_the_engine_usable() {
    let machine = Machine::new("engine-release");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    let game = program(200, "game.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, game.clone());

    let notices = engine.release().unwrap();

    assert_eq!(notices.len(), 3, "{notices:?}");
    assert_eq!(engine.known(), 0);
    assert!(!engine.background_applies());
    assert_eq!(machine.cores(100), anywhere());
    assert_eq!(machine.cores(200), anywhere());
    assert_eq!(machine.priority(200), NORMAL);

    // Looking at the processes again places them again.
    engine.sync(vec![browser, game]).unwrap();
    assert_eq!(machine.cores(100), sets("freq"));
    assert_eq!(machine.cores(200), sets("cache"));
    assert_eq!(machine.priority(200), ABOVE);
}

#[test]
fn a_games_child_is_the_games_again_after_a_pause() {
    let machine = Machine::new("engine-release-child");
    let mut engine = machine.engine();
    let (browser, real) = after_the_launcher(&machine, &mut engine);
    // What the game started in turn, and a program started by the browser.
    let helper = child_of(210, program(220, "crash-handler.exe"));
    let tab = child_of(100, program(110, "browser-helper.exe"));
    run(&machine, &mut engine, helper.clone());
    run(&machine, &mut engine, tab.clone());

    // Placing is paused: everything is put back.
    engine.release().unwrap();
    assert_eq!(engine.known(), 0);
    for pid in [100, 110, 210, 220] {
        assert_eq!(machine.cores(pid), anywhere(), "process {pid}");
    }
    assert_eq!(machine.priority(210), NORMAL);

    // It goes on, long after the launcher has exited: everything is where
    // it was before the pause.
    let running = vec![browser, tab, real.clone(), helper.clone()];
    let notices = engine.sync(running.clone()).unwrap();

    let source = Source::Game { line: GAME_LINE };
    assert_eq!(
        notices[..5],
        [
            placed(&real, source, sets("cache"), Ok(Applied::Changed)),
            placed(&real, source, ABOVE, Ok(Applied::Changed)),
            placed(&helper, source, sets("cache"), Ok(Applied::Changed)),
            placed(&helper, source, ABOVE, Ok(Applied::Changed)),
            Notice::BackgroundOn,
        ]
    );
    assert!(engine.background_applies());
    assert_eq!(machine.cores(100), sets("freq"));
    assert_eq!(machine.cores(110), sets("freq"));
    // And the game still counts as running until the last of them is gone.
    assert_eq!(engine.sync(running).unwrap(), []);
    end(&machine, &mut engine, 210);
    assert!(engine.background_applies());
    end(&machine, &mut engine, 220);
    assert!(!engine.background_applies());
}

#[test]
fn a_configuration_taken_while_paused_decides_about_a_games_child() {
    let machine = Machine::new("engine-release-reconfigure");
    let mut engine = machine.engine();
    let (browser, real) = after_the_launcher(&machine, &mut engine);

    // A configuration comes in while placing is paused, and is handed
    // over just before placing goes on.
    engine.release().unwrap();
    engine
        .reconfigure(setup(CHANGED, &ryzen_9950x3d()))
        .unwrap();
    engine.sync(vec![browser, real]).unwrap();

    // The launcher's program is a game in it, on other cores.
    assert_eq!(machine.cores(210), sets("ccd1"));
    assert_eq!(machine.priority(210), NORMAL);
    assert_eq!(machine.cores(100), sets("freq"));
}

#[test]
fn what_is_remembered_through_a_pause_is_dropped_with_the_process() {
    let machine = Machine::new("engine-release-bounded");
    let mut engine = machine.engine();
    let (browser, real) = after_the_launcher(&machine, &mut engine);
    let helper = child_of(210, program(220, "crash-handler.exe"));
    run(&machine, &mut engine, helper.clone());
    assert_eq!(engine.lineage.len(), 2);

    // One of the game's processes exits while placing is paused, when
    // nobody is told of exits.
    engine.release().unwrap();
    assert_eq!(engine.lineage.len(), 2);
    machine.fake.exit(220);
    engine.sync(vec![browser.clone(), real.clone()]).unwrap();
    assert_eq!(
        engine.lineage.keys().collect::<Vec<_>>(),
        [&real.process],
        "only what is still running is remembered"
    );

    // A process that cannot be shown to be gone is kept in mind, like the
    // record of any other...
    engine.release().unwrap();
    machine.fake.exit(210);
    machine.fake.closed.borrow_mut().insert(210);
    engine.sync(vec![browser.clone()]).unwrap();
    assert_eq!(engine.lineage.len(), 1);
    // ...and dropped as soon as it can.
    machine.fake.closed.borrow_mut().clear();
    engine.sync(vec![browser]).unwrap();
    assert!(engine.lineage.is_empty());
}

#[test]
fn what_would_not_go_back_on_release_goes_back_later() {
    let machine = Machine::new("engine-release-stuck");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    let game = program(200, "game.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, game.clone());
    machine.fake.refusing.borrow_mut().insert(100);
    engine.release().unwrap();
    assert_eq!(machine.cores(100), sets("freq"));
    machine.fake.refusing.borrow_mut().clear();
    // The game has exited meanwhile, so nothing asks for the browser to be
    // out of the way.
    machine.fake.exit(200);

    assert_eq!(
        engine.sync(vec![browser.clone()]).unwrap(),
        [released(&browser, Property::CpuSets, Released::Restored)]
    );
    assert_eq!(machine.cores(100), anywhere());
}

#[test]
fn what_a_pause_left_on_a_program_that_exits_is_dropped() {
    let machine = Machine::new("engine-stray-gone");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, program(200, "game.exe"));
    // The browser would not go back when placing was paused, and then
    // exits without ever being in a list again.
    machine.fake.refusing.borrow_mut().insert(100);
    engine.release().unwrap();
    machine.fake.exit(100);
    machine.fake.exit(200);

    assert_eq!(
        engine.sync(Vec::new()).unwrap(),
        [Notice::Released {
            release: Release {
                process: browser.process,
                property: Property::CpuSets,
                outcome: Ok(Released::Gone),
            },
            image: None,
        }]
    );

    // Nothing is left on record to fill the journal.
    drop(engine);
    assert!(machine.applier().journal().is_empty());
}

#[test]
fn what_is_on_record_for_a_program_no_list_has_is_taken_back() {
    let machine = Machine::new("engine-stray-alive");
    let mut engine = machine.engine();
    let browser = program(100, "browser.exe");
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, program(200, "game.exe"));
    machine.fake.refusing.borrow_mut().insert(100);
    // The pause says that the browser would not go back.
    let notices = engine.release().unwrap();
    assert_eq!(
        notices[0],
        not_released(&browser, Property::CpuSets, ProcessError::Denied)
    );
    machine.fake.exit(200);
    assert_eq!(machine.cores(100), sets("freq"));
    let stray = |outcome| Notice::Released {
        release: Release {
            process: browser.process,
            property: Property::CpuSets,
            outcome,
        },
        image: None,
    };

    // It still refuses: tried every time, and not said a second time.
    for _ in 0..3 {
        assert_eq!(engine.sync(Vec::new()).unwrap(), []);
        assert_eq!(machine.cores(100), sets("freq"));
    }
    assert_eq!(engine.known(), 0);
    // Another reason is said, once as well.
    machine.fake.refusal.set(Some(ProcessError::Unsupported));
    assert_eq!(
        engine.sync(Vec::new()).unwrap(),
        [stray(Err(ProcessError::Unsupported))]
    );
    assert_eq!(engine.sync(Vec::new()).unwrap(), []);

    // Once it lets itself be changed, it gets back what it had.
    machine.fake.refusing.borrow_mut().clear();
    assert_eq!(
        engine.sync(Vec::new()).unwrap(),
        [stray(Ok(Released::Restored))]
    );
    assert_eq!(machine.cores(100), anywhere());
    assert_eq!(engine.sync(Vec::new()).unwrap(), []);
}

#[test]
fn what_a_dead_run_left_on_a_program_no_list_has_is_said_once() {
    let machine = Machine::new("engine-stray-recovery-alive");
    let browser = program(100, "browser.exe");
    {
        let mut engine = machine.engine();
        run(&machine, &mut engine, browser.clone());
        run(&machine, &mut engine, program(200, "game.exe"));
    }
    machine.fake.exit(200);
    machine.fake.refusing.borrow_mut().insert(100);
    let (mut engine, _) = Engine::new(setup(CONFIG, &ryzen_9950x3d()), machine.applier()).unwrap();
    let stray = |outcome| Notice::Released {
        release: Release {
            process: browser.process,
            property: Property::CpuSets,
            outcome,
        },
        image: None,
    };

    // The browser is in no list, and will not go back: the engine that
    // found it on record says so once, and goes on trying.
    assert_eq!(
        engine.sync(Vec::new()).unwrap(),
        [stray(Err(ProcessError::Denied))]
    );
    assert_eq!(engine.sync(Vec::new()).unwrap(), []);
    assert_eq!(engine.sync(Vec::new()).unwrap(), []);
    machine.fake.refusing.borrow_mut().clear();
    assert_eq!(
        engine.sync(Vec::new()).unwrap(),
        [stray(Ok(Released::Restored))]
    );
}

#[test]
fn what_a_dead_run_left_on_a_program_that_is_gone_is_dropped() {
    let machine = Machine::new("engine-stray-recovery");
    let browser = program(100, "browser.exe");
    {
        let mut engine = machine.engine();
        run(&machine, &mut engine, browser.clone());
        run(&machine, &mut engine, program(200, "game.exe"));
    }
    // The new run cannot put the browser back, and the browser is gone
    // before it is ever listed.
    machine.fake.exit(200);
    machine.fake.refusing.borrow_mut().insert(100);
    let (mut engine, _) = Engine::new(setup(CONFIG, &ryzen_9950x3d()), machine.applier()).unwrap();
    machine.fake.exit(100);

    engine.sync(Vec::new()).unwrap();

    drop(engine);
    assert!(machine.applier().journal().is_empty());
}

/// A browser that is to run at a low priority, a helper that is to run at a
/// raised one, and nothing about anything else.
const LOWERED: &str = r#"
[[rule]]
name = "browser.exe"
cores = "freq"
priority = "below-normal"

[[rule]]
name = "helper.exe"
cores = "all"
priority = "above-normal"
"#;

/// Line of the rule for `browser.exe` in [`LOWERED`].
const BROWSER_LINE: usize = 2;
/// Line of the rule for `helper.exe` in [`LOWERED`].
const HELPER_LINE: usize = 7;

/// An engine with [`LOWERED`], and the browser running at the priority its
/// rule gave it. Whatever it starts from here on, Windows starts at that
/// priority.
fn with_a_lowered_browser(machine: &Machine) -> (Engine<&Fake>, Facts) {
    let mut engine = machine.engine_with(LOWERED, &ryzen_9950x3d());
    let browser = program(100, "browser.exe");
    run(machine, &mut engine, browser.clone());
    assert_eq!(machine.priority(100), BELOW);
    (engine, browser)
}

/// What the journal holds about the priority of a process.
fn priority_on_record(engine: &Engine<&Fake>, pid: u32) -> Option<Change> {
    engine
        .applier
        .journal()
        .get(key(pid), Property::Priority)
        .cloned()
}

#[test]
fn what_a_lowered_program_starts_is_on_record_and_put_back_with_it() {
    let machine = Machine::new("engine-inherited");
    let (mut engine, browser) = with_a_lowered_browser(&machine);
    let tab = child_of(100, program(110, "browser.exe"));

    let notices = run(&machine, &mut engine, tab.clone());

    // Its rule asks for the priority it started with, so it keeps it, and
    // only its cores are news. But the priority is corelane's doing, and
    // on record as that.
    assert_eq!(
        notices,
        [placed(
            &tab,
            Source::Rule { line: BROWSER_LINE },
            sets("freq"),
            Ok(Applied::Changed)
        )]
    );
    assert_eq!(machine.priority(110), BELOW);
    assert_eq!(
        priority_on_record(&engine, 110),
        Some(Change::new(NORMAL, BELOW))
    );

    // A pause puts it back with everything else.
    let notices = engine.release().unwrap();
    assert!(notices.contains(&released(&tab, Property::Priority, Released::Restored)));
    assert_eq!(machine.priority(100), NORMAL);
    assert_eq!(machine.priority(110), NORMAL);

    // When placing goes on, both are lowered by their rule, and what the
    // browser starts from then on is seen to again.
    engine.sync(vec![browser, tab]).unwrap();
    assert_eq!(machine.priority(110), BELOW);
    let window = child_of(100, program(120, "browser.exe"));
    run(&machine, &mut engine, window);
    assert_eq!(
        priority_on_record(&engine, 120),
        Some(Change::new(NORMAL, BELOW))
    );

    // And so does a stop.
    engine.stop().unwrap();
    for pid in [100, 110, 120] {
        assert_eq!(machine.priority(pid), NORMAL, "process {pid}");
    }
    assert!(machine.applier().journal().is_empty());
}

#[test]
fn what_a_lowered_program_starts_that_is_not_to_be_low_is_put_back_at_once() {
    let machine = Machine::new("engine-inherited-unwanted");
    let (mut engine, browser) = with_a_lowered_browser(&machine);
    let updater = child_of(100, program(110, "updater.exe"));

    let notices = run(&machine, &mut engine, updater.clone());

    // No rule is for it, so nothing asks for the priority it got.
    assert_eq!(
        notices,
        [released(&updater, Property::Priority, Released::Restored)]
    );
    assert_eq!(machine.priority(110), NORMAL);
    assert_eq!(priority_on_record(&engine, 110), None);

    // One whose start went unreported is put back by the look that finds
    // it, and so is one that `[background]` would leave alone: this
    // undoes what corelane did, it places nothing.
    let late = child_of(100, program(120, "updater.exe"));
    let system = Facts {
        image: Some(at(r"C:\Windows\System32\tool.exe")),
        ..child_of(100, program(130, "tool.exe"))
    };
    machine.start(&late);
    machine.start(&system);
    assert_eq!(machine.priority(120), BELOW);
    let running = vec![browser, updater, system.clone(), late.clone()];
    assert_eq!(
        engine.sync(running.clone()).unwrap(),
        [
            released(&system, Property::Priority, Released::Restored),
            released(&late, Property::Priority, Released::Restored),
        ]
    );
    assert_eq!(machine.priority(120), NORMAL);
    assert_eq!(machine.priority(130), NORMAL);
    assert_eq!(engine.sync(running).unwrap(), []);
}

#[test]
fn a_rule_for_another_priority_goes_back_to_what_the_program_would_have_had() {
    let machine = Machine::new("engine-inherited-own-rule");
    let (mut engine, _) = with_a_lowered_browser(&machine);
    let helper = child_of(100, program(110, "helper.exe"));

    let notices = run(&machine, &mut engine, helper.clone());

    assert_eq!(
        notices,
        [placed(
            &helper,
            Source::Rule { line: HELPER_LINE },
            ABOVE,
            Ok(Applied::Changed)
        )]
    );
    assert_eq!(machine.priority(110), ABOVE);
    // What it goes back to is not the priority it started with, which was
    // corelane's doing as well.
    assert_eq!(
        priority_on_record(&engine, 110),
        Some(Change::new(NORMAL, ABOVE))
    );
    engine.stop().unwrap();
    assert_eq!(machine.priority(110), NORMAL);
}

#[test]
fn what_inherited_a_priority_hands_it_on_in_turn() {
    let machine = Machine::new("engine-inherited-chain");
    let (mut engine, browser) = with_a_lowered_browser(&machine);
    let tab = child_of(100, program(110, "browser.exe"));
    run(&machine, &mut engine, tab.clone());

    // What the tab starts has the priority from the tab, which has it
    // from the browser.
    let updater = child_of(110, program(120, "updater.exe"));
    assert_eq!(
        run(&machine, &mut engine, updater.clone()),
        [released(&updater, Property::Priority, Released::Restored)]
    );
    assert_eq!(machine.priority(120), NORMAL);
    let frame = child_of(110, program(130, "browser.exe"));
    run(&machine, &mut engine, frame.clone());
    assert_eq!(
        priority_on_record(&engine, 130),
        Some(Change::new(NORMAL, BELOW))
    );

    // A process and what it started, found in one look, in whatever order
    // the list has them.
    let window = child_of(100, program(140, "browser.exe"));
    let tool = child_of(140, program(150, "tool.exe"));
    machine.start(&window);
    machine.start(&tool);
    assert_eq!(machine.priority(150), BELOW);
    engine
        .sync(vec![tool, updater, window, frame, tab, browser])
        .unwrap();
    assert_eq!(
        priority_on_record(&engine, 140),
        Some(Change::new(NORMAL, BELOW))
    );
    assert_eq!(machine.priority(150), NORMAL);

    engine.stop().unwrap();
    for pid in [100, 110, 120, 130, 140, 150] {
        assert_eq!(machine.priority(pid), NORMAL, "process {pid}");
    }
}

#[test]
fn what_a_lowered_game_starts_is_put_back_with_the_game() {
    let config = r#"
[[rule]]
name = "game.exe"
cores = "cache"
priority = "below-normal"
game = true
"#;
    let machine = Machine::new("engine-inherited-game");
    let mut engine = machine.engine_with(config, &ryzen_9950x3d());
    run(&machine, &mut engine, program(200, "game.exe"));
    let helper = child_of(200, program(210, "crash-handler.exe"));

    let notices = run(&machine, &mut engine, helper.clone());

    // Placed like the game, whose priority it has already.
    assert_eq!(
        notices,
        [placed(
            &helper,
            Source::Game { line: 2 },
            sets("cache"),
            Ok(Applied::Changed)
        )]
    );
    assert_eq!(machine.priority(210), BELOW);
    engine.release().unwrap();
    assert_eq!(machine.priority(210), NORMAL);
}

#[test]
fn a_new_engine_puts_back_what_a_lowered_program_started_under_a_dead_one() {
    let machine = Machine::new("engine-inherited-recover");
    let tab = child_of(100, program(110, "browser.exe"));
    {
        let (mut engine, _) = with_a_lowered_browser(&machine);
        run(&machine, &mut engine, tab.clone());
        // Dropped without stopping, as a run that was killed.
    }
    assert_eq!(machine.priority(110), BELOW);

    let (_engine, recovered) =
        Engine::new(setup(LOWERED, &ryzen_9950x3d()), machine.applier()).unwrap();

    assert!(recovered.contains(&Notice::Recovered(Release {
        process: tab.process,
        property: Property::Priority,
        outcome: Ok(Released::Restored),
    })));
    assert_eq!(machine.priority(100), NORMAL);
    assert_eq!(machine.priority(110), NORMAL);
}

#[test]
fn a_low_priority_from_before_its_creator_was_lowered_is_left_alone() {
    let browser = program(100, "browser.exe");
    // Two that the browser runs at a low priority of its own accord: one
    // its rule matches as well, and one no rule is for.
    let own = child_of(100, program(110, "browser.exe"));
    let worker = child_of(100, program(120, "worker.exe"));
    let start = |machine: &Machine| {
        for facts in [&browser, &own, &worker] {
            machine.start(facts);
        }
        machine.fake.set(110, BELOW);
        machine.fake.set(120, BELOW);
    };
    let untouched = |machine: &Machine, engine: Engine<&Fake>| {
        assert_eq!(machine.priority(100), BELOW);
        for pid in [110, 120] {
            assert_eq!(machine.priority(pid), BELOW, "process {pid}");
            assert_eq!(priority_on_record(&engine, pid), None, "process {pid}");
        }
        // Not put "back" either, when everything else is.
        engine.stop().unwrap();
        assert_eq!(machine.priority(100), NORMAL);
        for pid in [110, 120] {
            assert_eq!(machine.priority(pid), BELOW, "process {pid}");
        }
    };

    // All three are there when the engine starts.
    let machine = Machine::new("engine-inherited-earlier");
    let mut engine = machine.engine_with(LOWERED, &ryzen_9950x3d());
    start(&machine);
    let running = vec![browser.clone(), own.clone(), worker.clone()];
    engine.sync(running.clone()).unwrap();
    assert_eq!(engine.sync(running).unwrap(), []);
    untouched(&machine, engine);

    // They are reported before the browser is.
    let machine = Machine::new("engine-inherited-earlier-reported");
    let mut engine = machine.engine_with(LOWERED, &ryzen_9950x3d());
    start(&machine);
    for facts in [&worker, &own, &browser] {
        engine.started(facts.clone()).unwrap();
    }
    untouched(&machine, engine);

    // The browser is lowered by a configuration that comes in later.
    let machine = Machine::new("engine-inherited-earlier-reload");
    let mut engine = machine.engine();
    start(&machine);
    for facts in [&browser, &own, &worker] {
        engine.started(facts.clone()).unwrap();
    }
    engine
        .reconfigure(setup(LOWERED, &ryzen_9950x3d()))
        .unwrap();
    // What it starts from then on is another matter.
    let updater = child_of(100, program(130, "updater.exe"));
    assert_eq!(
        run(&machine, &mut engine, updater.clone()),
        [released(&updater, Property::Priority, Released::Restored)]
    );
    untouched(&machine, engine);
}

#[test]
fn a_low_priority_is_not_taken_for_inherited_without_proof() {
    // The process that started it is gone by the time the engine hears of
    // it.
    let machine = Machine::new("engine-inherited-orphan");
    let (mut engine, _) = with_a_lowered_browser(&machine);
    let orphan = child_of(100, program(110, "updater.exe"));
    machine.start(&orphan);
    machine.fake.exit(100);
    assert_eq!(engine.started(orphan).unwrap(), []);
    assert_eq!(machine.priority(110), BELOW);

    let machine = Machine::new("engine-inherited-unproven");
    let (mut engine, _) = with_a_lowered_browser(&machine);
    // Windows would not say where it comes in the order of creation.
    let unordered = Facts {
        sequence: None,
        ..child_of(100, program(110, "updater.exe"))
    };
    // It names the id of the browser as its parent, but was created
    // before the browser: the id was another process's then.
    let older = child_of(100, program(90, "updater.exe"));
    // It has a lower priority still, which someone gave it.
    let idle = child_of(100, program(120, "updater.exe"));
    for facts in [&unordered, &older, &idle] {
        machine.start(facts);
    }
    machine.fake.set(120, Value::Priority(PriorityClass::Idle));
    for facts in [unordered, older, idle] {
        assert_eq!(engine.started(facts).unwrap(), []);
    }
    assert_eq!(machine.priority(110), BELOW);
    assert_eq!(machine.priority(90), BELOW);
    assert_eq!(machine.priority(120), Value::Priority(PriorityClass::Idle));
    assert_eq!(engine.applier.journal().len(), 2);
}

#[test]
fn a_low_priority_given_later_is_not_taken_for_inherited() {
    let machine = Machine::new("engine-inherited-later");
    let (mut engine, browser) = with_a_lowered_browser(&machine);
    let updater = child_of(100, program(110, "updater.exe"));
    run(&machine, &mut engine, updater.clone());
    assert_eq!(machine.priority(110), NORMAL);

    // The user lowers it by hand. It has what the browser would have
    // handed on, and did not get it from there.
    machine.fake.set(110, BELOW);

    let running = vec![browser, updater];
    assert_eq!(engine.sync(running.clone()).unwrap(), []);
    assert_eq!(engine.sync(running).unwrap(), []);
    assert_eq!(machine.priority(110), BELOW);
    engine.stop().unwrap();
    assert_eq!(machine.priority(110), BELOW);
}

#[test]
fn what_the_engine_did_not_see_lowered_hands_nothing_on_as_far_as_it_knows() {
    let browser = program(100, "browser.exe");
    let updater = child_of(100, program(110, "updater.exe"));

    // A run that died left the browser lowered, and the browser would not
    // go back when the next run started.
    let machine = Machine::new("engine-inherited-unseen");
    {
        let mut engine = machine.engine_with(LOWERED, &ryzen_9950x3d());
        run(&machine, &mut engine, browser.clone());
    }
    machine.fake.refusing.borrow_mut().insert(100);
    let (mut engine, _) = Engine::new(setup(LOWERED, &ryzen_9950x3d()), machine.applier()).unwrap();
    machine.fake.refusing.borrow_mut().clear();
    // It has what its rule asks for, so it is left as it is.
    assert_eq!(engine.sync(vec![browser.clone()]).unwrap(), []);
    assert_eq!(machine.priority(100), BELOW);
    // Since when, the engine cannot say.
    assert_eq!(run(&machine, &mut engine, updater.clone()), []);
    assert_eq!(machine.priority(110), BELOW);

    // The same after a pause the browser would not go back for.
    let machine = Machine::new("engine-inherited-unseen-pause");
    let (mut engine, _) = with_a_lowered_browser(&machine);
    machine.fake.refusing.borrow_mut().insert(100);
    engine.release().unwrap();
    machine.fake.refusing.borrow_mut().clear();
    assert_eq!(engine.sync(vec![browser]).unwrap(), []);
    assert_eq!(machine.priority(100), BELOW);
    assert_eq!(run(&machine, &mut engine, updater), []);
    assert_eq!(machine.priority(110), BELOW);
}

#[test]
fn what_a_process_started_before_it_was_put_back_is_out_of_reach() {
    let machine = Machine::new("engine-inherited-window");
    let (mut engine, _) = with_a_lowered_browser(&machine);
    // An updater that starts an installer before corelane has heard of
    // either: the installer starts at the priority the updater still has.
    let updater = child_of(100, program(110, "updater.exe"));
    let installer = child_of(110, program(120, "installer.exe"));
    machine.start(&updater);
    machine.start(&installer);

    // The updater is put back when its start is reported...
    assert_eq!(
        engine.started(updater.clone()).unwrap(),
        [released(&updater, Property::Priority, Released::Restored)]
    );
    // ...and with that nothing is on record that would tell whether the
    // installer was started before or after it.
    assert_eq!(engine.started(installer).unwrap(), []);
    assert_eq!(machine.priority(120), BELOW);
}

#[test]
fn an_inherited_priority_that_will_not_go_back_is_tried_again() {
    let machine = Machine::new("engine-inherited-stuck");
    let (mut engine, browser) = with_a_lowered_browser(&machine);
    let updater = child_of(100, program(110, "updater.exe"));
    machine.start(&updater);
    machine.fake.refusing.borrow_mut().insert(110);

    assert_eq!(
        engine.started(updater.clone()).unwrap(),
        [not_released(
            &updater,
            Property::Priority,
            ProcessError::Denied
        )]
    );
    // It stays on record for as long as it is not back.
    assert_eq!(
        priority_on_record(&engine, 110),
        Some(Change::new(NORMAL, BELOW))
    );
    let running = vec![browser, updater.clone()];
    assert_eq!(engine.sync(running.clone()).unwrap(), []);

    machine.fake.refusing.borrow_mut().clear();
    assert_eq!(
        engine.sync(running).unwrap(),
        [released(&updater, Property::Priority, Released::Restored)]
    );
    assert_eq!(machine.priority(110), NORMAL);
}

#[test]
fn an_inherited_priority_that_cannot_be_written_down_stops_everything() {
    let machine = Machine::new("engine-inherited-journal");
    let (mut engine, _) = with_a_lowered_browser(&machine);
    let updater = child_of(100, program(110, "updater.exe"));
    machine.start(&updater);
    // A folder where the journal's scratch file belongs.
    std::fs::create_dir(machine.dir.path().join("journal.new")).unwrap();

    assert!(matches!(
        engine.started(updater),
        Err(JournalError::Io { .. })
    ));
    // Nothing was changed that is not on record.
    assert_eq!(machine.priority(110), BELOW);
}

/// [`CONFIG`] with a rule in front for the virtual machine of WSL 2, which
/// has no executable file, and above that a path for every file of a name
/// like it.
const WITH_MACHINE: &str = r#"
[[rule]]
path = "**/vmmem*"
cores = "ccd0"

[[rule]]
name = "vmmemWSL"
cores = "freq:no-smt"
priority = "below-normal"

[[rule]]
name = "game.exe"
cores = "cache"
priority = "above-normal"
game = true

[background]
cores = "freq"
"#;

/// Line of the rule for `vmmemWSL` in [`WITH_MACHINE`].
const MACHINE_LINE: usize = 6;

#[test]
fn a_name_rule_places_a_process_that_has_no_executable_file() {
    let machine = Machine::new("engine-no-file");
    let mut engine = machine.engine_with(WITH_MACHINE, &ryzen_9950x3d());
    let vm = without_file(500, "vmmemWSL");

    let notices = run(&machine, &mut engine, vm.clone());

    // By the rule that names it, not by the path above that rule: the
    // notices name it, and what it had is on record like any other change.
    let source = Source::Rule { line: MACHINE_LINE };
    assert_eq!(
        notices,
        [
            placed(&vm, source, sets("freq:no-smt"), Ok(Applied::Changed)),
            placed(&vm, source, BELOW, Ok(Applied::Changed)),
        ]
    );
    assert_eq!(machine.cores(500), sets("freq:no-smt"));
    assert_eq!(machine.priority(500), BELOW);
    let on_record = |property| engine.applier.journal().get(vm.process, property).cloned();
    assert_eq!(
        on_record(Property::CpuSets),
        Some(Change::new(anywhere(), sets("freq:no-smt")))
    );
    assert_eq!(
        on_record(Property::Priority),
        Some(Change::new(NORMAL, BELOW))
    );

    // A file of that name is a program like any other, and the path is
    // for it.
    run(&machine, &mut engine, program(600, "vmmemWSL"));
    assert_eq!(machine.cores(600), sets("ccd0"));
    assert_eq!(machine.priority(600), NORMAL);

    // Stopping puts it back, and leaves nothing for the next run to find.
    let notices = engine.stop().unwrap();
    assert_eq!(
        notices[..2],
        [
            released(&vm, Property::CpuSets, Released::Restored),
            released(&vm, Property::Priority, Released::Restored),
        ]
    );
    assert_eq!(machine.cores(500), anywhere());
    assert_eq!(machine.priority(500), NORMAL);
    assert!(machine.applier().journal().is_empty());
}

#[test]
fn a_path_rule_is_not_for_a_process_without_an_executable_file() {
    // A path that matches every program there is, and nothing else.
    let config = "[[rule]]\npath = \"**\"\ncores = \"cache\"\n";
    let machine = Machine::new("engine-no-file-path");
    let mut engine = machine.engine_with(config, &ryzen_9950x3d());

    let vm = without_file(500, "vmmemWSL");
    assert_eq!(run(&machine, &mut engine, vm.clone()), []);
    run(&machine, &mut engine, program(100, "tool.exe"));

    assert_eq!(machine.cores(500), anywhere());
    assert_eq!(machine.cores(100), sets("cache"));
    // Nor does looking again make it one.
    assert_eq!(engine.sync(vec![vm, program(100, "tool.exe")]).unwrap(), []);
    assert_eq!(machine.cores(500), anywhere());
}

#[test]
fn a_reload_gives_a_process_without_an_executable_file_its_rule_and_takes_it_away() {
    let machine = Machine::new("engine-no-file-reload");
    // Nothing names it at first.
    let mut engine = machine.engine();
    let vm = without_file(500, "vmmemWSL");
    assert_eq!(run(&machine, &mut engine, vm.clone()), []);

    // A configuration that does: what the engine kept of the process is
    // enough to find the rule by.
    let notices = engine
        .reconfigure(setup(WITH_MACHINE, &ryzen_9950x3d()))
        .unwrap();
    let source = Source::Rule { line: MACHINE_LINE };
    assert_eq!(
        notices,
        [
            placed(&vm, source, sets("freq:no-smt"), Ok(Applied::Changed)),
            placed(&vm, source, BELOW, Ok(Applied::Changed)),
        ]
    );
    assert_eq!(machine.cores(500), sets("freq:no-smt"));

    // And one that no longer does: it gets back what it had.
    let notices = engine.reconfigure(setup(CONFIG, &ryzen_9950x3d())).unwrap();
    assert_eq!(
        notices,
        [
            released(&vm, Property::CpuSets, Released::Restored),
            released(&vm, Property::Priority, Released::Restored),
        ]
    );
    assert_eq!(machine.cores(500), anywhere());
    assert_eq!(machine.priority(500), NORMAL);
    assert_eq!(engine.known(), 1);
}

#[test]
fn a_name_that_can_be_read_at_last_gets_its_rule() {
    let machine = Machine::new("engine-no-file-later");
    let mut engine = machine.engine_with(WITH_MACHINE, &ryzen_9950x3d());
    let vm = without_file(500, "vmmemWSL");
    // When its start was reported, Windows had no name for it yet.
    let nameless = Facts {
        image: None,
        ..vm.clone()
    };
    assert_eq!(run(&machine, &mut engine, nameless.clone()), []);
    assert_eq!(machine.cores(500), anywhere());

    // The next look at every process finds it with one.
    let notices = engine.sync(vec![vm.clone()]).unwrap();

    let source = Source::Rule { line: MACHINE_LINE };
    assert_eq!(
        notices,
        [
            placed(&vm, source, sets("freq:no-smt"), Ok(Applied::Changed)),
            placed(&vm, source, BELOW, Ok(Applied::Changed)),
        ]
    );
    // What was read once holds when it cannot be read again, through
    // another look and a reload, and is still what the process is called
    // when it is put back.
    assert_eq!(engine.sync(vec![nameless]).unwrap(), []);
    assert_eq!(
        engine
            .reconfigure(setup(WITH_MACHINE, &ryzen_9950x3d()))
            .unwrap(),
        []
    );
    assert_eq!(machine.cores(500), sets("freq:no-smt"));
    assert_eq!(
        engine.stop().unwrap(),
        [
            released(&vm, Property::CpuSets, Released::Restored),
            released(&vm, Property::Priority, Released::Restored),
        ]
    );
}

#[test]
fn the_background_never_moves_a_process_without_an_executable_file() {
    // Whenever the background applies, and wherever the engine runs: on
    // the desktop of a user, or where the services are, which is where
    // most of these processes are too.
    for (when, own_session) in [
        ("game-running", SESSION),
        ("game-running", 0),
        ("always", SESSION),
        ("always", 0),
    ] {
        let case = format!("when = {when}, engine in session {own_session}");
        let config = format!(
            "[[rule]]\nname = \"game.exe\"\ncores = \"cache\"\ngame = true\n\n\
             [background]\ncores = \"freq\"\nwhen = \"{when}\"\n"
        );
        let host = Host {
            pid: OWN,
            session: own_session,
            windows: r"C:\Windows".to_owned(),
        };
        let setup = || {
            let config = Config::parse(&config).unwrap();
            Setup::new(config, &ryzen_9950x3d(), host.clone()).unwrap()
        };
        let machine = Machine::new("engine-no-file-background");
        let (mut engine, _) = Engine::new(setup(), machine.applier()).unwrap();

        // An ordinary program in the engine's session, which the
        // background is for.
        let ordinary = Facts {
            session: Some(own_session),
            ..program(100, "browser.exe")
        };
        // Processes without an executable file that no rule names: in the
        // engine's own session, in another, and in one that could not be
        // read. The last is called what a program could be called.
        let names = [
            "vmmemWSL",
            "vmmem",
            "Registry",
            "MemCompression",
            "tool.exe",
        ];
        let sessions = [Some(own_session), Some(own_session + 1), None];
        let mut everyone = vec![ordinary];
        for (pid, name) in (500..).zip(names) {
            for (nth, session) in (0..).zip(sessions) {
                everyone.push(Facts {
                    session,
                    ..without_file(pid * 10 + nth, name)
                });
            }
        }
        let game = program(200, "game.exe");
        everyone.push(game.clone());

        // Reported one by one as they start, the game last; then found
        // again by a look at every process; then judged again by a reload.
        for facts in &everyone {
            run(&machine, &mut engine, facts.clone());
        }
        engine.sync(everyone.clone()).unwrap();
        engine.reconfigure(setup()).unwrap();

        assert!(engine.background_applies(), "{case}");
        assert_eq!(machine.cores(100), sets("freq"), "{case}");
        assert_eq!(machine.cores(200), sets("cache"), "{case}");
        for facts in &everyone[1..everyone.len() - 1] {
            let pid = facts.process.pid;
            assert_eq!(machine.cores(pid), anywhere(), "{case}, process {pid}");
            assert_eq!(machine.priority(pid), NORMAL, "{case}, process {pid}");
            // And that is for what it is, whatever its session: only a
            // program with an executable file gets as far as being asked
            // where it runs.
            assert_eq!(
                engine.setup.skip(facts),
                Some(Skip::NoFile),
                "{case}, process {pid}"
            );
        }
        // Nothing but the two programs was ever written down as changed.
        let changed: BTreeSet<u32> = engine
            .applier
            .journal()
            .changes()
            .map(|(process, _, _)| process.pid)
            .collect();
        assert_eq!(changed, BTreeSet::from([100, 200]), "{case}");
    }
}

#[test]
fn a_process_without_an_executable_file_that_refuses_is_reported_once() {
    // The process that keeps the registry can be looked at, and Windows
    // lets nobody change it.
    let config = "[[rule]]\nname = \"Registry\"\ncores = \"freq\"\n";
    let machine = Machine::new("engine-no-file-refused");
    let mut engine = machine.engine_with(config, &ryzen_9950x3d());
    let registry = without_file(124, "Registry");
    machine.start(&registry);
    machine.fake.refusing.borrow_mut().insert(124);

    let notices = engine.started(registry.clone()).unwrap();

    let refused = placed(
        &registry,
        Source::Rule { line: 1 },
        sets("freq"),
        Err(ApplyError::Process(ProcessError::Denied)),
    );
    assert_eq!(notices, std::slice::from_ref(&refused));
    assert_eq!(machine.cores(124), anywhere());
    assert!(engine.applier.journal().is_empty());

    // Every later look at it says nothing and asks for nothing, and
    // neither does a reload of the same configuration.
    for _ in 0..3 {
        assert_eq!(engine.sync(vec![registry.clone()]).unwrap(), []);
    }
    assert_eq!(
        engine.reconfigure(setup(config, &ryzen_9950x3d())).unwrap(),
        []
    );
    // Not even once it would take the change: what was refused is not
    // asked for again.
    machine.fake.refusing.borrow_mut().clear();
    assert_eq!(engine.sync(vec![registry.clone()]).unwrap(), []);
    assert_eq!(machine.cores(124), anywhere());

    // A pause has nothing to put back and nothing to say. It makes the
    // engine forget what it asked of every process, so going on asks this
    // one once more, and says once what came of it.
    machine.fake.refusing.borrow_mut().insert(124);
    assert_eq!(engine.release().unwrap(), []);
    assert_eq!(engine.sync(vec![registry.clone()]).unwrap(), [refused]);
    assert_eq!(engine.sync(vec![registry]).unwrap(), []);
    assert!(engine.applier.journal().is_empty());
    assert_eq!(engine.stop().unwrap(), []);
}

#[test]
fn a_process_without_an_executable_file_that_will_not_go_back_is_said_once() {
    let machine = Machine::new("engine-no-file-stuck");
    let mut engine = machine.engine_with(WITH_MACHINE, &ryzen_9950x3d());
    let vm = without_file(500, "vmmemWSL");
    run(&machine, &mut engine, vm.clone());
    machine.fake.refusing.borrow_mut().insert(500);

    // Its rule is gone, and it gives nothing back: said by its name, once
    // for each value.
    let stuck = [
        not_released(&vm, Property::CpuSets, ProcessError::Denied),
        not_released(&vm, Property::Priority, ProcessError::Denied),
    ];
    assert_eq!(
        engine.reconfigure(setup(CONFIG, &ryzen_9950x3d())).unwrap(),
        stuck
    );
    // It is tried at every look, like any program, and not said again.
    for _ in 0..3 {
        assert_eq!(engine.sync(vec![vm.clone()]).unwrap(), []);
        assert_eq!(machine.cores(500), sets("freq:no-smt"));
    }

    // A pause gives its own account, and going on has nothing to add.
    assert_eq!(engine.release().unwrap(), stuck);
    assert_eq!(engine.sync(vec![vm.clone()]).unwrap(), []);

    // That it went back at last is said, by its name again.
    machine.fake.refusing.borrow_mut().clear();
    assert_eq!(
        engine.sync(vec![vm.clone()]).unwrap(),
        [
            released(&vm, Property::CpuSets, Released::Restored),
            released(&vm, Property::Priority, Released::Restored),
        ]
    );
    assert_eq!(machine.cores(500), anywhere());
    assert_eq!(machine.priority(500), NORMAL);
    assert!(engine.applier.journal().is_empty());
    assert!(engine.unreturned.is_empty());
}

#[test]
fn a_process_without_an_executable_file_can_be_a_game() {
    let config = r#"
[[rule]]
name = "vmmemWSL"
cores = "cache"
game = true

[background]
cores = "freq"
"#;
    let machine = Machine::new("engine-no-file-game");
    let mut engine = machine.engine_with(config, &ryzen_9950x3d());
    let browser = program(100, "browser.exe");
    assert_eq!(run(&machine, &mut engine, browser.clone()), []);
    let vm = without_file(500, "vmmemWSL");

    // The background makes room for it as for any game...
    let notices = run(&machine, &mut engine, vm.clone());
    assert_eq!(
        notices,
        [
            placed(
                &vm,
                Source::Rule { line: 2 },
                sets("cache"),
                Ok(Applied::Changed)
            ),
            Notice::BackgroundOn,
            placed(
                &browser,
                Source::Background,
                sets("freq"),
                Ok(Applied::Changed)
            ),
        ]
    );

    // ...and no longer when it is gone.
    assert_eq!(
        end(&machine, &mut engine, 500),
        [
            Notice::BackgroundOff,
            released(&browser, Property::CpuSets, Released::Restored),
        ]
    );
}

#[test]
fn a_game_brings_along_what_it_starts_even_without_an_executable_file() {
    let machine = Machine::new("engine-no-file-child");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(200, "game.exe"));

    // Placed with the game whatever it is, like a child whose executable
    // could not be read.
    let child = child_of(200, without_file(510, "vmmem"));
    let notices = run(&machine, &mut engine, child.clone());

    let source = Source::Game { line: GAME_LINE };
    assert_eq!(
        notices,
        [
            placed(&child, source, sets("cache"), Ok(Applied::Changed)),
            placed(&child, source, ABOVE, Ok(Applied::Changed)),
        ]
    );
}

#[test]
fn what_a_game_without_an_executable_file_started_stays_its_like_any_games() {
    /// A game that has no executable file, below a path that every file
    /// of a name like it matches, and that its bare name would match too
    /// if it were ever put to a rule as a path.
    const NAMED_GAME: &str = r#"
[[rule]]
path = "**/vmmem*"
cores = "ccd1"

[[rule]]
name = "vmmemWSL"
cores = "cache"
game = true

[background]
cores = "freq"
"#;
    /// [`NAMED_GAME`] with the process no longer a game.
    const NAMED_NO_GAME: &str = r#"
[[rule]]
name = "vmmemWSL"
cores = "cache"

[[rule]]
name = "game.exe"
cores = "cache"
game = true

[background]
cores = "freq"
"#;
    let machine = Machine::new("engine-no-file-lineage");
    let mut engine = machine.engine_with(NAMED_GAME, &ryzen_9950x3d());
    let vm = without_file(500, "vmmemWSL");
    let helper = child_of(500, program(510, "helper.exe"));
    let source = Source::Game { line: 6 };
    let as_the_games = [
        placed(&helper, source, sets("cache"), Ok(Applied::Changed)),
        Notice::BackgroundOn,
    ];

    // The game is remembered by its name, and it is the `name` rule that
    // says the name is a game: the path above it is not asked.
    run(&machine, &mut engine, vm);
    let notices = run(&machine, &mut engine, helper.clone());
    assert_eq!(notices[..1], as_the_games[..1]);

    // It stays the game's when the game is gone, through a pause...
    end(&machine, &mut engine, 500);
    assert!(engine.background_applies());
    engine.release().unwrap();
    assert_eq!(machine.cores(510), anywhere());
    assert_eq!(engine.sync(vec![helper.clone()]).unwrap(), as_the_games);
    // ...and through a reload of the same configuration,
    assert_eq!(
        engine
            .reconfigure(setup(NAMED_GAME, &ryzen_9950x3d()))
            .unwrap(),
        []
    );
    // for as long as the configuration has that name as a game.
    assert_eq!(
        engine
            .reconfigure(setup(NAMED_NO_GAME, &ryzen_9950x3d()))
            .unwrap(),
        [
            Notice::BackgroundOff,
            released(&helper, Property::CpuSets, Released::Restored),
        ]
    );
    assert_eq!(machine.cores(510), anywhere());
}

#[test]
fn roster_follows_the_game_and_the_background_switch() {
    let machine = Machine::new("roster");
    let mut engine = machine.engine();
    for facts in [
        program(10, "render.exe"),
        program(11, "steam.exe"),
        program(12, "voice.exe"),
        program(OWN, "own.exe"),
        Facts {
            image: Some(at(r"C:\Windows\service.exe")),
            ..program(13, "service.exe")
        },
    ] {
        run(&machine, &mut engine, facts);
    }
    assert_eq!(engine.roster(), Roster::default());
    run(&machine, &mut engine, program(14, "encoder.exe"));
    let encoder = engine.roster().apps.pop().unwrap();
    assert_eq!(encoder.process, key(14));
    assert_eq!(
        encoder.target.clone().map(Value::CpuSets),
        Some(sets("freq:no-smt"))
    );
    assert_eq!(encoder.root, None);
    let game = program(20, "game.exe");
    run(&machine, &mut engine, game.clone());
    run(
        &machine,
        &mut engine,
        child_of(20, program(21, "helper.exe")),
    );
    let roster = engine.roster();
    assert_eq!(roster.games.len(), 2);
    for (member, pid) in roster.games.into_iter().zip([20, 21]) {
        assert_eq!(member.process, key(pid));
        assert_eq!(member.sequence, Some(u64::from(pid)));
        assert_eq!(member.root, game.image);
        assert_eq!(member.target.map(Value::CpuSets), Some(sets("cache")));
    }
    let [app, rule] = roster.apps.as_slice() else {
        panic!("expected both apps")
    };
    assert_eq!(rule, &encoder);
    assert_eq!(app.process, key(10));
    assert_eq!(app.target.clone().map(Value::CpuSets), Some(sets("freq")));
    engine.release().unwrap();
    assert_eq!(engine.roster(), Roster::default());
}

#[test]
fn roster_keeps_inactive_games_but_skips_missing_processes() {
    let machine = Machine::new("roster-inactive");
    let mut engine = machine.engine_with(CONFIG, &ryzen_9800x3d());
    run(&machine, &mut engine, program(20, "game.exe"));
    assert_eq!(engine.roster().games.pop().unwrap().target, None);
    machine.fake.closed.borrow_mut().insert(20);
    engine.sync(Vec::new()).unwrap();
    assert_eq!(engine.known(), 1);
    assert_eq!(engine.roster(), Roster::default());
}

#[test]
fn placing_again_puts_back_the_intervening_change_at_stop() {
    let machine = Machine::new("place-again");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(10, "game.exe"));
    run(&machine, &mut engine, program(11, "render.exe"));
    run(&machine, &mut engine, program(12, "voice.exe"));
    machine.fake.set(11, sets("cache"));
    let (notices, answers) = engine.reassert(&[key(90), key(11), key(12)]).unwrap();
    assert!(matches!(
        notices.as_slice(),
        [Notice::Placed {
            source: Source::Background,
            outcome: Ok(Applied::Changed),
            ..
        }]
    ));
    assert_eq!(
        answers.iter().map(|r| r.outcome).collect::<Vec<_>>(),
        [
            Reassertion::NoTarget,
            Reassertion::Verified,
            Reassertion::NoTarget
        ]
    );
    assert_eq!(machine.cores(11), sets("freq"));
    let (notices, answers) = engine.reassert(&[key(11)]).unwrap();
    assert!(matches!(
        notices.as_slice(),
        [Notice::Placed {
            outcome: Ok(Applied::Kept),
            ..
        }]
    ));
    assert_eq!(answers.first().unwrap().outcome, Reassertion::Verified);
    engine.stop().unwrap();
    assert_eq!(machine.cores(11), sets("cache"));
}

#[test]
fn placing_again_checks_the_write_and_forgets_the_departed() {
    let machine = Machine::new("check-again");
    let mut engine = machine.engine();
    run(&machine, &mut engine, program(10, "game.exe"));
    machine.fake.set(10, sets("freq"));
    machine.fake.refuse_next.set(1);
    let mut ask = || {
        engine
            .reassert(&[key(10)])
            .unwrap()
            .1
            .pop()
            .unwrap()
            .outcome
    };
    assert_eq!(
        ask(),
        Reassertion::Failed(ApplyError::Process(ProcessError::Denied))
    );
    machine.fake.ignore_writes.set(true);
    assert_eq!(ask(), Reassertion::Differs);
    machine.fake.exit(10);
    assert_eq!(
        ask(),
        Reassertion::Failed(ApplyError::Process(ProcessError::Gone))
    );
    assert_eq!(engine.known(), 0);
    assert!(!engine.background_applies());
}

/// Main programs in three places, and the rest wherever they leave room.
const MAINS: &str = r#"
[[rule]]
name = "game*.exe"
cores = "cache"
main = true

[[rule]]
name = "cut.exe"
cores = "freq:no-smt"
main = true

[[rule]]
name = "render.exe"
cores = "all"
main = true

[background]
cores = ["free", "24-31"]
"#;

#[test]
fn the_rest_goes_where_no_main_program_is() {
    let machine = Machine::new("engine-free");
    let mut engine = machine.engine_with(MAINS, &ryzen_9950x3d());
    run(&machine, &mut engine, program(100, "browser.exe"));
    assert_eq!(machine.cores(100), anywhere());

    // What runs, and where the rest is then.
    run(&machine, &mut engine, program(200, "game.exe"));
    assert_eq!(machine.cores(100), sets("freq"));
    // Another one with the same cores changes nothing.
    let second = run(&machine, &mut engine, program(210, "game2.exe"));
    assert_eq!(second.len(), 1, "{second:?}");
    // Between them they have everything.
    run(&machine, &mut engine, program(300, "cut.exe"));
    assert_eq!(machine.cores(100), sets("24-31"));
    // Whoever starts now goes there too.
    run(&machine, &mut engine, program(110, "mail.exe"));
    assert_eq!(machine.cores(110), sets("24-31"));

    end(&machine, &mut engine, 200);
    assert_eq!(machine.cores(100), sets("24-31"), "a game is left");
    end(&machine, &mut engine, 210);
    assert_eq!(machine.cores(100), sets("cache"));
    assert!(engine.background_applies());

    run(&machine, &mut engine, program(400, "render.exe"));
    assert_eq!(machine.cores(100), sets("24-31"));
    assert_eq!(machine.cores(400), anywhere());

    // However often it moved, it gets back what it had at first.
    end(&machine, &mut engine, 300);
    let notices = end(&machine, &mut engine, 400);
    assert!(notices.contains(&Notice::BackgroundOff));
    assert!(!engine.background_applies());
    for pid in [100, 110] {
        assert_eq!(machine.cores(pid), anywhere());
    }
}

#[test]
fn the_rest_stays_where_it_was_if_nothing_is_free() {
    let machine = Machine::new("engine-nothing-free");
    let config = MAINS.replace("[\"free\", \"24-31\"]", "\"free\"");
    let mut engine = machine.engine_with(&config, &ryzen_9950x3d());
    run(&machine, &mut engine, program(100, "browser.exe"));
    let notices = run(&machine, &mut engine, program(400, "render.exe"));
    assert_eq!(notices, []);
    assert_eq!(machine.cores(100), anywhere());
    // It goes back there when a second main program leaves it no room.
    run(&machine, &mut engine, program(200, "game.exe"));
    assert_eq!(machine.cores(100), anywhere());
    end(&machine, &mut engine, 400);
    assert_eq!(machine.cores(100), sets("freq"));
    run(&machine, &mut engine, program(400, "render.exe"));
    assert_eq!(machine.cores(100), anywhere());
}

#[test]
fn free_without_a_main_program_is_no_restriction() {
    let machine = Machine::new("engine-free-always");
    let config = MAINS.replace("[background]", "[background]\nwhen = \"always\"");
    let mut engine = machine.engine_with(&config, &ryzen_9950x3d());
    let notices = run(&machine, &mut engine, program(100, "browser.exe"));
    assert_eq!(notices, []);
    run(&machine, &mut engine, program(200, "game.exe"));
    assert_eq!(machine.cores(100), sets("freq"));
    end(&machine, &mut engine, 200);
    assert_eq!(machine.cores(100), anywhere());
}

#[test]
fn another_configuration_moves_the_rest_though_the_same_program_runs() {
    let machine = Machine::new("engine-free-reload");
    let mut engine = machine.engine_with(MAINS, &ryzen_9950x3d());
    run(&machine, &mut engine, program(100, "browser.exe"));
    run(&machine, &mut engine, program(200, "game.exe"));
    assert_eq!(machine.cores(100), sets("freq"));

    // The rule keeps its position, but gives the game other cores.
    let config = MAINS.replacen("\"cache\"", "\"freq\"", 1);
    engine
        .reconfigure(setup(&config, &ryzen_9950x3d()))
        .unwrap();
    assert_eq!(machine.cores(100), sets("cache"));

    // The drivers of pen tablets are none of the rest.
    for (pid, name) in [(120, "Wacom_TabletUser.exe"), (130, "HuionTabletCore.exe")] {
        run(&machine, &mut engine, program(pid, name));
        assert_eq!(machine.cores(pid), anywhere());
    }
}

#[test]
fn a_program_that_refused_to_move_is_asked_again_the_next_time() {
    let machine = Machine::new("engine-free-refused");
    let mut engine = machine.engine_with(MAINS, &ryzen_9950x3d());
    run(&machine, &mut engine, program(100, "browser.exe"));
    run(&machine, &mut engine, program(110, "mail.exe"));
    run(&machine, &mut engine, program(200, "game.exe"));

    // It takes neither the other cores nor what it had before.
    machine.fake.refusing.borrow_mut().insert(100);
    run(&machine, &mut engine, program(300, "cut.exe"));
    assert_eq!(machine.cores(100), sets("freq"));
    assert_eq!(machine.cores(110), sets("24-31"));
    machine.fake.refusing.borrow_mut().clear();
    // By now it is where it belongs again.
    end(&machine, &mut engine, 300);
    assert_eq!(machine.cores(100), sets("freq"));

    run(&machine, &mut engine, program(301, "cut.exe"));
    for pid in [100, 110] {
        assert_eq!(machine.cores(pid), sets("24-31"));
    }
}

#[test]
fn a_program_missing_while_the_rest_moves_is_moved_when_it_is_back() {
    let machine = Machine::new("engine-free-missing");
    let mut engine = machine.engine_with(MAINS, &ryzen_9950x3d());
    let (browser, game) = (program(100, "browser.exe"), program(200, "game.exe"));
    run(&machine, &mut engine, browser.clone());
    run(&machine, &mut engine, game.clone());

    // Not in the list, and it cannot be looked at either.
    machine.fake.closed.borrow_mut().insert(100);
    machine.fake.refusing.borrow_mut().insert(100);
    engine.sync(vec![game.clone()]).unwrap();
    let cut = program(300, "cut.exe");
    machine.fake.closed.borrow_mut().clear();
    machine.fake.refusing.borrow_mut().clear();
    run(&machine, &mut engine, cut.clone());
    // It is not let onto every core in between.
    assert_eq!(machine.cores(100), sets("freq"));

    engine.sync(vec![browser, game, cut]).unwrap();
    assert_eq!(machine.cores(100), sets("24-31"));
}
