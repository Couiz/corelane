//! The window to choose what the demo shows. It stays open beside the core
//! map, and closing it ends the demo.

use std::cell::Cell;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use corelane_core::logfile;
use corelane_core::skin::BuiltIn;
use corelane_core::skin::files::Choice;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, CreateFontIndirectW, DeleteObject, HBRUSH, HFONT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, SystemParametersInfoForDpi,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GWLP_USERDATA, GetWindowLongPtrW, GetWindowRect, IDC_ARROW,
    IsDialogMessageW, LB_ADDSTRING, LB_GETCURSEL, LB_GETITEMHEIGHT, LB_SETCURSEL, LBN_SELCHANGE,
    LBN_SETFOCUS, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, LoadCursorW, MSG, NONCLIENTMETRICSW,
    PostMessageW, RegisterClassExW, SPI_GETNONCLIENTMETRICS, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SendMessageW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE,
    WM_COMMAND, WM_DPICHANGED, WM_SETFOCUS, WM_SETFONT, WM_TIMER, WNDCLASSEXW, WS_BORDER,
    WS_CAPTION, WS_CHILD, WS_EX_APPWINDOW, WS_EX_DLGMODALFRAME, WS_MINIMIZEBOX, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows_sys::core::w;

use super::super::flyout::{monitor, rect};
use super::super::{App, By, Errand, bytes};
use super::paths;
use super::situations::{ENTRIES, LONG_ENTRIES, PROCESSORS, STATES, State, TOLD, Told, WORK};
use super::world::world;
use crate::flyout::{Rect, scale};
use crate::logs::Logs;
use crate::scene::Past;
use crate::wide::wide;

const STYLE: WINDOW_STYLE = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
/// It belongs to the window of the icon and goes with it, and has a place on
/// the taskbar all the same. Programs that lay windows out side by side leave
/// one with such a frame at its size.
const EX_STYLE: WINDOW_EX_STYLE = WS_EX_APPWINDOW | WS_EX_DLGMODALFRAME;
/// The number of the first list among the controls.
const FIRST: usize = 100;
/// How often the window looks what is left to do, in milliseconds.
const LOOK_EVERY: u32 = 100;
/// How far apart entries come while they keep coming.
const COMES_EVERY: Duration = Duration::from_secs(4);
/// The looks to choose from: a skin, and whether its letters are the larger
/// ones if it has two sizes.
const LOOKS: [(BuiltIn, Option<bool>, &str); 3] = [
    (BuiltIn::Corelane, Some(true), "corelane, large letters"),
    (BuiltIn::Corelane, Some(false), "corelane, small letters"),
    (BuiltIn::Classic, None, "Classic"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Processor,
    Told,
    Work,
    Look,
    State,
}

impl List {
    /// Those of the left column from top to bottom.
    const LEFT: [Self; 4] = [Self::Processor, Self::Told, Self::Work, Self::Look];
    /// The same and the one on the right, each at the place of its number.
    const ALL: [Self; 5] = [
        Self::Processor,
        Self::Told,
        Self::Work,
        Self::Look,
        Self::State,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Processor => "&Processor",
            Self::Told => "&LOGS",
            Self::Work => "L&oad",
            Self::Look => "S&kin",
            Self::State => "&Situation",
        }
    }

    fn entries(self) -> Vec<&'static str> {
        match self {
            Self::Processor => PROCESSORS.iter().map(|one| one.label).collect(),
            Self::Told => TOLD.iter().map(|(_, label)| *label).collect(),
            Self::Work => WORK.iter().map(|(_, label)| *label).collect(),
            Self::Look => LOOKS.iter().map(|(.., label)| *label).collect(),
            Self::State => STATES.iter().map(|(_, label)| *label).collect(),
        }
    }
}

// What the window keeps. There is one, on the thread of the icon.
thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(null_mut()) };
    /// The words above each list, and the list.
    static LISTS: Cell<[(HWND, HWND); 5]> = const { Cell::new([(null_mut(), null_mut()); 5]) };
    static NOTE: Cell<HWND> = const { Cell::new(null_mut()) };
    static FONT: Cell<HFONT> = const { Cell::new(null_mut()) };
    /// The list that has the keyboard while the window is in front.
    static FOCUS: Cell<HWND> = const { Cell::new(null_mut()) };
    /// Whether something was chosen that needs corelane to start anew.
    static ANEW: Cell<bool> = const { Cell::new(false) };
    /// While entries keep coming to LOGS: when the last one came, and which
    /// one is next.
    static COMING: Cell<Option<(Instant, usize)>> = const { Cell::new(None) };
}

fn list(which: List) -> HWND {
    LISTS.get()[which as usize].1
}

fn send(window: HWND, message: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: the messages sent with this take numbers, or text that outlives
    // the call.
    unsafe { SendMessageW(window, message, wparam, lparam) }
}

/// The entry of a list that is chosen.
fn chosen(which: List) -> Option<usize> {
    let at = send(list(which), LB_GETCURSEL, 0, 0);
    usize::try_from(at).ok()
}

/// Marks an entry. This does not count as choosing it.
fn mark(which: List, at: usize) {
    send(list(which), LB_SETCURSEL, at, 0);
}

fn control(parent: HWND, class: *const u16, style: WINDOW_STYLE, id: usize) -> HWND {
    // SAFETY: null selects this program.
    let module = unsafe { GetModuleHandleW(std::ptr::null()) };
    // SAFETY: the class is one of Windows' own, there is no text, and for a
    // child the menu is a number.
    unsafe {
        CreateWindowExW(
            0,
            class,
            w!(""),
            style | WS_CHILD | WS_VISIBLE,
            0,
            0,
            0,
            0,
            parent,
            std::ptr::without_provenance_mut(id),
            module,
            std::ptr::null(),
        )
    }
}

/// Opens the window, and the core map with it.
pub(in crate::app) fn open(app: &App) {
    let class = w!("corelane-demo-panel");
    // SAFETY: null selects this program.
    let module = unsafe { GetModuleHandleW(std::ptr::null()) };
    let registration = WNDCLASSEXW {
        cbSize: bytes::<WNDCLASSEXW>(),
        lpfnWndProc: Some(procedure),
        hInstance: module,
        // SAFETY: the cursor is one of Windows' own.
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        // A system colour is passed as its number and one more.
        hbrBackground: std::ptr::without_provenance_mut::<core::ffi::c_void>(
            usize::try_from(COLOR_BTNFACE).unwrap_or_default() + 1,
        ) as HBRUSH,
        lpszClassName: class,
        ..Default::default()
    };
    // SAFETY: the procedure and the name are valid for as long as the class.
    unsafe { RegisterClassExW(&raw const registration) };
    // SAFETY: the class was just registered, and the names end with a zero.
    let window = unsafe {
        CreateWindowExW(
            EX_STYLE,
            class,
            w!("corelane demo: nothing here is real, and nothing is changed"),
            STYLE,
            0,
            0,
            1,
            1,
            app.window,
            null_mut(),
            module,
            std::ptr::null(),
        )
    };
    if window.is_null() {
        return;
    }
    WINDOW.set(window);
    LISTS.set(List::ALL.map(|which| {
        let label = control(window, w!("STATIC"), 0, 0);
        let text = wide(which.label());
        // SAFETY: the text ends with a zero and outlives the call.
        unsafe { SetWindowTextW(label, text.as_ptr()) };
        let notify = (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT).cast_unsigned();
        let style = notify | WS_BORDER | WS_VSCROLL | WS_TABSTOP;
        let list = control(window, w!("LISTBOX"), style, FIRST + which as usize);
        for entry in which.entries() {
            let entry = wide(entry);
            send(list, LB_ADDSTRING, 0, entry.as_ptr().addr().cast_signed());
        }
        (label, list)
    }));
    NOTE.set(control(window, w!("STATIC"), 0, 0));
    for which in List::ALL {
        mark(which, 0);
    }
    arrange(window);
    centre(window);
    follow_look(app);
    say();
    app.keep_map_open(None);
    // SAFETY: the App lives until after the windows that belong to its own
    // are gone, as this one does.
    unsafe {
        let app = std::ptr::from_ref(app).expose_provenance().cast_signed();
        SetWindowLongPtrW(window, GWLP_USERDATA, app)
    };
    // SAFETY: only values are passed, and no function.
    unsafe { SetTimer(window, 1, LOOK_EVERY, None) };
    // SAFETY: the window was just made.
    unsafe { SetForegroundWindow(window) };
    // SAFETY: the list belongs to this thread.
    unsafe { SetFocus(list(List::State)) };
}

/// Whether a message was for going from one list to another, and is done with.
pub(in crate::app) fn takes(message: &MSG) -> bool {
    let window = WINDOW.get();
    // SAFETY: the message is a valid one. A window that is gone has none.
    !window.is_null() && unsafe { IsDialogMessageW(window, message) } != 0
}

/// How many lines a list with so many entries shows, if there is room for
/// this many lines of the `all` there are above each other.
fn lines(entries: i32, all: i32, room: i32) -> i32 {
    (entries * room.min(all) / all).clamp(2, entries)
}

/// The place of the window on the screen.
fn place_of(window: HWND) -> Rect {
    let mut own = RECT::default();
    // SAFETY: the rectangle is writable.
    unsafe { GetWindowRect(window, &raw mut own) };
    rect(own)
}

/// Puts everything in its place, for the density of the screen.
fn arrange(window: HWND) {
    // SAFETY: the window is this thread's own.
    let dpi = unsafe { GetDpiForWindow(window) }.max(96);
    let px = |dip| scale(dip, dpi);
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: bytes::<NONCLIENTMETRICSW>(),
        ..Default::default()
    };
    // SAFETY: the structure is writable, and its size is set in both places.
    unsafe {
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            (&raw mut metrics).cast(),
            0,
            dpi,
        )
    };
    // SAFETY: the font is described in full.
    let font = unsafe { CreateFontIndirectW(&raw const metrics.lfMessageFont) };
    let (lists, note) = (LISTS.get(), NOTE.get());
    let controls = lists.iter().flat_map(|(label, list)| [*label, *list]);
    for control in controls.chain([note]) {
        send(control, WM_SETFONT, font.addr(), 0);
    }
    let old = FONT.replace(font);
    if !old.is_null() {
        // SAFETY: every control has the new font.
        unsafe { DeleteObject(old) };
    }
    let line = send(list(List::State), LB_GETITEMHEIGHT, 0, 0);
    let line = i32::try_from(line).unwrap_or_default().max(1);
    // The same size with the frame around it.
    let framed = |width, height| {
        let mut area = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        // SAFETY: the rectangle is writable.
        unsafe { AdjustWindowRectExForDpi(&raw mut area, STYLE, 0, EX_STYLE, dpi) };
        rect(area)
    };
    let (edge, gap, wide) = (px(12), px(8), px(290));
    // The words above a list, its frame, and what is free below.
    let around = px(18) + px(4) + gap;
    let count = |which: List| i32::try_from(which.entries().len()).unwrap_or_default();
    let all = List::LEFT.map(count).iter().sum();
    let most = monitor(place_of(window)).map_or(i32::MAX, |(work, _)| work.h);
    let left = i32::try_from(List::LEFT.len()).unwrap_or_default();
    let room = (most - framed(0, 2 * edge + left * around - gap).h) / line;
    let place = |control: HWND, x, y, w, h| {
        let flags = SWP_NOACTIVATE | SWP_NOZORDER;
        // SAFETY: only values are passed.
        unsafe { SetWindowPos(control, null_mut(), x, y, w, h, flags) };
    };
    // Returns where the next one goes.
    let put = |which: List, x, y| {
        let (label, list) = lists[which as usize];
        let height = lines(count(which), all, room) * line + px(4);
        place(label, x, y, wide, px(16));
        place(list, x, y + px(18), wide, height);
        y + px(18) + height + gap
    };
    let right = edge + wide + edge;
    let bottom = List::LEFT
        .into_iter()
        .fold(edge, |y, which| put(which, edge, y))
        - gap;
    let end = put(List::State, right, edge);
    place(note, right, end, wide, bottom - end);
    let size = framed(right + wide + edge, bottom + edge);
    let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER;
    // SAFETY: only values are passed.
    unsafe { SetWindowPos(window, null_mut(), 0, 0, size.w, size.h, flags) };
}

/// Puts the window in the middle of the main screen, which leaves the corner
/// with the icons to the map, and shows it.
fn centre(window: HWND) {
    // The main screen starts at the origin.
    let (work, _) = monitor(Rect::new(0, 0, 1, 1)).unwrap_or_default();
    let own = place_of(window);
    let x = work.x + ((work.w - own.w) / 2).max(0);
    let y = work.y + ((work.h - own.h) / 2).max(0);
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_SHOWWINDOW;
    // SAFETY: only values are passed.
    unsafe { SetWindowPos(window, null_mut(), x, y, 0, 0, flags) };
}

/// Says what there is to know about what was chosen.
fn say() {
    let (state, split, measured) = {
        let world = world();
        (world.state(), world.is_split(), world.is_measured())
    };
    let more = match state {
        _ if !measured => {
            "corelane measures nothing on a processor with more than 64 threads, so there are no \
             cores and no programs to see."
        }
        _ if !split && state.compares() => {
            "All cores of this processor are alike. corelane compares nothing there and has no \
             alerts, so this looks like any main program."
        }
        State::Intruder | State::Astray => "The key in ALERT works.",
        State::Intruders => "The key in ALERT places one of the three. The others refuse.",
        State::NoConfig => {
            "This is what somebody sees who has not made a configuration yet. There is nothing to \
             put right here: what `corelane init` makes is for corelane, and not for the demo."
        }
        State::BadConfig => {
            "The key for the configuration opens one that belongs to the demo. Put it right and \
             save it, and the demo starts by itself."
        }
        _ => {
            "Displays, their menus with the right button, CORES, LOGS, the pin, pulling and the \
             menu of the icon work as in corelane. After unpinning, the map closes with the next \
             click elsewhere, and choosing something opens it again."
        }
    };
    let text = wide(more);
    // SAFETY: the text ends with a zero and outlives the call.
    unsafe { SetWindowTextW(NOTE.get(), text.as_ptr()) };
}

/// Marks the skin in use, which the menu of the icon can change as well.
fn follow_look(app: &App) {
    let (choice, large) = (app.skins.choice(), app.skins.large());
    let worn = LOOKS.iter().position(|(skin, letters, _)| {
        choice == Choice::BuiltIn(*skin) && letters.is_none_or(|letters| letters == large)
    });
    if worn != chosen(List::Look) {
        // Nothing is marked for a skin that is on no list.
        mark(List::Look, worn.unwrap_or(usize::MAX));
    }
}

fn wear(app: &App, at: usize) {
    let Some((skin, large, _)) = LOOKS.get(at) else {
        return;
    };
    if large.is_some_and(|large| large != app.skins.large()) {
        app.resize_letters();
    }
    app.wear(Choice::BuiltIn(*skin));
}

/// The time so many minutes ago, or the first one of today.
fn earlier(minutes: u32) -> String {
    let now = logfile::stamp();
    let number = |at: std::ops::Range<usize>| now.get(at)?.parse::<u32>().ok();
    let (Some(day), Some(hour), Some(minute), Some(second)) =
        (now.get(..10), number(11..13), number(14..16), now.get(17..))
    else {
        return now;
    };
    let then = (60 * hour + minute).saturating_sub(minutes);
    format!("{day} {:02}:{:02}:{second}", then / 60, then % 60)
}

/// Fills LOGS.
fn tell(app: &App, told: Told) {
    let entries = match told {
        Told::Nothing => &[],
        Told::One | Told::Coming => &ENTRIES[..1],
        Told::Unseen => &ENTRIES[..2],
        Told::Few => &ENTRIES[..5],
        Told::Many => ENTRIES,
        Told::Long => LONG_ENTRIES,
    };
    let mut logs = Logs::default();
    for (ago, text, trouble) in entries {
        logs.add(earlier(*ago), text, *trouble);
        app.shared.say(text);
    }
    *app.shared.logs() = logs;
    COMING.set((told == Told::Coming).then(|| (Instant::now(), 1)));
}

fn choose(app: &App, which: List, at: usize) {
    // Whether LOGS is to be open, if that matters.
    let mut logs = None;
    match which {
        List::Processor => {
            if let Some(processor) = PROCESSORS.get(at) {
                world().set_processor(processor);
                ANEW.set(true);
            }
        }
        List::State => {
            if let Some((state, _)) = STATES.get(at) {
                world().set_state(*state);
                ANEW.set(true);
                // Not with another processor: somebody may have put it right.
                if *state == State::BadConfig {
                    paths::spoil();
                }
            }
        }
        List::Work => {
            if let Some((work, _)) = WORK.get(at) {
                let mut bench = app.shared.bench();
                let mut world = world();
                world.set_work(*work);
                bench.view.past = world.past();
            }
        }
        List::Told => {
            if let Some((told, _)) = TOLD.get(at) {
                tell(app, *told);
                // Its lamp is only on while it is closed.
                logs = Some(*told != Told::Unseen);
            }
        }
        List::Look => wear(app, at),
    }
    start_anew(app);
    say();
    app.keep_map_open(logs);
}

/// Has corelane stop and start again if something was chosen that needs it.
/// It then reads the configuration and the processor like the first time.
fn start_anew(app: &App) {
    // Whatever a thread that is away has read is not what was chosen. Once it
    // is back there is another look.
    if app.away(false).get() || !ANEW.replace(false) {
        return;
    }
    if let Some(remote) = app.remote.take() {
        let _ = remote.stop_and_wait(Duration::from_secs(2));
    }
    // The last thing it does is to say that it stopped.
    if let Some(thread) = app.serving.take() {
        let _ = thread.join();
    }
    // That it was stopped for this is nothing to tell.
    app.shared.board().hush();
    app.send(Errand::Start(By::Menu));
}

/// Does what is due.
fn look(app: &App) {
    start_anew(app);
    follow_look(app);
    {
        // Once there is a sample, there has been one for a minute.
        let mut bench = app.shared.bench();
        if bench.view.reading.is_some() && bench.view.past.loads().len() < Past::MOST / 2 {
            bench.view.past = world().past();
        }
    }
    if let Some((came, nth)) = COMING.get()
        && came.elapsed() >= COMES_EVERY
    {
        let mut all = ENTRIES.iter().chain(LONG_ENTRIES).cycle();
        if let Some((_, text, trouble)) = all.nth(nth) {
            app.shared.say(text);
            app.shared.record(text, *trouble);
        }
        COMING.set(Some((Instant::now(), nth + 1)));
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the call takes no pointers.
    let kept = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) };
    let app = std::ptr::with_exposed_provenance::<App>(kept.cast_unsigned());
    // SAFETY: what is kept is null or what `open` put there, which outlives
    // the window and is only referred to by this thread, never mutably.
    let app = unsafe { app.as_ref() }.filter(|app| !app.over.get());
    match (message, app) {
        (WM_COMMAND, Some(app)) if wparam >> 16 == LBN_SELCHANGE as usize => {
            let which = List::ALL.get((wparam & 0xffff).wrapping_sub(FIRST));
            if let Some(which) = which
                && let Some(at) = chosen(*which)
            {
                choose(app, *which, at);
            }
            0
        }
        // Windows gives the keyboard to the window when it comes back to the
        // front, and not to the list that had it.
        (WM_COMMAND, Some(_)) if wparam >> 16 == LBN_SETFOCUS as usize => {
            let list = std::ptr::with_exposed_provenance_mut(lparam.cast_unsigned());
            FOCUS.set(list);
            0
        }
        (WM_SETFOCUS, Some(_)) => {
            // SAFETY: the list belongs to this thread, or is null.
            unsafe { SetFocus(FOCUS.get()) };
            0
        }
        (WM_TIMER, Some(app)) => {
            look(app);
            0
        }
        (WM_CLOSE, Some(app)) => {
            // SAFETY: posting takes no pointers.
            unsafe { PostMessageW(app.window, WM_CLOSE, 0, 0) };
            0
        }
        (WM_DPICHANGED, Some(_)) => {
            // SAFETY: with this message comes the place Windows suggests.
            let to = unsafe { *std::ptr::with_exposed_provenance::<RECT>(lparam.cast_unsigned()) };
            // SAFETY: only values are passed.
            unsafe {
                SetWindowPos(
                    window,
                    null_mut(),
                    to.left,
                    to.top,
                    to.right - to.left,
                    to.bottom - to.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
            };
            arrange(window);
            0
        }
        // SAFETY: the arguments are those Windows gave.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_are_shortened_until_they_have_room() {
        let counts = [13, 7, 5, 3];
        let all = counts.iter().sum();
        assert_eq!(counts.map(|count| lines(count, all, all)), counts);
        assert_eq!(counts.map(|count| lines(count, all, 99)), counts);
        for room in 10..all {
            let shown: i32 = counts.iter().map(|count| lines(*count, all, room)).sum();
            assert!(shown <= room, "{shown} of {room}");
        }
        assert_eq!(counts.map(|count| lines(count, all, -5)), [2; 4]);
    }
}
