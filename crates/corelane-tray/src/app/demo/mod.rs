//! The app with a made-up computer, to look at what it shows in situations
//! the computer at hand is never in.
//!
//! The windows, the menus, the meter, the verdicts and the log are those of
//! the app. What it would ask Windows and what it would have Windows do goes
//! to `outside`, and this stands in the place of that: it has the same names.
//! So nothing in here places a program, asks about one or needs rights, and
//! what the demo keeps is in a folder beside it.
//!
//! [`world`] is the computer, [`situations`] what can be chosen, and
//! [`panel`] the window to choose it in.

// Everything looks from outside like what it stands for, which can fail.
#![allow(clippy::unnecessary_wraps, clippy::unused_self)]

pub(super) mod panel;
mod situations;
mod world;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use corelane_core::meter::CpuTimes;
use corelane_core::process::{Listed, Measured, ProcessError, ProcessKey};

use self::situations::State;
use self::world::world;

/// The configuration of the demo. It can be changed like any other, and what
/// is wrong in it is told like in any other. Which programs there are does
/// not depend on it.
const CONFIG: &str = "\
# The configuration of the corelane demo. Nothing is placed by it.
# Change something and save it, and LOGS tells what came of it.
schema = 1

[[rule]]
name = \"Starfall.exe\"
cores = [\"cache\", \"p-cores\"]
main = true

[background]
cores = [\"freq\", \"e-cores\"]
";

/// One with a mistake or two, for the situation that shows what comes of it.
const BROKEN: &str = "\
# The configuration of the corelane demo with mistakes in it. Put them right,
# save it, and the demo starts by itself.
schema = 1

[[rule]]
name = \"Starfall.exe\"
cores = \"v-cash\"
main = true

[background]
coers = \"freq\"
";

/// Where the demo keeps its things: beside the program, so that nothing is
/// left when that folder is deleted.
fn folder() -> io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name("corelane-demo-data"))
}

/// The data directory. That of corelane is only for administrators.
pub(super) struct DataDir(PathBuf);

impl DataDir {
    pub(super) fn open() -> io::Result<Self> {
        let folder = folder()?;
        fs::create_dir_all(&folder)?;
        let config = folder.join("config.toml");
        if !config.exists() {
            fs::write(config, CONFIG)?;
        }
        Ok(Self(folder))
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

pub(super) mod install {
    // An installer asks the corelane it finds by these to leave, and a second
    // one looks for the first by them. The demo is neither.
    pub(in crate::app) const TRAY_WINDOW_CLASS: &str = "corelane-demo-tray";
    pub(in crate::app) const TRAY_WINDOW_TITLE: &str = "corelane demo";
}

pub(super) mod paths {
    use super::{BROKEN, PathBuf, State, folder, fs, world};

    /// Any code will do: it is only shown.
    fn code(error: &std::io::Error) -> u32 {
        error.raw_os_error().unwrap_or_default().cast_unsigned()
    }

    pub(in crate::app) fn config_file() -> Result<PathBuf, u32> {
        let state = world().state();
        let name = match state {
            State::NoConfig => "not-there.toml",
            State::BadConfig => "with-mistakes.toml",
            _ => "config.toml",
        };
        Ok(folder().map_err(|error| code(&error))?.join(name))
    }

    /// Puts the mistakes back that somebody may have put right.
    pub(super) fn spoil() {
        if let Ok(folder) = folder() {
            // If it cannot be written, there is no configuration, which is
            // told as well.
            let _ = fs::write(folder.join("with-mistakes.toml"), BROKEN);
        }
    }

    pub(in crate::app) fn skins_folder() -> Result<PathBuf, u32> {
        Ok(folder().map_err(|error| code(&error))?.join("skins"))
    }
}

pub(super) mod topology {
    use std::convert::Infallible;

    use corelane_core::topology::{CpuSetId, Topology};

    use super::world;

    pub(in crate::app) fn detect() -> Result<Topology, Infallible> {
        Ok(world().topology().clone())
    }

    pub(in crate::app) fn parked() -> Result<Vec<CpuSetId>, Infallible> {
        Ok(world().parked())
    }
}

pub(super) fn processor_times() -> Result<Vec<CpuTimes>, ProcessError> {
    Ok(world().times())
}

/// The processes of the made-up computer.
pub(super) struct System;

/// What there is to know of one by its number.
pub(super) struct Details {
    pub(super) process: ProcessKey,
}

impl System {
    pub(super) fn details(self, pid: u32) -> Result<Details, ProcessError> {
        let process = world().process(pid).ok_or(ProcessError::Gone)?;
        Ok(Details { process })
    }

    pub(super) fn measure(self, process: ProcessKey) -> Result<Measured, ProcessError> {
        world().measure(process)
    }

    pub(super) fn times(self) -> Result<Vec<Listed>, ProcessError> {
        Ok(world().listed())
    }
}

pub(super) mod front {
    use std::sync::Arc;

    use corelane_core::config::Config;
    use corelane_core::meter::{CoreMap, CpuTimes, Front};
    use corelane_core::process::ProcessKey;
    use corelane_core::topology::Cpus;
    use windows_sys::Win32::Foundation::HWND;

    use super::world;

    /// No window belongs to a made-up program.
    pub(in crate::app) fn owner(_: HWND) -> Option<u32> {
        None
    }

    pub(in crate::app) fn uppermost() -> Option<(HWND, u32)> {
        None
    }

    /// The last look at the program in front.
    struct Look {
        process: ProcessKey,
        spent: u64,
        cpus: Option<Cpus>,
        processors: Vec<CpuTimes>,
    }

    #[derive(Default)]
    pub(in crate::app) struct Watch(Option<Look>);

    impl Watch {
        pub(in crate::app) fn rest(&mut self) {
            self.0 = None;
        }

        pub(in crate::app) fn look(
            &mut self,
            map: &CoreMap,
            _: impl Fn() -> Option<Arc<Config>>,
        ) -> Option<(Front, bool)> {
            let mut world = world();
            let processors = world.times();
            let (process, mut front, read) = world.front()?;
            let usage = map.usage([(&read.cpu_sets, read.affinity)]);
            let before = self.0.take().filter(|before| before.process == process);
            let first = before.is_none();
            let cpus = usage.map(|usage| usage.cpus);
            front.usage = usage.map(|usage| match before {
                Some(before) => {
                    let spent = read.cpu_time.checked_sub(before.spent);
                    usage.measured(before.cpus, spent, &before.processors, &processors)
                }
                None => usage,
            });
            self.0 = Some(Look {
                process,
                spent: read.cpu_time,
                cpus,
                processors,
            });
            Some((front, first))
        }

        /// Whether a process of this name is of the program found last.
        pub(in crate::app) fn found(&self, name: &str) -> bool {
            world()
                .front()
                .is_some_and(|(_, front, _)| front.file == name)
        }
    }
}

pub(super) mod unelevated {
    use std::ffi::OsStr;
    use std::fs;
    use std::io::{self, Write as _};
    use std::path::Path;
    use std::process::Command;

    use corelane_core::skin::files::{self, Choice};

    /// Opens a file of the demo with the program there is for such files.
    pub(in crate::app) fn open(file: &Path) -> io::Result<()> {
        Command::new("explorer.exe").arg(file).spawn().map(drop)
    }

    #[derive(Debug)]
    pub(in crate::app) struct Refused(String);

    impl std::fmt::Display for Refused {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }

    impl Refused {
        pub(in crate::app) fn is_late(&self) -> bool {
            false
        }
    }

    /// Does what `corelane.exe` would do with the folder of the skins.
    pub(in crate::app) fn corelane(arguments: &[&OsStr]) -> Result<bool, Refused> {
        let told = |error: io::Error| Refused(error.to_string());
        let folder = super::paths::skins_folder().map_err(|code| Refused(code.to_string()))?;
        fs::create_dir_all(&folder).map_err(told)?;
        let words: Vec<_> = arguments.iter().filter_map(|word| word.to_str()).collect();
        if let ["skin", "new", name, "--from", from] = words.as_slice() {
            let from = Choice::from_id(from).unwrap_or_default();
            let text = files::copy_of(&folder, &from).map_err(Refused)?;
            // Never in the place of one that is there.
            let file = fs::File::create_new(files::path(&folder, name));
            file.and_then(|mut file| file.write_all(text.as_bytes()))
                .map_err(told)?;
        }
        Ok(true)
    }
}

pub(super) mod run {
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
    use std::sync::{Arc, Condvar, Mutex, PoisonError};
    use std::thread;
    use std::time::Duration;

    use corelane_core::config::Config;
    use corelane_core::engine::Roster;
    use corelane_core::process::ProcessKey;
    pub(in crate::app) use corelane_core::run::{Recovered, Report, RunError, Served};

    use super::{State, world};

    /// How far apart the first few lists of the programs are, each of which
    /// asks for another sample. So a situation that was chosen is there soon.
    const SOON: Duration = Duration::from_millis(200);
    /// How many of those there are.
    const FIRST: u32 = 8;
    /// How long placing a program again takes.
    const PLACING: Duration = Duration::from_millis(600);

    enum Ask {
        Stop,
        Pause,
        Resume,
        Reload,
        Reassert(Vec<ProcessKey>),
    }

    /// Whether serving has ended.
    #[derive(Default)]
    struct Ended(Mutex<bool>, Condvar);

    pub(in crate::app) struct Inbox {
        remote: Remote,
        asked: Receiver<Ask>,
    }

    #[derive(Clone)]
    pub(in crate::app) struct Remote {
        ask: Sender<Ask>,
        ended: Arc<Ended>,
    }

    impl Inbox {
        pub(in crate::app) fn new() -> Self {
            let (ask, asked) = channel();
            let ended = Arc::default();
            Self {
                remote: Remote { ask, ended },
                asked,
            }
        }

        pub(in crate::app) fn remote(&self) -> Remote {
            self.remote.clone()
        }
    }

    impl Drop for Inbox {
        fn drop(&mut self) {
            let Ended(over, news) = &*self.remote.ended;
            *over.lock().unwrap_or_else(PoisonError::into_inner) = true;
            news.notify_all();
        }
    }

    impl Remote {
        fn tell(&self, ask: Ask) -> bool {
            self.ask.send(ask).is_ok()
        }

        pub(in crate::app) fn pause(&self) -> bool {
            self.tell(Ask::Pause)
        }

        pub(in crate::app) fn resume(&self) -> bool {
            self.tell(Ask::Resume)
        }

        pub(in crate::app) fn reload(&self, _: Config) -> bool {
            self.tell(Ask::Reload)
        }

        pub(in crate::app) fn reassert(&self, processes: Vec<ProcessKey>) -> bool {
            self.tell(Ask::Reassert(processes))
        }

        pub(in crate::app) fn stop_and_wait(&self, patience: Duration) -> bool {
            self.tell(Ask::Stop);
            let Ended(over, news) = &*self.ended;
            let over = over.lock().unwrap_or_else(PoisonError::into_inner);
            let waited = news.wait_timeout_while(over, patience, |over| !*over);
            *waited.unwrap_or_else(PoisonError::into_inner).0
        }
    }

    /// There is nothing to put back.
    pub(in crate::app) fn recover(_: impl FnMut(Report)) -> Result<Recovered, RunError> {
        Ok(Recovered::Done { left: 0 })
    }

    fn ended(errors: Vec<RunError>) -> Served {
        Served { errors, left: 0 }
    }

    /// Tells what the engine would, and places nothing.
    pub(in crate::app) fn serve(
        _: Config,
        inbox: &Inbox,
        mut report: impl FnMut(Report),
    ) -> Served {
        let state = world().state();
        let mut placing = false;
        // How many lists are still to come.
        let mut lists = 0;
        match state {
            State::Ended => return ended(vec![RunError::WatchEnded]),
            // It goes on looking for as long as this is chosen.
            State::Starting => {}
            State::Paused => {
                report(Report::Paused);
                report(Report::Roster(Roster::default()));
            }
            // Not that it is ready, which LOGS would tell each time.
            _ => {
                report(Report::Resumed);
                (placing, lists) = (true, FIRST);
            }
        }
        loop {
            if placing && lists > 0 {
                lists -= 1;
                let roster = world().roster();
                report(Report::Roster(roster));
            }
            let ask = if placing && lists > 0 {
                inbox.asked.recv_timeout(SOON)
            } else {
                let ask = inbox.asked.recv();
                ask.map_err(|_| RecvTimeoutError::Disconnected)
            };
            match ask {
                Err(RecvTimeoutError::Timeout) => {}
                Ok(Ask::Stop) | Err(RecvTimeoutError::Disconnected) => return ended(Vec::new()),
                Ok(Ask::Pause) => {
                    placing = false;
                    report(Report::Paused);
                    report(Report::Roster(Roster::default()));
                }
                Ok(Ask::Resume) => {
                    (placing, lists) = (true, FIRST);
                    report(Report::Resumed);
                }
                Ok(Ask::Reload) => report(Report::Reloaded),
                Ok(Ask::Reassert(processes)) => {
                    thread::sleep(PLACING);
                    let results = world().place_again(&processes);
                    report(Report::Reasserted(results));
                    lists = FIRST;
                }
            }
        }
    }
}
