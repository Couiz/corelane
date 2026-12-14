//! Tests of serving: the loop against a machine that is made up, and its
//! parts against the machine the tests run on.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc::{self, Receiver};

use super::*;
use crate::apply::{Applied, Release, Released};
use crate::engine::Source;
use crate::journal::Change;
use crate::process::{Image, PriorityClass, ProcessKey, Property, Value};
use crate::testing::{Target, TempDir, another_priority};
use crate::topology::testing::ryzen_9950x3d;

const CONFIG: &str = r#"
[[rule]]
name = "game.exe"
cores = "cache"
game = true

[background]
cores = "freq"
"#;

/// The session the made-up engine runs in.
const SESSION: u32 = 1;

/// Processes that exist only in memory.
#[derive(Default)]
struct Fake {
    values: Mutex<BTreeMap<(ProcessKey, Property), Value>>,
    /// The processes that are not to be changed any more.
    guarded: Mutex<BTreeSet<ProcessKey>>,
}

impl Fake {
    /// A process as Windows starts it: no CPU Sets, normal priority.
    fn start(&self, process: ProcessKey) {
        let mut values = self.values.lock().unwrap();
        values.insert((process, Property::CpuSets), Value::cpu_sets([]));
        values.insert(
            (process, Property::Priority),
            Value::Priority(PriorityClass::Normal),
        );
    }

    fn exit(&self, process: ProcessKey) {
        self.values
            .lock()
            .unwrap()
            .retain(|(known, _), _| *known != process);
    }

    fn cores(&self, process: ProcessKey) -> Value {
        self.values.lock().unwrap()[&(process, Property::CpuSets)].clone()
    }

    /// Has every change to a process refused from now on, as something
    /// that guards a process does.
    fn guard(&self, process: ProcessKey) {
        self.guarded.lock().unwrap().insert(process);
    }
}

impl Processes for Fake {
    fn read(&self, process: ProcessKey, property: Property) -> Result<Value, ProcessError> {
        self.values
            .lock()
            .unwrap()
            .get(&(process, property))
            .cloned()
            .ok_or(ProcessError::Gone)
    }

    fn write(&self, process: ProcessKey, value: &Value) -> Result<(), ProcessError> {
        if self.guarded.lock().unwrap().contains(&process) {
            return Err(ProcessError::Denied);
        }
        let mut values = self.values.lock().unwrap();
        let slot = values
            .get_mut(&(process, value.property()))
            .ok_or(ProcessError::Gone)?;
        *slot = value.clone();
        Ok(())
    }
}

/// A machine that is made up: what it says is running, and what its
/// reports are doing.
#[derive(Default)]
struct World {
    fake: Fake,
    running: Mutex<Vec<Facts>>,
    lost: AtomicBool,
    ended: AtomicBool,
    /// How often it was asked what is running.
    looks: AtomicUsize,
}

impl World {
    /// Starts an ordinary program of the user and lists it as running.
    fn start(&self, pid: u32, name: &str) -> Facts {
        let image = Image::Path(format!(r"C:\Programs\{name}").into());
        self.start_as(pid, Some(image), SESSION)
    }

    /// Starts a process that Windows calls `image`, in `session`, and
    /// lists it as running.
    fn start_as(&self, pid: u32, image: Option<Image>, session: u32) -> Facts {
        let facts = Facts {
            process: ProcessKey {
                pid,
                created: u64::from(pid),
            },
            sequence: Some(u64::from(pid)),
            parent: None,
            image,
            session: Some(session),
        };
        self.fake.start(facts.process);
        self.running.lock().unwrap().push(facts.clone());
        facts
    }

    /// Has Windows call a process that is listed as running `image` from
    /// now on.
    fn name(&self, process: ProcessKey, image: &Image) {
        let mut running = self.running.lock().unwrap();
        if let Some(facts) = running.iter_mut().find(|facts| facts.process == process) {
            facts.image = Some(image.clone());
        }
    }

    /// Ends a program without a report of it.
    fn exit(&self, facts: &Facts) {
        self.fake.exit(facts.process);
        self.running
            .lock()
            .unwrap()
            .retain(|running| running.process != facts.process);
    }
}

impl Surroundings for World {
    fn running(&self) -> Result<Vec<Facts>, ProcessError> {
        self.looks.fetch_add(1, Ordering::Relaxed);
        Ok(self.running.lock().unwrap().clone())
    }

    fn facts_of(&self, subject: Subject, _parent: Option<u32>) -> Option<Facts> {
        let running = self.running.lock().unwrap();
        running
            .iter()
            .find(|facts| facts.process.pid == subject.pid)
            .cloned()
    }

    fn lost_reports(&self) -> bool {
        self.lost.swap(false, Ordering::Relaxed)
    }

    fn reports_ended(&self) -> bool {
        self.ended.load(Ordering::Relaxed)
    }
}

/// The CPU Sets of a core group on the processor of the made-up machine.
fn sets(group: &str) -> Value {
    let topology = ryzen_9950x3d();
    let selection = topology.resolve(group.parse().unwrap()).unwrap();
    Value::cpu_sets(selection.ids().into_iter().map(|id| id.0))
}

/// A report that means nothing to the engine: the exit of a process it
/// never knew. It still wakes the loop.
fn idle_report() -> Input {
    Input::Event(ProcessEvent::Exited {
        process: Subject {
            pid: 999_999,
            created: Some(1),
        },
    })
}

/// Waits for a report that `wanted` picks out, and returns what it made of
/// it.
fn wait_for<T>(reports: &Receiver<Report>, mut wanted: impl FnMut(&Report) -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let report = reports
            .recv_timeout(left)
            .expect("the report did not come in time");
        if let Some(found) = wanted(&report) {
            return found;
        }
    }
}

fn ready(report: &Report) -> Option<usize> {
    match report {
        Report::Ready { processes } => Some(*processes),
        _ => None,
    }
}

/// The placement of `process` by `[background]`, if that is what a report
/// is.
fn moved(report: &Report, process: ProcessKey) -> Option<()> {
    match report {
        Report::Notice(Notice::Placed {
            process: placed,
            source: Source::Background,
            ..
        }) if *placed == process => Some(()),
        _ => None,
    }
}

/// Asks for a stop when it goes out of scope, so that a test that fails
/// does not leave the loop running, and the test waiting for it for ever.
struct StopAtTheEnd(Remote);

impl Drop for StopAtTheEnd {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Sets a flag when it goes out of scope, however that comes about.
struct SetAtTheEnd<'a>(&'a AtomicBool);

impl Drop for SetAtTheEnd<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Waits until the loop has ended by itself: the reports stop coming for
/// good when the thread that makes them is gone.
fn wait_until_over(reports: &Receiver<Report>) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match reports.recv_timeout(left) {
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("the loop did not end in time"),
        }
    }
}

/// Serves a made-up machine on a thread of its own while `test` plays the
/// machine, and returns how serving ended. Every process is looked at
/// again after `look_again`.
fn pumping(
    world: &World,
    look_again: Duration,
    test: impl FnOnce(&SyncSender<Input>, &Receiver<Report>),
) -> Served {
    let pace = Pace {
        look_again,
        roster_apart: Duration::from_millis(200),
        lost_again: LOST_AGAIN,
    };
    pumping_at(world, pace, test)
}

/// [`pumping`] at a pace that is the test's to choose altogether.
fn pumping_at(
    world: &World,
    pace: Pace,
    test: impl FnOnce(&SyncSender<Input>, &Receiver<Report>),
) -> Served {
    let dir = TempDir::new("run-pump");
    pumping_in(dir.path(), world, pace, test).0
}

/// [`pumping_at`] with the journal in a directory the test knows. It also
/// returns the reports `test` left unread: those of everything being put
/// back at the end, after whatever came before them.
fn pumping_in(
    dir: &Path,
    world: &World,
    pace: Pace,
    test: impl FnOnce(&SyncSender<Input>, &Receiver<Report>),
) -> (Served, Vec<Report>) {
    with_remote(dir, world, pace, |remote, reports| {
        test(&remote.inbox, reports);
    })
}

fn with_remote(
    dir: &Path,
    world: &World,
    pace: Pace,
    test: impl FnOnce(&Remote, &Receiver<Report>),
) -> (Served, Vec<Report>) {
    let inbox = Inbox::new();
    let (sender, stopper) = (inbox.remote(), inbox.remote());
    let (told, reports) = mpsc::channel();
    thread::scope(|scope| {
        let pumping = scope.spawn(move || {
            let host = Host {
                pid: 4,
                session: SESSION,
                windows: r"C:\Windows".to_owned(),
            };
            let prepare = |config: Config| Setup::new(config, &ryzen_9950x3d(), host.clone());
            let setup = prepare(Config::parse(CONFIG).unwrap()).unwrap();
            let (journal, _) = Journal::open(dir).unwrap();
            let (engine, _) = Engine::new(setup, Applier::new(&world.fake, journal)).unwrap();
            pump_and_stop(engine, world, &inbox, pace, &prepare, &mut |report| {
                let _ = told.send(report);
            })
        });
        {
            // Whatever the test does, even if it panics, the loop is not
            // left running: the scope waits for it.
            let _stop = StopAtTheEnd(stopper);
            test(&sender, &reports);
        }
        let served = pumping.join().unwrap();
        // The thread is gone, and with it the last of those who report.
        (served, reports.iter().collect())
    })
}

impl Served {
    /// Fails the test unless serving went on until it was asked to stop,
    /// and then put everything back.
    #[track_caller]
    fn ended_well(&self) {
        assert!(self.errors.is_empty() && self.left == 0, "{self:?}");
    }
}

#[test]
fn every_process_is_looked_at_when_serving_starts() {
    let world = World::default();
    let browser = world.start(100, "browser.exe");
    let game = world.start(200, "game.exe");

    let served = pumping(&world, Duration::from_secs(60), |_, reports| {
        assert_eq!(wait_for(reports, ready), 2);
        assert_eq!(world.fake.cores(game.process), sets("cache"));
        assert_eq!(world.fake.cores(browser.process), sets("freq"));
    });

    // A stop is how serving ends well, and everything is put back.
    served.ended_well();
    assert_eq!(world.fake.cores(game.process), Value::cpu_sets([]));
    assert_eq!(world.fake.cores(browser.process), Value::cpu_sets([]));
}

#[test]
fn a_reported_start_is_placed_and_a_reported_exit_is_acted_on() {
    let world = World::default();
    let browser = world.start(100, "browser.exe");

    pumping(&world, Duration::from_secs(60), |inbox, reports| {
        wait_for(reports, ready);
        let game = world.start(200, "game.exe");
        let started = ProcessEvent::Started {
            process: Subject {
                pid: 200,
                created: Some(200),
            },
            parent: None,
        };
        inbox.send(Input::Event(started)).unwrap();
        wait_for(reports, |report| moved(report, browser.process));
        assert_eq!(world.fake.cores(game.process), sets("cache"));

        world.exit(&game);
        let exited = ProcessEvent::Exited {
            process: Subject {
                pid: 200,
                created: Some(200),
            },
        };
        inbox.send(Input::Event(exited)).unwrap();
        wait_for(reports, |report| {
            matches!(report, Report::Notice(Notice::BackgroundOff)).then_some(())
        });
    })
    .ended_well();
}

#[test]
fn the_look_at_every_process_does_not_wait_for_a_quiet_moment() {
    let world = World::default();
    world.start(100, "browser.exe");
    let game = world.start(200, "game.exe");

    pumping(&world, Duration::from_millis(200), |inbox, reports| {
        wait_for(reports, ready);
        // The game exits and Windows drops the report of it, while other
        // reports keep coming far more often than the look is due.
        world.exit(&game);
        let done = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    // Never waiting on the inbox, so that this ends when
                    // it is told to whatever has become of the loop.
                    let _ = inbox.try_send(idle_report());
                    thread::sleep(Duration::from_millis(10));
                }
            });
            // Set even if the wait below gives up, or the scope would wait
            // for the thread above for ever.
            let _done = SetAtTheEnd(&done);
            // Only the look can find that the game is gone.
            wait_for(reports, |report| {
                matches!(report, Report::Notice(Notice::BackgroundOff)).then_some(())
            });
        });
    })
    .ended_well();
}

#[test]
fn lost_reports_make_the_engine_look_before_it_believes_the_next() {
    let world = World::default();
    world.start(100, "game.exe");

    pumping(&world, Duration::from_secs(60), |inbox, reports| {
        wait_for(reports, ready);
        // An editor starts, and the report of it is lost.
        let editor = world.start(300, "editor.exe");
        world.lost.store(true, Ordering::Relaxed);
        inbox.send(idle_report()).unwrap();

        wait_for(reports, lost);
        wait_for(reports, |report| moved(report, editor.process));
    })
    .ended_well();
}

fn lost(report: &Report) -> Option<()> {
    matches!(report, Report::LostReports).then_some(())
}

#[test]
fn reports_that_keep_being_lost_do_not_keep_the_engine_from_the_reports() {
    let world = World::default();
    let browser = world.start(100, "browser.exe");
    // So long that it does not come round while the test runs: whatever
    // is seen below, no second look for lost reports is behind it.
    let pace = Pace {
        look_again: Duration::from_secs(60),
        roster_apart: Duration::from_millis(200),
        lost_again: Duration::from_secs(60),
    };

    pumping_at(&world, pace, |inbox, reports| {
        wait_for(reports, ready);
        // The first loss is looked into at once.
        world.lost.store(true, Ordering::Relaxed);
        inbox.send(idle_report()).unwrap();
        wait_for(reports, lost);

        // Then reports come thick and fast, and more are lost with each
        // one that is dealt with.
        for _ in 0..500 {
            world.lost.store(true, Ordering::Relaxed);
            inbox.send(idle_report()).unwrap();
        }
        // Among them, a game starts. Its report is acted on as it comes,
        // not when every process is next looked at.
        let game = world.start(200, "game.exe");
        world.lost.store(true, Ordering::Relaxed);
        let started = ProcessEvent::Started {
            process: Subject {
                pid: 200,
                created: Some(200),
            },
            parent: None,
        };
        inbox.send(Input::Event(started)).unwrap();

        // Until the browser is moved out of the game's way, nothing more
        // is said about lost reports...
        let mut said_again = 0;
        wait_for(reports, |report| {
            said_again += usize::from(lost(report).is_some());
            moved(report, browser.process)
        });
        assert_eq!(said_again, 0);
        assert_eq!(world.fake.cores(game.process), sets("cache"));
        // ...and every process was looked at twice in all: when serving
        // started, and for the first loss.
        assert_eq!(world.looks.load(Ordering::Relaxed), 2);
    })
    .ended_well();
}

#[test]
fn lost_reports_that_wait_their_turn_are_looked_into_without_another_report() {
    let world = World::default();
    world.start(100, "game.exe");
    let pace = Pace {
        look_again: Duration::from_secs(60),
        roster_apart: Duration::from_millis(200),
        lost_again: Duration::from_millis(300),
    };

    pumping_at(&world, pace, |inbox, reports| {
        wait_for(reports, ready);
        let before = Instant::now();
        world.lost.store(true, Ordering::Relaxed);
        inbox.send(idle_report()).unwrap();
        wait_for(reports, lost);

        // An editor starts, and the report of it is lost, right after
        // every process was looked at. Nothing else is reported after
        // that.
        let editor = world.start(300, "editor.exe");
        world.lost.store(true, Ordering::Relaxed);
        inbox.send(idle_report()).unwrap();

        // It is found all the same, once the time is up and not before.
        wait_for(reports, lost);
        assert!(
            before.elapsed() >= pace.lost_again,
            "{:?}",
            before.elapsed()
        );
        wait_for(reports, |report| moved(report, editor.process));
    })
    .ended_well();
}

#[test]
fn reports_lost_while_paused_ask_for_nothing_when_placing_goes_on() {
    let world = World::default();
    world.start(100, "game.exe");

    pumping(&world, Duration::from_secs(60), |inbox, reports| {
        wait_for(reports, ready);
        inbox.send(Input::Pause).unwrap();
        wait_for(reports, |report| {
            is(report, |report| matches!(report, Report::Paused))
        });
        world.lost.store(true, Ordering::Relaxed);
        inbox.send(idle_report()).unwrap();
        inbox.send(Input::Resume).unwrap();
        wait_for(reports, |report| {
            is(report, |report| matches!(report, Report::Resumed))
        });
        // Going on looks at every process anyway, and places the game
        // again. A report that follows finds nothing left over from the
        // pause to look into.
        wait_for(reports, |report| {
            is(report, |report| {
                matches!(report, Report::Notice(Notice::Placed { process, .. }) if process.pid == 100)
            })
        });
        let looks = world.looks.load(Ordering::Relaxed);
        inbox.send(idle_report()).unwrap();
        inbox.send(Input::Pause).unwrap();
        let mut said = 0;
        wait_for(reports, |report| {
            said += usize::from(lost(report).is_some());
            is(report, |report| matches!(report, Report::Paused))
        });
        assert_eq!(said, 0);
        assert_eq!(world.looks.load(Ordering::Relaxed), looks);
    })
    .ended_well();
}

#[test]
fn reports_that_ended_end_serving() {
    let world = World::default();
    world.start(100, "browser.exe");

    let served = pumping(&world, Duration::from_secs(60), |inbox, reports| {
        wait_for(reports, ready);
        world.ended.store(true, Ordering::Relaxed);
        inbox.send(idle_report()).unwrap();
        // The loop ends by itself, before the stop that follows every
        // test is asked for.
        wait_until_over(reports);
    });

    assert!(
        matches!(served.errors.as_slice(), [RunError::WatchEnded]),
        "{served:?}"
    );
    // Everything was put back all the same.
    assert_eq!(served.left, 0);
}

/// A pace at which nothing is looked at again while a test runs.
fn unhurried() -> Pace {
    Pace {
        look_again: Duration::from_secs(60),
        roster_apart: Duration::from_millis(200),
        lost_again: LOST_AGAIN,
    }
}

#[test]
fn what_could_not_be_put_back_when_serving_ended_is_counted_and_said() {
    let world = World::default();
    let browser = world.start(100, "browser.exe");
    let game = world.start(200, "game.exe");
    let dir = TempDir::new("run-left");

    let (served, last) = pumping_in(dir.path(), &world, unhurried(), |_, reports| {
        wait_for(reports, ready);
        // From here on Windows will not let the game be changed.
        world.fake.guard(game.process);
    });

    // Serving was asked to stop, and nothing else went wrong...
    assert!(served.errors.is_empty(), "{served:?}");
    // ...but the game keeps the cores it was given, which is counted...
    assert_eq!(served.left, 1);
    assert_eq!(world.fake.cores(game.process), sets("cache"));
    assert_eq!(world.fake.cores(browser.process), Value::cpu_sets([]));
    // ...and said...
    let said = last.iter().any(|report| {
        matches!(
            report,
            Report::Notice(Notice::Released { release, .. })
                if release.process == game.process
                    && release.outcome == Err(ProcessError::Denied)
        )
    });
    assert!(said, "{last:?}");
    // ...and stays on record, for the next run to try again.
    let (journal, _) = Journal::open(dir.path()).unwrap();
    assert_eq!(journal.len(), 1);
    assert!(journal.get(game.process, Property::CpuSets).is_some());
}

#[test]
fn neither_what_ended_serving_nor_what_went_wrong_after_it_is_left_out() {
    let world = World::default();
    let game = world.start(200, "game.exe");
    let dir = TempDir::new("run-two-errors");

    let (served, _) = pumping_in(dir.path(), &world, unhurried(), |inbox, reports| {
        wait_for(reports, ready);
        // A folder where the journal's scratch file belongs makes every
        // save fail from here on.
        fs::create_dir(dir.path().join("journal.new")).unwrap();
        // And then the reports end, which ends serving.
        world.ended.store(true, Ordering::Relaxed);
        inbox.send(idle_report()).unwrap();
        wait_until_over(reports);
    });

    assert!(
        matches!(
            served.errors.as_slice(),
            [
                RunError::WatchEnded,
                RunError::PutBack(JournalError::Io { .. })
            ]
        ),
        "{served:?}"
    );
    // The game was put back all the same: only the record of it is not
    // up to date.
    assert_eq!(world.fake.cores(game.process), Value::cpu_sets([]));
}

#[test]
fn forwarding_stops_when_told_even_with_a_full_inbox() {
    let (reports, events) = mpsc::channel();
    let (inbox, _never_read) = sync_channel(1);
    for _ in 0..3 {
        reports
            .send(ProcessEvent::Exited {
                process: Subject {
                    pid: 1,
                    created: None,
                },
            })
            .unwrap();
    }
    let forwarding = Forwarding::start(events, inbox).unwrap();
    // It is now stuck on an inbox that is full and that nobody reads,
    // with the source of its reports still there.
    thread::sleep(Duration::from_millis(50));
    assert!(!forwarding.thread.is_finished());

    let before = Instant::now();
    forwarding.end();
    assert!(before.elapsed() < Duration::from_secs(5));
    drop(reports);
}

#[test]
fn forwarding_ends_when_the_source_of_reports_is_gone() {
    let (reports, events) = mpsc::channel::<ProcessEvent>();
    let (inbox, received) = sync_channel(4);
    let forwarding = Forwarding::start(events, inbox).unwrap();
    reports
        .send(ProcessEvent::Exited {
            process: Subject {
                pid: 7,
                created: None,
            },
        })
        .unwrap();
    assert!(matches!(
        received.recv_timeout(Duration::from_secs(5)),
        Ok(Input::Event(ProcessEvent::Exited { process })) if process.pid == 7
    ));

    // The watcher is dropped before the forwarding is ended.
    drop(reports);
    forwarding.end();
}

/// A session name of this test's own, so that no test touches the session
/// a running corelane depends on.
fn session(tag: &str) -> String {
    format!("corelane-test-{}-{tag}", std::process::id())
}

#[test]
fn every_running_process_is_described_by_itself() {
    let target = Target::start();

    let running = running().unwrap();

    let own = std::process::id();
    assert!(running.iter().any(|facts| facts.process.pid == own));
    let child = running
        .iter()
        .find(|facts| facts.process == target.key)
        .unwrap();
    assert_eq!(child.parent, Some(own));
    assert!(matches!(child.image, Some(Image::Path(_))));
    assert_eq!(child.session, session_of(own));
}

#[test]
fn a_reported_start_is_matched_with_the_process_that_has_the_id() {
    let mut target = Target::start();
    let own = std::process::id();
    let reported = Subject {
        pid: target.key.pid,
        created: Some(target.key.created),
    };

    // What Windows has on record for the process comes before what the
    // report says.
    let facts = facts_of(reported, Some(7)).unwrap();
    assert_eq!(facts.process, target.key);
    assert_eq!(facts.parent, Some(own));
    assert!(matches!(facts.image, Some(Image::Path(_))));
    assert_eq!(facts.session, session_of(own));

    // A report without a creation time is about whoever has the id now.
    let bare = Subject {
        created: None,
        ..reported
    };
    assert_eq!(facts_of(bare, None).unwrap().process, target.key);

    // A report that names another process than the one that has the id is
    // about a process that is gone.
    let earlier = Subject {
        created: Some(target.key.created - 1),
        ..reported
    };
    assert_eq!(facts_of(earlier, None), None);

    // And so is a report about a process that has exited since.
    target.finish();
    assert_eq!(facts_of(reported, None), None);
    assert_eq!(facts_of(bare, None), None);
}

#[test]
fn the_host_is_this_process_on_this_windows() {
    let host = host().unwrap();
    assert_eq!(host.pid, std::process::id());
    assert_eq!(Some(host.session), session_of(host.pid));
    let windows = Path::new(&host.windows);
    assert!(windows.is_absolute(), "{}", windows.display());
    assert!(windows.join("System32").is_dir(), "{}", windows.display());
}

#[test]
fn a_stopper_wakes_the_engine_and_learns_when_serving_has_ended() {
    let inbox = Inbox::new();
    let stopper = inbox.remote();

    // Nobody serves, so nothing ends; but the request is there to be seen.
    assert!(!stopper.stop_and_wait(Duration::from_millis(10)));
    assert!(inbox.stop.load(Ordering::Relaxed));
    assert!(matches!(inbox.receiver.try_recv(), Ok(Input::Stop)));

    drop(Ending(Arc::clone(&inbox.ended)));
    assert!(stopper.clone().stop_and_wait(Duration::from_millis(10)));
}

#[test]
fn a_stop_asked_for_beforehand_ends_serving_before_it_begins_to_wait() {
    let dir = TempDir::new("run-stopped");
    let inbox = Inbox::new();
    let stopper = inbox.remote();
    stopper.stop();
    // No rules, so no process is changed even where serving is possible.
    let config = Config::parse("").unwrap();
    let name = session("stopped");

    let served = serve_in(dir.path(), Some(&name), config, &inbox, |_| {});

    // Without administrator rights the session cannot be started; with
    // them, serving starts and stops at once. Either way it has ended, and
    // has left no session behind.
    assert!(
        matches!(served.errors.as_slice(), [] | [RunError::Watch(_)]),
        "{served:?}"
    );
    assert!(stopper.stop_and_wait(Duration::from_millis(10)));
    assert!(!matches!(
        Watcher::stop_leftover_named(dir.path(), &name),
        Ok(true)
    ));
}

/// What a corelane that changes a program of its own and is gone without
/// putting anything back leaves in `dir`: the program, the priority it
/// had, and the one it was given.
fn left_by_a_run_that_died(dir: &Path) -> (Target, Value, Value) {
    let target = Target::start();
    let before = System.read(target.key, Property::Priority).unwrap();
    let changed = another_priority(&before);
    let (journal, _) = Journal::open(dir).unwrap();
    let mut applier = Applier::new(System, journal);
    assert_eq!(
        applier.apply(&[(target.key, changed.clone())]).unwrap(),
        [Ok(Applied::Changed)]
    );
    drop(applier);
    (target, before, changed)
}

/// How often `reports` say that what an earlier run left of `process` was
/// put back.
fn recoveries(reports: &[Report], process: ProcessKey) -> usize {
    reports
        .iter()
        .filter(|report| {
            matches!(
                report,
                Report::Notice(Notice::Recovered(release))
                    if release.process == process
                        && release.outcome == Ok(Released::Restored)
            )
        })
        .count()
}

#[test]
fn what_an_earlier_run_left_is_put_back_even_if_serving_cannot_start() {
    let dir = TempDir::new("run-leftovers");
    let (target, before, changed) = left_by_a_run_that_died(dir.path());
    assert_eq!(System.read(target.key, Property::Priority), Ok(changed));

    let inbox = Inbox::new();
    inbox.remote().stop();
    let config = Config::parse("").unwrap();
    let name = session("leftovers");
    let mut reports = Vec::new();
    let served = serve_in(dir.path(), Some(&name), config, &inbox, |report| {
        reports.push(report);
    });

    // Without administrator rights nothing can be listened for, and
    // serving does not start; with them, it starts and stops at once.
    assert!(
        matches!(served.errors.as_slice(), [] | [RunError::Watch(_)]),
        "{served:?}"
    );
    // Either way the program has back what it had, which is said once,
    // and nothing stays on record.
    assert_eq!(System.read(target.key, Property::Priority), Ok(before));
    assert_eq!(recoveries(&reports, target.key), 1, "{reports:?}");
    assert_eq!(served.left, 0);
    let (journal, _) = Journal::open(dir.path()).unwrap();
    assert!(journal.is_empty());
    let _ = Watcher::stop_leftover_named(dir.path(), &name);
}

#[test]
fn what_an_earlier_run_left_can_be_put_back_without_serving() {
    let dir = TempDir::new("run-recover");
    let (target, before, _) = left_by_a_run_that_died(dir.path());

    let mut reports = Vec::new();
    let recovered = recover_in(dir.path(), &mut |report| reports.push(report)).unwrap();

    assert_eq!(recovered, Recovered::Done { left: 0 });
    assert_eq!(System.read(target.key, Property::Priority), Ok(before));
    assert_eq!(recoveries(&reports, target.key), 1, "{reports:?}");
    // The journal is empty, and free for the next corelane.
    let (journal, _) = Journal::open(dir.path()).unwrap();
    assert!(journal.is_empty());
}

#[test]
fn a_journal_another_corelane_has_is_left_to_it() {
    let dir = TempDir::new("run-recover-in-use");
    let (target, _, changed) = left_by_a_run_that_died(dir.path());
    let (running, _) = Journal::open(dir.path()).unwrap();

    let mut reports = Vec::new();
    let recovered = recover_in(dir.path(), &mut |report| reports.push(report)).unwrap();

    // Not an error, and nothing was done: that corelane looks after it.
    assert_eq!(recovered, Recovered::InUse);
    assert!(reports.is_empty(), "{reports:?}");
    assert_eq!(System.read(target.key, Property::Priority), Ok(changed));
    assert_eq!(running.len(), 1);
}

#[test]
fn a_journal_that_cannot_be_read_is_said_to_be_when_putting_back() {
    let dir = TempDir::new("run-recover-damaged");
    fs::write(dir.path().join("journal"), "what is this\n").unwrap();

    let mut reports = Vec::new();
    let recovered = recover_in(dir.path(), &mut |report| reports.push(report)).unwrap();

    assert_eq!(recovered, Recovered::Done { left: 0 });
    assert!(
        matches!(reports.as_slice(), [Report::DamagedJournal(_)]),
        "{reports:?}"
    );
}

#[test]
fn what_cannot_be_put_back_at_the_start_is_counted_and_kept_on_record() {
    let dir = TempDir::new("run-recover-left");
    let fake = Fake::default();
    let (browser, game) = (
        ProcessKey {
            pid: 100,
            created: 100,
        },
        ProcessKey {
            pid: 200,
            created: 200,
        },
    );
    fake.start(browser);
    fake.start(game);
    // A run that moved both and is gone without putting anything back.
    let (journal, _) = Journal::open(dir.path()).unwrap();
    let mut applier = Applier::new(&fake, journal);
    let moved = [(browser, sets("freq")), (game, sets("cache"))];
    assert_eq!(applier.apply(&moved).unwrap(), [Ok(Applied::Changed); 2]);
    drop(applier);
    // Windows will not let the game be changed any more.
    fake.guard(game);

    let mut reports = Vec::new();
    let (applier, recovered) =
        take_over(dir.path(), &fake, &mut |report| reports.push(report)).unwrap();

    assert_eq!(fake.cores(browser), Value::cpu_sets([]));
    assert_eq!(fake.cores(game), sets("cache"));
    assert_eq!(not_put_back(&recovered), 1);
    assert_eq!(reports.len(), 2, "{reports:?}");
    // What could not be put back is what the journal still lists.
    assert_eq!(applier.journal().len(), 1);
    assert_eq!(
        applier.journal().get(game, Property::CpuSets),
        Some(&Change::new(Value::cpu_sets([]), sets("cache")))
    );
}

#[test]
fn what_was_told_a_moment_ago_is_not_told_again() {
    let release = |pid, outcome| {
        Notice::Recovered(Release {
            process: ProcessKey { pid, created: 1 },
            property: Property::CpuSets,
            outcome,
        })
    };
    let told = [
        release(1, Ok(Released::Restored)),
        release(2, Err(ProcessError::Denied)),
        release(3, Err(ProcessError::Denied)),
    ];
    // The second try comes to the same for one program, and to something
    // else for the other.
    let again = vec![
        release(2, Err(ProcessError::Denied)),
        release(3, Ok(Released::Restored)),
    ];

    assert_eq!(news(again, &told), [release(3, Ok(Released::Restored))]);
}

/// Serving on a thread of its own, for a test. However the test ends,
/// serving is stopped and waited for, and its session is stopped if it is
/// still going.
struct Serving {
    stopper: Remote,
    thread: Option<JoinHandle<Served>>,
    dir: TempDir,
    session: String,
}

impl Serving {
    fn stop(&mut self) -> Option<Served> {
        let _ = self.stopper.stop_and_wait(Duration::from_secs(20));
        self.thread.take()?.join().ok()
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.stop();
        let _ = Watcher::stop_leftover_named(self.dir.path(), &self.session);
    }
}

#[test]
#[ignore = "needs administrator rights"]
fn elevated_serving_places_programs_and_puts_them_back() {
    // One program that runs before serving starts, to be found by looking
    // at every process.
    let early = Target::start();
    let before = System.read(early.key, Property::Priority).unwrap();
    // A priority other than the one the programs of these tests start
    // with, which they have from the test program.
    let (word, class) = if before == Value::Priority(PriorityClass::Normal) {
        ("below-normal", PriorityClass::BelowNormal)
    } else {
        ("normal", PriorityClass::Normal)
    };
    let wanted = Value::Priority(class);
    // The programs are this test program run again.
    let exe = std::env::current_exe().unwrap();
    let name = exe.file_name().unwrap().to_str().unwrap();
    let config = format!("[[rule]]\nname = \"{name}\"\ncores = \"all\"\npriority = \"{word}\"\n");
    let config = Config::parse(&config).unwrap();

    let inbox = Inbox::new();
    let (told, reports) = mpsc::channel();
    let dir = TempDir::new("run-serve");
    let mut serving = Serving {
        stopper: inbox.remote(),
        thread: None,
        session: session("serve"),
        dir,
    };
    serving.thread = Some(thread::spawn({
        let dir = serving.dir.path().to_owned();
        let session = serving.session.clone();
        move || {
            serve_in(&dir, Some(&session), config, &inbox, |report| {
                let _ = told.send(report);
            })
        }
    }));

    let processes = wait_for(&reports, ready);
    assert!(processes > 1, "{processes}");
    assert_eq!(
        System.read(early.key, Property::Priority),
        Ok(wanted.clone())
    );
    // The test program itself matches the rule too, and is left alone.
    let own = System.key(std::process::id()).unwrap();
    assert_eq!(System.read(own, Property::Priority), Ok(before.clone()));

    // One that starts while serving, to be found by its start.
    let late = Target::start();
    let source = wait_for(&reports, |report| match report {
        Report::Notice(Notice::Placed {
            process,
            source,
            outcome,
            ..
        }) if *process == late.key => {
            assert!(outcome.is_ok(), "{outcome:?}");
            Some(*source)
        }
        _ => None,
    });
    assert_eq!(source, Source::Rule { line: 1 });
    assert_eq!(System.read(late.key, Property::Priority), Ok(wanted));

    // Stopping puts both back, and leaves no session behind.
    serving.stop().unwrap().ended_well();
    assert_eq!(
        System.read(early.key, Property::Priority),
        Ok(before.clone())
    );
    assert_eq!(System.read(late.key, Property::Priority), Ok(before));
    assert_eq!(
        Watcher::stop_leftover_named(serving.dir.path(), &serving.session).ok(),
        Some(false)
    );
}

fn is(report: &Report, wanted: fn(&Report) -> bool) -> Option<()> {
    wanted(report).then_some(())
}

#[test]
fn a_pause_puts_everything_back_until_placing_goes_on() {
    let world = World::default();
    let browser = world.start(100, "browser.exe");
    let game = world.start(200, "game.exe");

    // A look that comes often, to show that it places nothing meanwhile.
    pumping(&world, Duration::from_millis(50), |inbox, reports| {
        wait_for(reports, ready);
        assert_eq!(world.fake.cores(game.process), sets("cache"));

        inbox.send(Input::Pause).unwrap();
        wait_for(reports, |report| {
            is(report, |report| matches!(report, Report::Paused))
        });
        // Both are put back, in the order the engine knows them.
        wait_for(reports, |report| {
            is(report, |report| {
                matches!(report, Report::Notice(Notice::Released { release, .. }) if release.process.pid == 200)
            })
        });
        assert_eq!(world.fake.cores(game.process), Value::cpu_sets([]));
        assert_eq!(world.fake.cores(browser.process), Value::cpu_sets([]));

        // Neither a report of a start nor the look places anything now.
        let editor = world.start(300, "editor.exe");
        let started = ProcessEvent::Started {
            process: Subject {
                pid: 300,
                created: Some(300),
            },
            parent: None,
        };
        inbox.send(Input::Event(started)).unwrap();
        inbox.send(Input::Pause).unwrap();
        thread::sleep(Duration::from_millis(300));
        assert_eq!(world.fake.cores(game.process), Value::cpu_sets([]));
        assert_eq!(world.fake.cores(editor.process), Value::cpu_sets([]));

        // Going on places everything again, the newcomer included.
        inbox.send(Input::Resume).unwrap();
        wait_for(reports, |report| {
            is(report, |report| matches!(report, Report::Resumed))
        });
        wait_for(reports, |report| moved(report, editor.process));
        assert_eq!(world.fake.cores(game.process), sets("cache"));
        assert_eq!(world.fake.cores(browser.process), sets("freq"));
    })
    .ended_well();
}

#[test]
fn a_new_configuration_takes_effect_at_once() {
    let world = World::default();
    let browser = world.start(100, "browser.exe");
    let game = world.start(200, "game.exe");

    pumping(&world, Duration::from_secs(60), |inbox, reports| {
        wait_for(reports, ready);
        assert_eq!(world.fake.cores(game.process), sets("cache"));

        // The game goes to other cores, and nothing is said about the
        // background any more.
        let changed = "[[rule]]\nname = \"game.exe\"\ncores = \"ccd1\"\n";
        inbox
            .send(Input::Reload(Box::new(Config::parse(changed).unwrap())))
            .unwrap();
        wait_for(reports, |report| {
            is(report, |report| matches!(report, Report::Reloaded))
        });
        wait_for(reports, |report| {
            is(report, |report| {
                matches!(report, Report::Notice(Notice::Released { release, .. }) if release.process.pid == 100)
            })
        });
        assert_eq!(world.fake.cores(game.process), sets("ccd1"));
        assert_eq!(world.fake.cores(browser.process), Value::cpu_sets([]));
    })
    .ended_well();

    // A stop still puts back what the game had before any of it.
    assert_eq!(world.fake.cores(game.process), Value::cpu_sets([]));
}

#[test]
fn a_configuration_that_comes_in_while_paused_waits_for_placing_to_go_on() {
    let world = World::default();
    let game = world.start(200, "game.exe");

    pumping(&world, Duration::from_secs(60), |inbox, reports| {
        wait_for(reports, ready);
        inbox.send(Input::Pause).unwrap();
        wait_for(reports, |report| {
            is(report, |report| matches!(report, Report::Paused))
        });

        let changed = "[[rule]]\nname = \"game.exe\"\ncores = \"ccd1\"\n";
        inbox
            .send(Input::Reload(Box::new(Config::parse(changed).unwrap())))
            .unwrap();
        wait_for(reports, |report| {
            is(report, |report| matches!(report, Report::Reloaded))
        });
        assert_eq!(world.fake.cores(game.process), Value::cpu_sets([]));

        inbox.send(Input::Resume).unwrap();
        wait_for(reports, |report| {
            is(report, |report| {
                matches!(report, Report::Notice(Notice::Placed { process, .. }) if process.pid == 200)
            })
        });
        assert_eq!(world.fake.cores(game.process), sets("ccd1"));
    })
    .ended_well();
}

#[test]
fn a_remote_asks_without_waiting() {
    let inbox = Inbox::new();
    let remote = inbox.remote();

    assert!(remote.pause());
    assert!(remote.resume());
    assert!(remote.reload(Config::parse("").unwrap()));
    assert!(matches!(inbox.receiver.try_recv(), Ok(Input::Pause)));
    assert!(matches!(inbox.receiver.try_recv(), Ok(Input::Resume)));
    assert!(matches!(inbox.receiver.try_recv(), Ok(Input::Reload(_))));

    // An inbox that is full turns a request down instead of holding up
    // whoever makes it; a stop is heard all the same.
    while inbox.sender.try_send(idle_report()).is_ok() {}
    assert!(!remote.pause());
    assert!(!remote.reload(Config::parse("").unwrap()));
    remote.stop();
    assert!(inbox.stop.load(Ordering::Relaxed));
}

#[test]
fn a_remote_is_turned_down_once_nobody_will_read_what_it_asks() {
    // After a stop was asked for.
    let inbox = Inbox::new();
    let remote = inbox.remote();
    remote.stop();
    assert!(!remote.pause());
    assert!(!remote.resume());
    assert!(!remote.reload(Config::parse("").unwrap()));

    // After serving has ended, by itself.
    let inbox = Inbox::new();
    let remote = inbox.remote();
    drop(Ending(Arc::clone(&inbox.ended)));
    assert!(!remote.pause());
    assert!(!remote.resume());
    assert!(!remote.reload(Config::parse("").unwrap()));
    assert!(inbox.receiver.try_recv().is_err());
}

#[test]
fn nothing_is_said_to_apply_while_paused() {
    let world = World::default();
    let browser = world.start(100, "browser.exe");

    pumping(&world, Duration::from_secs(60), |inbox, reports| {
        wait_for(reports, ready);
        inbox.send(Input::Pause).unwrap();
        wait_for(reports, |report| {
            is(report, |report| matches!(report, Report::Paused))
        });

        // A configuration whose background applies at all times, which it
        // cannot do while nothing is placed.
        let always = "[background]\ncores = \"freq\"\nwhen = \"always\"\n";
        inbox
            .send(Input::Reload(Box::new(Config::parse(always).unwrap())))
            .unwrap();
        inbox.send(Input::Resume).unwrap();

        // Until placing goes on, nothing is said about the background...
        let mut said_early = false;
        wait_for(reports, |report| {
            said_early |= matches!(report, Report::Notice(Notice::BackgroundOn));
            is(report, |report| matches!(report, Report::Resumed))
        });
        assert!(!said_early);
        // ...and then it is, before the browser is moved.
        wait_for(reports, |report| {
            is(report, |report| {
                matches!(report, Report::Notice(Notice::BackgroundOn))
            })
        });
        wait_for(reports, |report| moved(report, browser.process));
        assert_eq!(world.fake.cores(browser.process), sets("freq"));
    })
    .ended_well();
}

#[test]
fn a_process_without_an_executable_file_is_placed_once_it_is_listed_by_its_name() {
    // A rule for the virtual machine of WSL 2, and a background that
    // applies at all times.
    let with_machine = "[[rule]]\nname = \"vmmemWSL\"\ncores = \"ccd1\"\n\n\
                        [background]\ncores = \"freq\"\nwhen = \"always\"\n";
    let world = World::default();
    let browser = world.start(100, "browser.exe");
    // Windows has no name yet for the first, which runs where the services
    // do. No rule is for the second, which is in the engine's own session.
    let machine = world.start_as(500, None, 0);
    let registry = world.start_as(600, Some(Image::Name("Registry".into())), SESSION);

    pumping(&world, Duration::from_millis(50), |inbox, reports| {
        wait_for(reports, ready);
        let config = Config::parse(with_machine).unwrap();
        inbox.send(Input::Reload(Box::new(config))).unwrap();
        wait_for(reports, |report| {
            is(report, |report| matches!(report, Report::Reloaded))
        });

        // The next look at every process finds it with its name, and with
        // that the rule that is for it.
        world.name(machine.process, &Image::Name("vmmemWSL".into()));
        let (image, source) = wait_for(reports, |report| match report {
            Report::Notice(Notice::Placed {
                process,
                image,
                source,
                ..
            }) if *process == machine.process => Some((image.clone(), *source)),
            _ => None,
        });
        assert_eq!(image, Some(Image::Name("vmmemWSL".into())));
        assert_eq!(source, Source::Rule { line: 1 });
        assert_eq!(world.fake.cores(machine.process), sets("ccd1"));
        // The background, which applies at all times now, has moved the
        // program and not the other process without an executable file.
        assert_eq!(world.fake.cores(browser.process), sets("freq"));
        assert_eq!(world.fake.cores(registry.process), Value::cpu_sets([]));
    })
    .ended_well();

    // A stop puts it back like any program.
    assert_eq!(world.fake.cores(machine.process), Value::cpu_sets([]));
    assert_eq!(world.fake.cores(browser.process), Value::cpu_sets([]));
}

fn roster(report: &Report) -> Option<Roster> {
    if let Report::Roster(list) = report {
        Some(list.clone())
    } else {
        None
    }
}

#[test]
fn the_roster_follows_ready_and_coalesces_starts_without_missing_the_exit() {
    let world = World::default();
    let game = world.start(100, "game.exe");
    pumping(&world, LOOK_AGAIN, |inbox, reports| {
        wait_for(reports, ready);
        wait_for(reports, |r| {
            roster(r).filter(|list| {
                list.games
                    .first()
                    .is_some_and(|m| m.process == game.process)
            })
        });
        for pid in 200..220 {
            world.start(pid, "render.exe");
            inbox
                .send(Input::Event(ProcessEvent::Started {
                    process: Subject {
                        pid,
                        created: Some(u64::from(pid)),
                    },
                    parent: None,
                }))
                .unwrap();
        }
        let mut count = 0;
        wait_for(reports, |r| {
            if let Report::Roster(list) = r {
                count += 1;
                return (list.apps.len() == 20).then_some(());
            }
            None
        });
        assert!(count < 20);
        world.exit(&game);
        inbox
            .send(Input::Event(ProcessEvent::Exited {
                process: Subject {
                    pid: 100,
                    created: Some(100),
                },
            }))
            .unwrap();
        wait_for(reports, |r| {
            roster(r).filter(|list| *list == Roster::default())
        });
    })
    .ended_well();
}

#[test]
fn a_request_to_place_again_is_answered_even_while_paused() {
    let world = World::default();
    let game = world.start(100, "game.exe");
    let app = world.start(101, "render.exe");
    let dir = TempDir::new("remote-reassert");
    with_remote(dir.path(), &world, unhurried(), |remote, reports| {
        wait_for(reports, ready);
        let ask = || {
            assert!(remote.reassert(vec![game.process, app.process]));
            wait_for(reports, |r| {
                if let Report::Reasserted(results) = r {
                    Some(results.iter().map(|r| r.process).collect::<Vec<_>>())
                } else {
                    None
                }
            })
        };
        assert_eq!(ask(), [game.process, app.process]);
        assert!(remote.pause());
        wait_for(reports, |r| {
            roster(r).filter(|list| *list == Roster::default())
        });
        assert_eq!(ask(), []);
    })
    .0
    .ended_well();
}
