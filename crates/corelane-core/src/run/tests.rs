//! Tests of serving on the machine the tests run on.

use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

use super::*;
use crate::engine::Source;
use crate::process::{PriorityClass, Processes as _, Property, Value};
use crate::testing::{Target, TempDir};

/// A session name of this test's own, so that no test touches the session
/// a running corelane depends on.
fn session(tag: &str) -> String {
    format!("corelane-test-{}-{tag}", std::process::id())
}

#[test]
fn every_running_process_is_described() {
    let target = Target::start();

    let running = running().unwrap();

    let own = std::process::id();
    assert!(running.iter().any(|facts| facts.process.pid == own));
    let child = running
        .iter()
        .find(|facts| facts.process == target.key)
        .unwrap();
    assert_eq!(child.parent, Some(own));
    assert!(child.image.is_some());
    assert_eq!(child.session, session_of(own));
}

#[test]
fn a_reported_start_is_matched_with_the_process_that_has_the_id() {
    let mut target = Target::start();
    let reported = Subject {
        pid: target.key.pid,
        created: Some(target.key.created),
    };

    let facts = facts_of(reported, Some(7)).unwrap();
    assert_eq!(facts.process, target.key);
    assert_eq!(facts.parent, Some(7));
    assert!(facts.image.is_some());
    assert_eq!(facts.session, session_of(std::process::id()));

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
    let stopper = inbox.stopper();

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
    let stopper = inbox.stopper();
    stopper.stop();
    // No rules, so no process is changed even where serving is possible.
    let config = Config::parse("").unwrap();

    let served = serve_in(
        dir.path(),
        Some(&session("stopped")),
        config,
        &inbox,
        |_| {},
    );

    // Without administrator rights the session cannot be started; with
    // them, serving starts and stops at once. Either way it has ended.
    assert!(
        matches!(served, Ok(()) | Err(RunError::Watch(_))),
        "{served:?}"
    );
    assert!(stopper.stop_and_wait(Duration::from_millis(10)));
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

#[test]
#[ignore = "needs administrator rights"]
fn elevated_serving_places_programs_and_puts_them_back() {
    let dir = TempDir::new("run-serve");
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
    let stopper = inbox.stopper();
    let (told, reports) = mpsc::channel();
    let serving = thread::spawn({
        let dir = dir.path().to_owned();
        move || {
            serve_in(&dir, Some(&session("serve")), config, &inbox, |report| {
                let _ = told.send(report);
            })
        }
    });

    let processes = wait_for(&reports, |report| match report {
        Report::Ready { processes } => Some(*processes),
        _ => None,
    });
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

    // Stopping puts both back.
    assert!(stopper.stop_and_wait(Duration::from_secs(20)));
    serving.join().unwrap().unwrap();
    assert_eq!(
        System.read(early.key, Property::Priority),
        Ok(before.clone())
    );
    assert_eq!(System.read(late.key, Property::Priority), Ok(before));
}
