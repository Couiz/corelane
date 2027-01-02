//! The windows on the desktop, and whose they are.

use std::ptr::null_mut;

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

/// The process of a window, if there is one.
pub(in crate::app) fn owner(window: HWND) -> Option<u32> {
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

/// The process of the window in front, if it belongs to a program.
pub(in crate::app) fn in_front() -> Option<u32> {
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
pub(in crate::app) fn uppermost() -> Option<(HWND, u32)> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
