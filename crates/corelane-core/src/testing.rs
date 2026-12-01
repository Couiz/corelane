//! Helpers shared by the tests of this crate.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::process::PriorityClass;

/// The priority class Windows starts a process in when the process that
/// starts it names none: the class of that process if it is idle or below
/// normal, and normal in every other case. `creator` is `None` for a
/// process whose creator is of no interest.
///
/// The stand-ins for Windows in the tests start their processes by this,
/// so that what a lowered process hands on is modelled in one place, and
/// not by the code that is being tested.
pub(crate) fn priority_at_start(creator: Option<PriorityClass>) -> PriorityClass {
    match creator {
        Some(class @ (PriorityClass::Idle | PriorityClass::BelowNormal)) => class,
        Some(_) | None => PriorityClass::Normal,
    }
}

/// A directory of its own for one test, removed when the test ends.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    /// Creates an empty directory. `name` only makes it recognisable.
    pub(crate) fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "corelane-test-{}-{unique}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(windows)]
pub(crate) use child::{CHILD, Target, another_priority, some_cpu_sets};

/// A process of our own for tests to read and change.
#[cfg(windows)]
mod child {
    use std::process::{Child, Command, Stdio};

    use crate::process::{PriorityClass, ProcessKey, System, Value};
    use crate::topology;

    /// Set in the environment of the process a test starts to act on.
    pub(crate) const CHILD: &str = "CORELANE_TEST_CHILD";

    /// The test that, started with [`CHILD`] set, does nothing but wait. It
    /// lives with the tests of `process::windows`.
    const WAITING_TEST: &str = "process::windows::tests::child_that_waits_to_be_changed";

    /// This test program again, running only the test that waits. Nothing
    /// else on the machine is touched, and the process is killed when the
    /// test that started it ends.
    pub(crate) struct Target {
        pub(crate) child: Child,
        pub(crate) key: ProcessKey,
    }

    impl Target {
        pub(crate) fn start() -> Self {
            Self::start_as("wait")
        }

        /// A process that exits with `code` once [`Target::finish`] lets it.
        pub(crate) fn start_exiting_with(code: i32) -> Self {
            Self::start_as(&format!("exit:{code}"))
        }

        fn start_as(mode: &str) -> Self {
            let child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", WAITING_TEST])
                .env(CHILD, mode)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let key = System.key(child.id()).unwrap();
            Self { child, key }
        }

        /// Lets the process end by itself and returns its exit code. The
        /// handle to it stays open, as it would in any parent.
        pub(crate) fn finish(&mut self) -> Option<i32> {
            drop(self.child.stdin.take());
            self.child.wait().unwrap().code()
        }
    }

    impl Drop for Target {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// The CPU Sets of up to two processors of this machine: a value no
    /// process has unless it was given it.
    pub(crate) fn some_cpu_sets() -> Value {
        let topology = topology::detect().unwrap();
        Value::cpu_sets(topology.processors().iter().take(2).map(|p| p.id.0))
    }

    /// A priority class other than the one a process has. What a new
    /// process starts with is not ours to assume: a child of a process that
    /// runs below normal priority, as under Task Scheduler, starts there
    /// too.
    pub(crate) fn another_priority(current: &Value) -> Value {
        let lower = Value::Priority(PriorityClass::BelowNormal);
        if *current == lower {
            Value::Priority(PriorityClass::Normal)
        } else {
            lower
        }
    }
}
