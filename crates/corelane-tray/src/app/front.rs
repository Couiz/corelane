//! The program somebody is working with, and what it uses. It is looked for
//! only while the core map is open and no main program runs.

use std::collections::BTreeMap;
use std::ptr::null_mut;

use corelane_core::meter::{CoreMap, CpuTimes, Front, processor_times, program_name};
use corelane_core::process::{Image, ProcessError, ProcessKey, System};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GW_HWNDNEXT, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetTopWindow,
    GetWindow, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows_sys::core::w;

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

fn class(window: HWND) -> String {
    let mut name = [0; 64];
    let room = i32::try_from(name.len()).unwrap_or_default();
    // SAFETY: the buffer is writable for the length passed.
    let length = unsafe { GetClassNameW(window, name.as_mut_ptr(), room) };
    let length = usize::try_from(length).unwrap_or_default();
    String::from_utf16_lossy(name.get(..length).unwrap_or_default())
}

fn owner(window: HWND) -> Option<u32> {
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
    let mut process = owner(window)?;
    if class == FRAME {
        // SAFETY: the class name is terminated, and the rest may be null.
        let inside = unsafe {
            FindWindowExW(
                window,
                null_mut(),
                w!("Windows.UI.Core.CoreWindow"),
                std::ptr::null(),
            )
        };
        process = owner(inside).unwrap_or(process);
    }
    (process != std::process::id()).then_some(process)
}

fn in_front() -> Option<u32> {
    // SAFETY: no arguments.
    program_of(unsafe { GetForegroundWindow() })
}

/// The process of the uppermost window of a program. The click that opened
/// the core map has put the taskbar in front, and then the map. Windows that
/// stay above all others say little about what somebody works with, so they
/// count only if there is nothing else.
fn uppermost() -> Option<u32> {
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
        let titled = unsafe { GetWindowTextLengthW(window) } > 0;
        // SAFETY: as above.
        let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
        let has = |bit: u32| isize::try_from(bit).is_ok_and(|bit| style & bit != 0);
        if visible
            && !small
            && titled
            && !has(WS_EX_TOOLWINDOW)
            && !cloaked(window)
            && let Some(process) = program_of(window)
        {
            if !has(WS_EX_TOPMOST) {
                return Some(process);
            }
            above = above.or(Some(process));
        }
        // SAFETY: as above.
        window = unsafe { GetWindow(window, GW_HWNDNEXT) };
    }
    above
}

/// What was read about a program the last time.
struct Before {
    image: Image,
    processors: Vec<CpuTimes>,
    times: BTreeMap<ProcessKey, u64>,
}

/// Follows the program in front from one look to the next.
#[derive(Default)]
pub(super) struct Watch {
    /// Its process, which stays the answer while the desktop is in front.
    process: Option<u32>,
    /// What every process is, as far as Windows says. Asked once for each.
    known: BTreeMap<u32, Option<(ProcessKey, Image)>>,
    before: Option<Before>,
}

impl Watch {
    /// The program in front now, and whether this is the first look at it,
    /// which cannot say how much it uses.
    pub(super) fn look(&mut self, map: &CoreMap) -> Option<(Front, bool)> {
        let last = self.process;
        self.process = in_front().or(last).or_else(uppermost);
        let found = self.read(map, self.process?);
        if found.is_none() {
            // It is gone. The next look finds another.
            self.process = None;
        }
        found
    }

    fn read(&mut self, map: &CoreMap, process: u32) -> Option<(Front, bool)> {
        let listed = System.list().ok()?;
        self.known.retain(|id, _| listed.contains(id));
        for id in listed {
            self.known.entry(id).or_insert_with(|| {
                let details = System.details(id).ok()?;
                Some((details.process, details.image?))
            });
        }
        let (key, image) = self.known.get(&process)?.clone()?;
        let processors = processor_times().ok()?;
        let mut times = BTreeMap::new();
        let mut limits = Vec::new();
        let mut gone = Vec::new();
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
                Err(_) => {}
            }
        }
        // Another process may have the id by now.
        for id in gone {
            self.known.remove(&id);
        }
        let before = self.before.take().filter(|before| before.image == image);
        let first = before.is_none();
        let time = before.as_ref().and_then(|before| {
            let spent = |(key, now): (&ProcessKey, &u64)| now.checked_sub(*before.times.get(key)?);
            times.iter().filter_map(spent).reduce(u64::saturating_add)
        });
        let start = before.map_or_else(Vec::new, |before| before.processors);
        let usage = map.usage(
            limits.iter().map(|(sets, affinity)| (sets, *affinity)),
            time,
            &start,
            &processors,
        );
        let front = Front {
            name: program_name(Some(&image)),
            since: key.created,
            usage,
        };
        self.before = Some(Before {
            image,
            processors,
            times,
        });
        Some((front, first))
    }

    /// Forgets everything: nobody looks.
    pub(super) fn rest(&mut self) {
        if self.process.is_some() || !self.known.is_empty() {
            *self = Self::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use corelane_core::topology;

    use super::*;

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
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(200) {
            std::hint::spin_loop();
        }
        let (again, first) = watch.read(&map, own).unwrap();
        assert!(!first);
        assert_eq!(again.since, front.since);
        let load = again.usage.unwrap().load.unwrap();
        assert!(load.busy > 0 && load.busy <= load.total, "{load:?}");
        assert!(watch.read(&map, u32::MAX).is_none());
        watch.rest();
        assert!(watch.known.is_empty() && watch.before.is_none());
    }

    #[test]
    fn neither_this_program_nor_the_desktop_is_in_front() {
        for process in [in_front(), uppermost()].into_iter().flatten() {
            assert_ne!(process, std::process::id());
        }
        assert_eq!(program_of(null_mut()), None);
    }

    /// Run by hand for the figures: what a look costs.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn what_a_look_costs() {
        let map = CoreMap::of(&topology::detect().unwrap()).unwrap();
        let mut watch = Watch::default();
        for round in 0..6 {
            let start = Instant::now();
            let found = watch.look(&map);
            println!("look {round}: {:?} {found:?}", start.elapsed());
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}
