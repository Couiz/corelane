//! Helpers shared by the tests of this crate.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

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
pub(crate) use child::{CHILD, Target, another_priority, some_processors};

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
            let child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", WAITING_TEST])
                .env(CHILD, "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let key = System.key(child.id()).unwrap();
            Self { child, key }
        }
    }

    impl Drop for Target {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// The CPU Sets of two processors of this machine and the affinity mask
    /// of one: values that a process does not have by default on any
    /// machine with more than one processor.
    pub(crate) fn some_processors() -> (Vec<u32>, u64) {
        let topology = topology::detect().unwrap();
        let processors: Vec<_> = topology
            .processors()
            .iter()
            .filter(|p| p.group == 0)
            .take(2)
            .collect();
        let ids = processors.iter().map(|p| p.id.0).collect();
        (ids, 1u64 << processors[0].index)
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
