//! The program somebody is working with, and what it uses. It is looked for
//! only while the core map is open and no main program runs.

use std::collections::{BTreeMap, BTreeSet};
use std::ptr::null_mut;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;
use std::time::{Duration, SystemTime};

use corelane_core::config::Config;
use corelane_core::meter::{CoreMap, CpuTimes, Front, processor_times, program_file, program_name};
use corelane_core::process::{Details, Image, ProcessError, ProcessKey, System, description};
use corelane_core::topology::Cpus;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GW_HWNDNEXT, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetTopWindow,
    GetWindow, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows_sys::core::w;

use crate::scene::since_1601;

/// Windows of the desktop itself: the background, the taskbar, the start
/// menu and the list of open windows.
const SHELL: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "XamlExplorerHostIslandWindow",
    "Windows.UI.Core.CoreWindow",
];
/// The frame Windows puts around an app from its store. The window of the
/// app is inside.
const FRAME: &str = "ApplicationFrameWindow";
/// How far down the pile of windows to look.
const DEEPEST: usize = 1000;
/// In how many looks every process is asked again what it is. Its id may
/// have passed to another one, or it did not answer the first time.
const ROUNDS: u32 = 32;

fn class(window: HWND) -> String {
    let mut name = [0; 64];
    let room = i32::try_from(name.len()).unwrap_or_default();
    // SAFETY: the buffer is writable for the length passed.
    let length = unsafe { GetClassNameW(window, name.as_mut_ptr(), room) };
    let length = usize::try_from(length).unwrap_or_default();
    String::from_utf16_lossy(name.get(..length).unwrap_or_default())
}

/// The process of a window, if there is one.
pub(super) fn owner(window: HWND) -> Option<u32> {
    let mut process = 0;
    // SAFETY: a window that is gone is refused, and the id is writable.
    unsafe { GetWindowThreadProcessId(window, &raw mut process) };
    (process != 0).then_some(process)
}

/// Whether Windows hides a window that calls itself visible, as it does with
/// apps it has put to sleep.
fn cloaked(window: HWND) -> bool {
    let mut cloaked = 0_u32;
    // SAFETY: the output holds the four bytes the attribute has.
    let result = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED.cast_unsigned(),
            (&raw mut cloaked).cast(),
            4,
        )
    };
    result == 0 && cloaked != 0
}

/// The process of a window that belongs to a program, other than this one
/// and the desktop.
fn program_of(window: HWND) -> Option<u32> {
    if window.is_null() {
        return None;
    }
    let class = class(window);
    if SHELL.contains(&class.as_str()) {
        return None;
    }
    let process = if class == FRAME {
        // SAFETY: the class name is terminated, and the rest may be null.
        let inside = unsafe {
            FindWindowExW(
                window,
                null_mut(),
                w!("Windows.UI.Core.CoreWindow"),
                std::ptr::null(),
            )
        };
        // Without it the app is not there yet, or no more.
        owner(inside)?
    } else {
        owner(window)?
    };
    (process != std::process::id()).then_some(process)
}

fn in_front() -> Option<u32> {
    // SAFETY: no arguments.
    program_of(unsafe { GetForegroundWindow() })
}

/// Whether a window of another program has a title.
///
/// Not for one of this program: Windows would ask the thread of that window,
/// which may be waiting for this one to end.
fn titled(window: HWND) -> bool {
    // SAFETY: this takes any window, also one that is gone by now.
    unsafe { GetWindowTextLengthW(window) > 0 }
}

/// The uppermost window of a program, and its process. The click that opened
/// the core map has put the taskbar in front, and then the map. Windows that
/// stay above all others say little about what somebody works with, so they
/// count only if there is nothing else.
pub(super) fn uppermost() -> Option<(HWND, u32)> {
    let mut above = None;
    // SAFETY: null stands for the desktop.
    let mut window = unsafe { GetTopWindow(null_mut()) };
    for _ in 0..DEEPEST {
        if window.is_null() {
            break;
        }
        // SAFETY: this takes any window, also one that is gone by now.
        let visible = unsafe { IsWindowVisible(window) } != 0;
        // SAFETY: as above.
        let small = unsafe { IsIconic(window) } != 0;
        // SAFETY: as above.
        let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
        let has = |bit: u32| isize::try_from(bit).is_ok_and(|bit| style & bit != 0);
        if visible
            && !small
            && !has(WS_EX_TOOLWINDOW)
            && !cloaked(window)
            && let Some(process) = program_of(window)
            && titled(window)
        {
            if !has(WS_EX_TOPMOST) {
                return Some((window, process));
            }
            above = above.or(Some((window, process)));
        }
        // SAFETY: as above.
        window = unsafe { GetWindow(window, GW_HWNDNEXT) };
    }
    above
}

/// What was read about a program the last time.
struct Before {
    image: Image,
    /// When, in the ticks in which Windows counts.
    taken: u64,
    processors: Vec<CpuTimes>,
    times: BTreeMap<ProcessKey, u64>,
    /// Where it was allowed to run.
    cpus: Option<Cpus>,
}

impl Before {
    /// How long the processes ran since then. One that is new spent all of
    /// its time since. What one took that has ended is lost with it.
    fn spent(&self, now: &BTreeMap<ProcessKey, u64>) -> Option<u64> {
        now.iter().try_fold(0_u64, |sum, (key, time)| {
            let then = match self.times.get(key) {
                Some(then) => *then,
                None if key.created >= self.taken => 0,
                // It was there and could not be read.
                None => return None,
            };
            sum.checked_add(time.checked_sub(then)?)
        })
    }
}

/// Now, in the 100-nanosecond ticks since 1601 in which Windows counts.
fn ticks() -> u64 {
    let now = since_1601(SystemTime::now()).unwrap_or_default();
    u64::try_from(now.as_nanos() / 100).unwrap_or_default()
}

/// What a process is, or nothing if Windows never said.
type Known = Option<(ProcessKey, Image)>;

/// What a process is after it was asked again. One that does not answer now
/// is still what it was: whether it is there shows when it is measured.
fn renewed(known: Known, answer: Result<Details, ProcessError>) -> Known {
    match answer {
        Ok(Details { process, image, .. }) => match image {
            Some(image) => Some((process, image)),
            None => known.filter(|(key, _)| *key == process),
        },
        Err(ProcessError::Gone) => None,
        Err(_) => known,
    }
}

/// Follows the program in front from one look to the next.
#[derive(Default)]
pub(super) struct Watch {
    /// Its process, which stays the answer while the desktop is in front.
    process: Option<ProcessKey>,
    /// What every process is, as far as Windows says.
    known: BTreeMap<u32, Known>,
    /// Counts the looks.
    round: u32,
    before: Option<Before>,
    asked: Option<Asked>,
}

/// How long to wait for what a program calls itself. As a rule it is there at
/// once, and the title need not change a moment after it is shown.
const PROMPT: Duration = Duration::from_millis(50);

/// What a program was asked for: what it calls itself. Its file is read once,
/// not with every look, and by a thread of its own: a disk that has to start
/// first would keep the bars still, and corelane from leaving.
struct Asked {
    image: Image,
    /// The rules that let it be asked.
    rules: Arc<Config>,
    answer: Option<String>,
    /// While there is no answer yet.
    coming: Option<Receiver<Option<String>>>,
    /// Nobody has looked since. The answer may be about an older version of
    /// the program by the time somebody does again.
    old: bool,
}

impl Asked {
    fn new(image: Image, rules: Arc<Config>) -> Self {
        let mut asked = Self {
            image,
            rules,
            answer: None,
            coming: None,
            old: false,
        };
        if let Some(path) = open_to_us(&asked.rules, &asked.image) {
            let path = path.to_owned();
            let (tell, told) = channel();
            let thread = thread::Builder::new().name("corelane-about".to_owned());
            // Without a thread it is shown by its file.
            let started = thread.spawn(move || {
                // Nobody may want to know any more.
                let _ = tell.send(description(&path));
            });
            if started.is_ok() {
                match told.recv_timeout(PROMPT) {
                    Ok(answer) => asked.answer = answer,
                    Err(_) => asked.coming = Some(told),
                }
            }
        }
        asked
    }

    /// Takes the answer if it has come. Returns whether it is still to come.
    fn waits(&mut self) -> bool {
        match self.coming.as_ref().map(Receiver::try_recv) {
            None => return false,
            Some(Err(TryRecvError::Empty)) => return true,
            Some(Ok(answer)) => self.answer = answer,
            Some(Err(TryRecvError::Disconnected)) => {}
        }
        self.coming = None;
        false
    }
}

/// The file a program may be asked for what it calls itself. There is none
/// for one that has a main rule: corelane leaves those alone, and does not
/// open their files for a nicer name either. The engine tells of a main
/// program a moment after it was started, when its window may be in front
/// already, so this goes by the rules.
fn open_to_us<'a>(rules: &Config, image: &'a Image) -> Option<&'a str> {
    let rule = rules.rule_for(image);
    match image {
        Image::Path(path) if !rule.is_some_and(|rule| rule.main) => Some(path),
        _ => None,
    }
}

impl Watch {
    /// The program in front now, and whether this is the first look at it,
    /// which cannot say how much it uses.
    ///
    /// `rules` gives those in use, which say what a main program is. They are
    /// taken at the last moment before a file is opened: the configuration may
    /// have been read again since the look began.
    pub(super) fn look(
        &mut self,
        map: &CoreMap,
        rules: impl Fn() -> Option<Arc<Config>>,
    ) -> Option<(Front, bool)> {
        let (mut front, first) = self.follow(map, in_front())?;
        front.about = self.about(rules);
        Some((front, first))
    }

    /// What the program found last calls itself, if it may be asked.
    fn about(&mut self, rules: impl Fn() -> Option<Arc<Config>>) -> Option<String> {
        let image = &self.before.as_ref()?.image;
        // One at a time, or a disk that does not answer would gather them.
        let waits = self.asked.as_mut().is_some_and(Asked::waits);
        // None is opened before the rules are known.
        let rules = rules()?;
        let stands = |asked: &Asked| {
            !asked.old && asked.image == *image && Arc::ptr_eq(&asked.rules, &rules)
        };
        if !waits && !self.asked.as_ref().is_some_and(stands) {
            self.asked = Some(Asked::new(image.clone(), Arc::clone(&rules)));
        }
        let asked = self.asked.as_ref().filter(|asked| stands(asked));
        asked.and_then(|asked| asked.answer.clone())
    }

    fn follow(&mut self, map: &CoreMap, front: Option<u32>) -> Option<(Front, bool)> {
        // If it is gone, the next look finds another.
        let last = self.process.take().filter(|_| front.is_none());
        let id = front.or(last.map(|key| key.pid));
        let id = id.or_else(|| Some(uppermost()?.1))?;
        let found = self.read(map, id)?;
        let process = ProcessKey {
            pid: id,
            created: found.0.since,
        };
        // Another program may have its id by now, with no window in front.
        if last.is_some_and(|last| last != process) {
            return None;
        }
        self.process = Some(process);
        Some(found)
    }

    fn read(&mut self, map: &CoreMap, process: u32) -> Option<(Front, bool)> {
        // Before the list: what starts after that is not on it, and new next
        // time.
        let taken = ticks();
        let listed: BTreeSet<_> = System.list().ok()?.into_iter().collect();
        self.known.retain(|id, _| listed.contains(id));
        self.round = (self.round + 1) % ROUNDS;
        // Whether it is known that the window is that of this very process.
        let mut sure = false;
        for id in listed {
            // Ids are multiples of four.
            let due = id == process || id / 4 % ROUNDS == self.round;
            if due || !self.known.contains_key(&id) {
                let known = self.known.remove(&id).flatten();
                let answer = System.details(id);
                sure |= id == process && answer.is_ok();
                self.known.insert(id, renewed(known, answer));
            }
        }
        let (key, image) = self.known.get(&process)?.clone()?;
        let processors = processor_times().ok()?;
        let mut times = BTreeMap::new();
        let mut limits = Vec::new();
        let mut gone = Vec::new();
        let mut whole = true;
        for (key, other) in self.known.values().flatten() {
            if *other != image {
                continue;
            }
            match System.measure(*key) {
                Ok(read) => {
                    times.insert(*key, read.cpu_time);
                    limits.push((read.cpu_sets, read.affinity));
                }
                Err(ProcessError::Gone) => gone.push(key.pid),
                Err(_) => whole = false,
            }
        }
        // Another process may have the id by now.
        for id in &gone {
            self.known.remove(id);
        }
        if gone.contains(&process) || !(sure || times.contains_key(&key)) {
            return None;
        }
        let before = self.before.take().filter(|before| before.image == image);
        let first = before.is_none();
        let limits = limits.iter().map(|(sets, affinity)| (sets, *affinity));
        let usage = map.usage(limits).filter(|_| whole);
        let cpus = usage.map(|usage| usage.cpus);
        let usage = usage.map(|usage| match &before {
            Some(before) => {
                let spent = before.spent(&times);
                usage.measured(before.cpus, spent, &before.processors, &processors)
            }
            None => usage,
        });
        let front = Front {
            name: program_name(Some(&image)),
            file: program_file(Some(&image)),
            about: None,
            since: key.created,
            usage,
        };
        self.before = Some(Before {
            image,
            taken,
            processors,
            times,
            cpus,
        });
        Some((front, first))
    }

    /// Whether the program found last is the one with a file of this name,
    /// without a folder. The name that is shown may be cut off.
    pub(super) fn found(&self, file: &str) -> bool {
        self.before.as_ref().is_some_and(|before| {
            let own = match &before.image {
                Image::Name(name) => name,
                Image::Path(path) => path.rsplit(['\\', '/']).next().unwrap_or_default(),
            };
            own.eq_ignore_ascii_case(file)
        })
    }

    /// Forgets everything: nobody looks.
    pub(super) fn rest(&mut self) {
        if self.process.is_some() || !self.known.is_empty() {
            // One that has not answered yet still keeps others from being
            // asked, and no more.
            let asked = self.asked.take().filter(|asked| asked.coming.is_some());
            *self = Self {
                asked: asked.map(|asked| Asked { old: true, ..asked }),
                ..Self::default()
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use corelane_core::topology;

    use super::*;

    #[test]
    fn the_file_of_a_main_program_is_left_alone() {
        let rules = Config::parse(
            r#"
            schema = 1

            [[rule]]
            name = "launcher.exe"
            cores = "all"

            [[rule]]
            path = "C:/Games/**"
            cores = "all"
            main = true
            "#,
        );
        let rules = rules.unwrap();
        let asked = |path: &str| {
            let image = Image::Path(path.into());
            open_to_us(&rules, &image).is_some()
        };
        assert!(!asked(r"C:\Games\one\game.exe"));
        assert!(asked(r"C:\Tools\editor.exe"));
        // The first rule that matches decides, as it does for placing.
        assert!(asked(r"C:\Games\one\launcher.exe"));
        let bare = Image::Name("vmmemWSL".into());
        assert_eq!(open_to_us(&rules, &bare), None);
    }

    #[test]
    fn a_program_is_asked_again_when_the_rules_have_changed() {
        let folder = std::env::var("SystemRoot").unwrap();
        let mut watch = Watch {
            before: Some(Before {
                image: Image::Path(format!(r"{folder}\System32\cmd.exe").into()),
                taken: 0,
                processors: Vec::new(),
                times: BTreeMap::new(),
                cpus: None,
            }),
            ..Watch::default()
        };
        // Nothing is opened before the rules are known.
        assert_eq!(watch.about(|| None), None);
        assert!(watch.asked.is_none());
        let rules = |main| {
            let text =
                format!("schema = 1\n[[rule]]\nname = \"cmd.exe\"\ncores = \"all\"\nmain = {main}");
            Some(Arc::new(Config::parse(&text).unwrap()))
        };
        let open = rules(false);
        let end = Instant::now() + Duration::from_secs(10);
        while watch.about(|| open.clone()).is_none() {
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(5));
        }
        // It is a main program from now on, and no word of its file is kept.
        let main = rules(true);
        assert_eq!(watch.about(|| main.clone()), None);
        let asked = watch.asked.as_ref().unwrap();
        assert!(asked.answer.is_none() && asked.coming.is_none());
        // One that keeps silent keeps the next one from being asked.
        let (tell, told) = channel();
        watch.asked.as_mut().unwrap().coming = Some(told);
        assert_eq!(watch.about(|| open.clone()), None);
        assert!(Arc::ptr_eq(
            &watch.asked.as_ref().unwrap().rules,
            main.as_ref().unwrap()
        ));
        // Not even when the map was closed and opened again.
        watch.known.insert(4, None);
        let before = watch.before.take();
        watch.rest();
        watch.before = before;
        assert!(watch.asked.is_some());
        // What it says then is about a program that may have changed since.
        tell.send(Some("an older version".into())).unwrap();
        let said = watch.about(|| main.clone());
        assert_eq!(said, None);
        assert!(!watch.asked.as_ref().unwrap().old);
        watch.about(|| open.clone());
        assert!(Arc::ptr_eq(
            &watch.asked.as_ref().unwrap().rules,
            open.as_ref().unwrap()
        ));
        // An answer is not kept while nobody looks.
        watch.asked.as_mut().unwrap().coming = None;
        watch.known.insert(4, None);
        watch.rest();
        assert!(watch.asked.is_none());
    }

    #[test]
    fn a_program_is_measured_from_the_second_look_on() {
        let Some(map) = CoreMap::of(&topology::detect().unwrap()) else {
            return;
        };
        let mut watch = Watch::default();
        let own = std::process::id();
        let (front, first) = watch.read(&map, own).unwrap();
        assert!(first);
        assert!(front.name.starts_with("corelane"), "{}", front.name);
        assert_eq!(front.usage.unwrap().load, None);
        // A corelane on this PC may move the test to other cores meanwhile,
        // and there is no load for the look after that.
        let load = (0..5).find_map(|_| {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(200) {
                std::hint::spin_loop();
            }
            let (again, first) = watch.read(&map, own).unwrap();
            assert!(!first);
            assert_eq!(again.since, front.since);
            again.usage.unwrap().load
        });
        let load = load.unwrap();
        assert!(load.busy > 0 && load.busy <= load.total, "{load:?}");
        assert!(watch.read(&map, u32::MAX).is_none());
        watch.rest();
        assert!(watch.known.is_empty() && watch.before.is_none());
    }

    #[test]
    fn new_processes_count_in_full_and_unknown_ones_make_it_unknown() {
        let key = |pid, created| ProcessKey { pid, created };
        let before = Before {
            image: Image::Name("a.exe".into()),
            taken: 100,
            processors: Vec::new(),
            times: BTreeMap::from([(key(4, 1), 50), (key(8, 2), 70)]),
            cpus: None,
        };
        let spent = |now: &[(ProcessKey, u64)]| before.spent(&now.iter().copied().collect());
        assert_eq!(spent(&[(key(4, 1), 60), (key(8, 2), 75)]), Some(15));
        assert_eq!(spent(&[(key(4, 1), 60)]), Some(10));
        assert_eq!(spent(&[(key(4, 1), 50), (key(12, 130), 90)]), Some(90));
        // The id of one that ended, taken by a new one.
        assert_eq!(spent(&[(key(4, 120), 30)]), Some(30));
        assert_eq!(spent(&[(key(4, 1), 60), (key(12, 90), 5)]), None);
        assert_eq!(spent(&[(key(4, 1), 40)]), None);
    }

    #[test]
    fn a_process_that_does_not_answer_is_still_what_it_was() {
        let own = System.details(std::process::id()).unwrap();
        let known = Some((own.process, own.image.clone().unwrap()));
        let silent = |mut details: Details| {
            details.image = None;
            Ok(details)
        };
        assert_eq!(renewed(None, Ok(own.clone())), known);
        assert_eq!(renewed(known.clone(), silent(own.clone())), known);
        let denied = Err(ProcessError::Denied);
        assert_eq!(renewed(known.clone(), denied), known);
        assert_eq!(renewed(known.clone(), Err(ProcessError::Gone)), None);
        let mut other = own;
        other.process.created += 1;
        assert_eq!(renewed(known, silent(other)), None);
    }

    #[test]
    fn a_program_that_took_over_the_id_was_not_in_front() {
        let Some(map) = CoreMap::of(&topology::detect().unwrap()) else {
            return;
        };
        let own = System.details(std::process::id()).unwrap().process;
        let mut watch = Watch::default();
        assert!(watch.follow(&map, Some(own.pid)).is_some());
        assert_eq!(watch.process, Some(own));
        // The desktop is in front now.
        assert!(watch.follow(&map, None).is_some());
        let before = ProcessKey { created: 1, ..own };
        watch.process = Some(before);
        assert!(watch.follow(&map, None).is_none());
        assert_eq!(watch.process, None);
        // Whoever has the id of a program that is gone and will not say what
        // it is, as the system itself without administrator rights, is not
        // shown as that program.
        let gone = ProcessKey { pid: 4, created: 1 };
        watch
            .known
            .insert(4, Some((gone, Image::Name("gone.exe".into()))));
        let found = watch.read(&map, 4);
        assert!(found.is_none_or(|(front, _)| front.since != gone.created));
        // With a window in front it is the one.
        watch.process = Some(before);
        assert!(watch.follow(&map, Some(own.pid)).is_some());
    }

    #[test]
    fn an_id_that_changed_hands_is_noticed() {
        let Some(map) = CoreMap::of(&topology::detect().unwrap()) else {
            return;
        };
        let own = std::process::id();
        let mut watch = Watch::default();
        // It did not answer before, and it was another program before that.
        for wrong in [
            None,
            Some((
                ProcessKey {
                    pid: own,
                    created: 1,
                },
                Image::Name("other.exe".into()),
            )),
        ] {
            watch.known.insert(own, wrong);
            let (front, _) = watch.read(&map, own).unwrap();
            assert!(front.name.starts_with("corelane"), "{}", front.name);
        }
        // Others get their turn.
        let other = watch
            .known
            .iter()
            .find(|(id, known)| **id != own && known.is_some());
        let id = *other.unwrap().0;
        watch.known.insert(id, None);
        for _ in 0..ROUNDS {
            watch.read(&map, own).unwrap();
        }
        assert!(watch.known.get(&id).is_none_or(Option::is_some));
    }

    #[test]
    fn neither_this_program_nor_the_desktop_is_in_front() {
        let above = uppermost().map(|(_, process)| process);
        for process in [in_front(), above].into_iter().flatten() {
            assert_ne!(process, std::process::id());
        }
        assert_eq!(program_of(null_mut()), None);
        // SAFETY: the class name is terminated, and the rest may be null.
        let taskbar = unsafe {
            FindWindowExW(
                null_mut(),
                null_mut(),
                w!("Shell_TrayWnd"),
                std::ptr::null(),
            )
        };
        if !taskbar.is_null() {
            assert!(owner(taskbar).is_some());
            assert_eq!(program_of(taskbar), None);
        }
    }

    /// Run by hand for the figures: what a look costs.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn what_a_look_costs() {
        let map = CoreMap::of(&topology::detect().unwrap()).unwrap();
        let mut watch = Watch::default();
        for round in 0..6 {
            let start = Instant::now();
            let found = watch.look(&map, || None);
            println!("look {round}: {:?} {found:?}", start.elapsed());
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}
