//! One reusable popup on the window thread. No application message is
//! allowed through the message filter for this window. A frame owns its
//! bitmap, so a call back into the window cannot free a bitmap in use.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt,
    CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET,
    DEFAULT_PITCH, DIB_RGB_COLORS, DT_CALCRECT, DT_EDITCONTROL, DT_END_ELLIPSIS, DT_NOCLIP,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW,
    EndPaint, FW_NORMAL, FW_SEMIBOLD, GdiFlush, GetMonitorInfoW, HBITMAP, HDC, HFONT,
    InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, OUT_DEFAULT_PRECIS,
    PAINTSTRUCT, SRCCOPY, ScreenToClient, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows_sys::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_DROPSHADOW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GWLP_USERDATA,
    GetCursorPos, GetForegroundWindow, GetShellWindow, GetWindowLongPtrW, GetWindowRect,
    HWND_TOPMOST, IDC_ARROW, IDC_HAND, KillTimer, LWA_ALPHA, LoadCursorW, MA_NOACTIVATE,
    RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SetCursor, SetForegroundWindow, SetLayeredWindowAttributes, SetTimer,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, WA_INACTIVE, WM_ACTIVATE,
    WM_CAPTURECHANGED, WM_CLOSE, WM_CONTEXTMENU, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT,
    WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows_sys::core::w;

use super::{App, ICON, pointer};
use crate::flyout::{
    self, Action, Display, Interaction, Measure, Part, Rect, Style, Toggle, Turned, View, scale,
};
use crate::model::{self, Status};
use crate::scene::{Repair, Scene};
use crate::wide::wide;

const WM_MOUSELEAVE: u32 = 0x02a3;
/// Set in what comes with a mouse message while the left button is down.
const MK_LBUTTON: WPARAM = 1;
/// Set in what comes with a key that was down already.
const HELD: LPARAM = 1 << 30;
/// The timer of the moving bars.
const MOTION: usize = 1;
/// It comes round twice a frame, in milliseconds. Windows is not exact
/// enough to be asked for every frame just once.
const MOTION_EVERY: u32 = 16;
/// How often a pinned core map is put above the game in front.
const RAISE_EVERY: Duration = Duration::from_millis(250);
/// How near an edge of the screen has to be to pull the window to it.
const REACH: i32 = 10;
/// How far the pointer may slip on a display that can be clicked before it
/// pulls the window instead.
const SLIP: i32 = 4;
/// Name of the file in the data directory with the displays that show their
/// second thing. Nobody without administrator rights can write there.
const TURNED: &str = "displays";

fn bytes<T>() -> u32 {
    u32::try_from(size_of::<T>()).unwrap_or_default()
}

fn rect(r: RECT) -> Rect {
    Rect::new(
        r.left,
        r.top,
        r.right.saturating_sub(r.left),
        r.bottom.saturating_sub(r.top),
    )
}

fn native(r: Rect) -> RECT {
    RECT {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

struct Dc(HDC);
impl Dc {
    fn new() -> Option<Self> {
        // SAFETY: null asks for a memory DC compatible with the screen.
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        if dc.is_null() { None } else { Some(Self(dc)) }
    }
}

impl Drop for Dc {
    fn drop(&mut self) {
        // SAFETY: the memory DC is owned here and released once.
        unsafe { DeleteDC(self.0) };
    }
}

struct Font(HFONT);

impl Font {
    fn new(style: Style, dpi: u32) -> Option<Self> {
        let weight = match style {
            Style::Bold => FW_SEMIBOLD,
            Style::Body => FW_NORMAL,
        };
        // SAFETY: the face name is a terminated static string.
        let font = unsafe {
            CreateFontW(
                -scale(Style::HEIGHT, dpi),
                0,
                0,
                0,
                weight.cast_signed(),
                0,
                0,
                0,
                DEFAULT_CHARSET.into(),
                OUT_DEFAULT_PRECIS.into(),
                CLIP_DEFAULT_PRECIS.into(),
                ANTIALIASED_QUALITY.into(),
                DEFAULT_PITCH.into(),
                w!("Arial"),
            )
        };
        if font.is_null() {
            None
        } else {
            Some(Self(font))
        }
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: every draw restored the previous font.
        unsafe { DeleteObject(self.0) };
    }
}

struct Fonts {
    dc: Dc,
    bold: Font,
    body: Font,
}

impl Fonts {
    fn new(dpi: u32) -> Option<Self> {
        Some(Self {
            dc: Dc::new()?,
            bold: Font::new(Style::Bold, dpi)?,
            body: Font::new(Style::Body, dpi)?,
        })
    }

    fn draw(
        &self,
        dc: &Dc,
        text: &str,
        style: Style,
        bounds: Rect,
        wrap: bool,
        measure: bool,
    ) -> Rect {
        let font = match style {
            Style::Bold => &self.bold,
            Style::Body => &self.body,
        };
        // Centring is for drawing only: asked to centre while it measures,
        // Windows answers with half the height. A line may be taller than
        // its box, which has room around it, and must not lose its tails.
        // A path has no spaces: only the way an edit control breaks lines
        // keeps the end of one that is wider than the box.
        let flags = DT_NOPREFIX
            | match (wrap, measure) {
                (true, true) => DT_WORDBREAK | DT_EDITCONTROL | DT_CALCRECT,
                (true, false) => DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS,
                (false, true) => DT_SINGLELINE | DT_CALCRECT,
                (false, false) => DT_SINGLELINE | DT_VCENTER | DT_NOCLIP | DT_END_ELLIPSIS,
            };
        let value = wide(text);
        let mut area = native(bounds);
        // SAFETY: the font and memory DC are live on this thread.
        let old = unsafe { SelectObject(dc.0, font.0) };
        // SAFETY: value is terminated, the rectangle is writable and the
        // flags do not ask Windows to modify the string.
        unsafe { DrawTextW(dc.0, value.as_ptr(), -1, &raw mut area, flags) };
        // SAFETY: restore the DC's own font before releasing ours.
        unsafe { SelectObject(dc.0, old) };
        rect(area)
    }
}

impl Measure for Fonts {
    fn size(&self, text: &str, style: Style, wrap_at: Option<i32>) -> (i32, i32) {
        let area = Rect::new(0, 0, wrap_at.unwrap_or(0), 0);
        let result = self.draw(&self.dc, text, style, area, wrap_at.is_some(), true);
        (result.w, result.h)
    }
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: the DC that selected this bitmap is gone.
        unsafe { DeleteObject(self.0) };
    }
}

struct Buffer {
    // Drop the DC before the selected bitmap.
    dc: Dc,
    _bitmap: Bitmap,
    bits: *mut [u8; 4],
    length: usize,
}

impl Buffer {
    fn new(display: &Display, fonts: &Fonts) -> Option<Self> {
        let pixels = flyout::paint(display);
        if pixels.is_empty() {
            return None;
        }
        let dc = Dc::new()?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: bytes::<BITMAPINFOHEADER>(),
                biWidth: display.width,
                biHeight: display.height.checked_neg()?,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        // SAFETY: the header describes an uncompressed 32-bit bitmap,
        // needing no colour table. Windows writes the address to bits.
        let handle = unsafe {
            CreateDIBSection(
                dc.0,
                &raw const info,
                DIB_RGB_COLORS,
                &raw mut bits,
                null_mut(),
                0,
            )
        };
        if handle.is_null() {
            return None;
        }
        let bitmap = Bitmap(handle);
        if bits.is_null() {
            return None;
        }
        // SAFETY: paint returned exactly width * height BGRA pixels. A
        // 32-bit DIB has the same stride. GDI has not used the bitmap yet.
        unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast(), pixels.len()) };
        // SAFETY: the new bitmap is not selected in any other DC.
        if unsafe { SelectObject(dc.0, handle) }.is_null() {
            return None;
        }
        // SAFETY: dc is the memory DC for this buffer.
        unsafe { SetBkMode(dc.0, TRANSPARENT.cast_signed()) };
        for text in &display.texts {
            let [b, g, r, _] = text.colour.to_le_bytes();
            // SAFETY: the DC is live, and the colour is a COLORREF.
            unsafe { SetTextColor(dc.0, u32::from_le_bytes([r, g, b, 0])) };
            fonts.draw(&dc, &text.value, text.style, text.rect, text.wrap, false);
        }
        Some(Self {
            dc,
            _bitmap: bitmap,
            bits: bits.cast(),
            length: pixels.len(),
        })
    }

    /// Paints parts without text again. The display must have the size the
    /// buffer was made for.
    fn repaint(&self, display: &Display, parts: &[Rect]) {
        // SAFETY: completes GDI's own drawing on this thread before the
        // bits are written.
        unsafe { GdiFlush() };
        // SAFETY: the bitmap lives as long as the buffer and has exactly
        // this many pixels. Only this thread has it, GDI is done with it,
        // and nothing else refers to its bits during this call.
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.bits, self.length) };
        for part in parts {
            flyout::repaint(display, *part, pixels);
        }
    }
}

fn icon_rect(main: HWND) -> Option<Rect> {
    let id = NOTIFYICONIDENTIFIER {
        cbSize: bytes::<NOTIFYICONIDENTIFIER>(),
        hWnd: main,
        uID: ICON,
        ..Default::default()
    };
    let mut bounds = RECT::default();
    // SAFETY: the identifier and output rectangle outlive the call.
    let result = unsafe { Shell_NotifyIconGetRect(&raw const id, &raw mut bounds) };
    (result >= 0).then(|| rect(bounds))
}

/// The work area and the whole of the monitor that is nearest.
fn monitor(anchor: Rect) -> Option<(Rect, Rect)> {
    let area = native(anchor);
    // SAFETY: area is a screen rectangle valid for the call.
    let monitor = unsafe { MonitorFromRect(&raw const area, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: bytes::<MONITORINFO>(),
        ..Default::default()
    };
    // SAFETY: info's size identifies the writable structure.
    let ok = unsafe { GetMonitorInfoW(monitor, &raw mut info) };
    (ok != 0).then(|| (rect(info.rcWork), rect(info.rcMonitor)))
}

fn cursor() -> Option<POINT> {
    let mut point = POINT::default();
    // SAFETY: point is writable.
    let ok = unsafe { GetCursorPos(&raw mut point) };
    (ok != 0).then_some(point)
}

/// Has Windows leave the frame alone: it is drawn here, and is square.
fn corners(hwnd: HWND) {
    let set = |attribute: i32, value: u32| {
        // SAFETY: both attributes below take a four-byte value.
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                attribute.cast_unsigned(),
                (&raw const value).cast(),
                bytes::<u32>(),
            )
        };
    };
    set(
        DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_DONOTROUND.cast_unsigned(),
    );
    set(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
}

fn create() -> Option<HWND> {
    let class = w!("corelane-flyout");
    // SAFETY: null selects this program.
    let module = unsafe { GetModuleHandleW(null()) };
    // SAFETY: the cursor is one of Windows' own.
    let arrow = unsafe { LoadCursorW(null_mut(), IDC_ARROW) };
    let registration = WNDCLASSEXW {
        cbSize: bytes::<WNDCLASSEXW>(),
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(procedure),
        hInstance: module,
        hCursor: arrow,
        lpszClassName: class,
        ..Default::default()
    };
    // SAFETY: the procedure and name are valid for the class lifetime.
    if unsafe { RegisterClassExW(&raw const registration) } == 0 {
        // SAFETY: no arguments.
        if unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS {
            return None;
        }
    }
    // SAFETY: this program registered the class. Both names are terminated
    // and no creation data or menu is passed.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            class,
            w!("corelane"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            module,
            null(),
        )
    };
    if hwnd.is_null() {
        return None;
    }
    // A layered window is the only one that can let clicks through to
    // another program. It is not shown before it has an opacity.
    // SAFETY: the window was just created, and only values are passed.
    unsafe { SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) };
    Some(hwnd)
}

/// Whether the window in front fills the screen that has the notification
/// area, which is the main one.
fn fills_main_screen() -> bool {
    // SAFETY: no arguments.
    let window = unsafe { GetForegroundWindow() };
    let mut area = RECT::default();
    // SAFETY: null is refused by the call, and the rectangle is writable.
    if unsafe { GetWindowRect(window, &raw mut area) } == 0 {
        return false;
    }
    let area = rect(area);
    // The main screen starts at the origin.
    monitor(Rect::new(0, 0, 1, 1)).is_some_and(|(_, screen)| screen.within(area) == screen)
}

struct Frame {
    display: Display,
    buffer: Rc<Buffer>,
    fonts: Rc<Fonts>,
    anchor: Rect,
    work: Rect,
    /// Changes while the pointer pulls the window.
    bounds: Cell<Rect>,
    dpi: u32,
    summary: String,
    repair: Option<Repair>,
}

impl Frame {
    /// Whether the pointer that holds the window has hardly moved since.
    fn slipped(&self, grip: (i32, i32)) -> bool {
        let bounds = self.bounds.get();
        cursor().is_none_or(|at| self.slight(grip, (at.x - bounds.x, at.y - bounds.y)))
    }

    /// Whether two points of the window are so close that a hand on the mouse
    /// may not have meant to go from one to the other.
    fn slight(&self, from: (i32, i32), to: (i32, i32)) -> bool {
        let most = scale(SLIP, self.dpi);
        (to.0 - from.0).abs() <= most && (to.1 - from.1).abs() <= most
    }
}

/// A key that was pressed and not let go yet. Only that very key does
/// something then: the map may have changed under the pointer.
#[derive(Clone, Debug, PartialEq)]
struct Pressed {
    action: Action,
    /// What that means now: the key that pauses also goes on again.
    wanted: Option<model::Action>,
    /// What it would put right.
    repair: Option<Repair>,
}

impl Pressed {
    fn on(action: Action, status: &Status, repair: Option<&Repair>) -> Self {
        let wanted = wanted(action, status);
        let repair = repair.filter(|_| action == Action::Fix).cloned();
        Self {
            action,
            wanted,
            repair,
        }
    }
}

#[derive(Default)]
pub(super) struct Flyout {
    window: Cell<HWND>,
    toggle: Cell<Toggle>,
    input: Cell<Interaction>,
    /// Where the window was put by hand. Otherwise it is at the icon.
    spot: Cell<Option<Rect>>,
    /// From the corner of the window to the pointer that pulls it.
    grip: Cell<Option<(i32, i32)>>,
    /// When a pinned window was last put above a game.
    raised: Cell<Option<Instant>>,
    /// What the mouse button was pressed on.
    pressed: RefCell<Option<Pressed>>,
    /// Whether a game is in front, and gets the clicks.
    over_game: Cell<bool>,
    frame: RefCell<Option<Rc<Frame>>>,
}

impl Flyout {
    /// The core map with its displays as they were left the last time.
    pub(super) fn remembered(data: &Path, say: impl FnOnce(&str)) -> Self {
        let turned = match super::kept(&data.join(TURNED)) {
            Ok(text) => Turned::of(&text),
            Err(error) => {
                // Until the first click there is no such file.
                if error.kind() != ErrorKind::NotFound {
                    say(&format!("what the map showed could not be read: {error}"));
                }
                Turned::default()
            }
        };
        Self {
            input: Cell::new(Interaction {
                turned,
                ..Interaction::default()
            }),
            ..Self::default()
        }
    }

    /// Whether the map says which program in the background takes the most.
    pub(super) fn names_busiest(&self) -> bool {
        self.input.get().turned.shows(View::Busiest)
    }

    /// Whether the map has the window LOGS.
    pub(super) fn shows_logs(&self) -> bool {
        self.input.get().logs
    }

    pub(super) fn is_open(&self) -> bool {
        self.current().is_some()
    }

    /// Whether the window lies over a game, which hides the taskbar.
    pub(super) fn is_over_game(&self) -> bool {
        self.over_game.get()
    }

    /// Changes what the window keeps, and returns it as it is then.
    fn change(&self, change: impl FnOnce(&mut Interaction)) -> Interaction {
        let mut input = self.input.get();
        change(&mut input);
        self.input.set(input);
        input
    }

    fn pinned(&self) -> bool {
        self.input.get().pinned
    }

    fn current(&self) -> Option<Rc<Frame>> {
        self.frame.try_borrow().ok()?.clone()
    }

    fn window(&self, app: &App) -> Option<HWND> {
        if self.window.get().is_null() {
            let hwnd = create()?;
            let pointer = std::ptr::from_ref(app).expose_provenance().cast_signed();
            // SAFETY: the App is in run's box until after destroy detaches it.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, pointer) };
            self.window.set(hwnd);
        }
        Some(self.window.get())
    }

    fn open(&self, app: &App, x: i32, y: i32, keyboard: bool) -> Option<()> {
        let hwnd = self.window(app)?;
        let anchor = icon_rect(app.window).unwrap_or(Rect::new(x, y, 0, 0));
        let (work, _) = monitor(anchor)?;
        let start = self.spot.get().unwrap_or(anchor);
        // SAFETY: move the hidden window to its monitor before asking for DPI.
        unsafe {
            SetWindowPos(
                hwnd,
                null_mut(),
                start.x,
                start.y,
                1,
                1,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        };
        // SAFETY: this is the popup just moved.
        let dpi = unsafe { GetDpiForWindow(hwnd) }.clamp(48, 768);
        let fonts = Rc::new(Fonts::new(dpi)?);
        corners(hwnd);
        self.input.set(self.input.get().fresh());
        let mut scene = app.scene();
        // The map does not count as open yet, but its first picture has it.
        app.tell_logs(&mut scene, true);
        let mut display = self.lay_out(&scene, dpi, self.input.get(), &fonts, work);
        if keyboard {
            let focus = display.tab(None, false);
            self.input.set(Interaction {
                focus,
                ..self.input.get()
            });
            display = self.lay_out(&scene, dpi, self.input.get(), &fonts, work);
        }
        let buffer = Rc::new(Buffer::new(&display, &fonts)?);
        let bounds = self.bounds(anchor, work, &display, dpi);
        // A pinned map leaves the keyboard where it is, unless it was opened
        // with it.
        let quiet = self.pinned() && !keyboard;
        let show = SWP_SHOWWINDOW | if quiet { SWP_NOACTIVATE } else { 0 };
        self.present(
            Frame {
                display,
                buffer,
                fonts,
                anchor,
                work,
                bounds: Cell::new(bounds),
                dpi,
                summary: scene.summary(self.input.get().turned),
                repair: scene.repair.clone(),
            },
            Some(show),
        )?;
        // SAFETY: the popup is this thread's own, and no function is passed.
        unsafe { SetTimer(hwnd, MOTION, MOTION_EVERY, None) };
        if !quiet {
            // SAFETY: the popup belongs to this thread and takes the keyboard.
            unsafe { SetForegroundWindow(hwnd) };
            // SAFETY: the window is still owned by this thread.
            unsafe { SetFocus(hwnd) };
        }
        Some(())
    }

    /// Lays out the window for the height there is where it goes.
    fn lay_out(
        &self,
        scene: &Scene,
        dpi: u32,
        input: Interaction,
        fonts: &Fonts,
        work: Rect,
    ) -> Display {
        let most = match self.spot.get().and_then(monitor) {
            Some((_, screen)) => screen.h,
            None => work.h - 2 * scale(12, dpi),
        };
        flyout::layout_within(scene, dpi, input, fonts, most)
    }

    fn bounds(&self, anchor: Rect, work: Rect, display: &Display, dpi: u32) -> Rect {
        let size = (display.width, display.height);
        if let Some(spot) = self.spot.get()
            && let Some((_, screen)) = monitor(spot)
        {
            return flyout::stay(spot, screen, size);
        }
        let gap = scale(12, dpi);
        flyout::place(anchor, work, size, gap, gap)
    }

    /// Draws the open window anew after the screen changed under it.
    fn renew(&self, scene: &Scene) -> Option<()> {
        let old = self.current()?;
        // SAFETY: the popup is this thread's own.
        let dpi = unsafe { GetDpiForWindow(self.window.get()) }.clamp(48, 768);
        let fonts = Rc::new(Fonts::new(dpi)?);
        let display = self.lay_out(scene, dpi, self.input.get(), &fonts, old.work);
        let buffer = Rc::new(Buffer::new(&display, &fonts)?);
        let bounds = self.bounds(old.anchor, old.work, &display, dpi);
        self.present(
            Frame {
                display,
                buffer,
                fonts,
                anchor: old.anchor,
                work: old.work,
                bounds: Cell::new(bounds),
                dpi,
                summary: scene.summary(self.input.get().turned),
                repair: scene.repair.clone(),
            },
            None,
        )
    }

    /// Takes hold of the window at the pointer.
    fn grab(&self, at: (i32, i32)) {
        self.grip.set(Some(at));
        // SAFETY: the popup is this thread's own.
        unsafe { SetCapture(self.window.get()) };
    }

    /// Moves the window along with the pointer that holds it.
    fn pull(&self, frame: &Frame, (x, y): (i32, i32)) {
        let Some(at) = cursor() else {
            return;
        };
        let Some((work, screen)) = monitor(Rect::new(at.x, at.y, 1, 1)) else {
            return;
        };
        let old = frame.bounds.get();
        let to = Rect::new(at.x - x, at.y - y, old.w, old.h);
        let bounds = flyout::drag(to, work, screen, scale(REACH, frame.dpi));
        if bounds == old {
            return;
        }
        // Moving to a screen of another density draws the window anew.
        self.spot.set(Some(bounds));
        frame.bounds.set(bounds);
        // SAFETY: only values are passed, and size and order stay.
        unsafe {
            SetWindowPos(
                self.window.get(),
                null_mut(),
                bounds.x,
                bounds.y,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
            )
        };
    }

    /// Lets the window go. Returns whether it was held.
    fn release(&self) -> bool {
        let held = self.grip.take().is_some();
        if held {
            // SAFETY: no arguments. This thread has the capture.
            unsafe { ReleaseCapture() };
        }
        held
    }

    fn present(&self, frame: Frame, opening: Option<u32>) -> Option<()> {
        let hwnd = self.window.get();
        let previous = self.current();
        let bounds = frame.bounds.get();
        let moved = previous
            .as_ref()
            .is_none_or(|old| old.bounds.get() != bounds);
        let title = previous
            .as_ref()
            .is_none_or(|old| old.summary != frame.summary)
            .then(|| wide(&frame.summary));
        // No borrow of window state may span a call that can send messages.
        let old = self.frame.replace(Some(Rc::new(frame)));
        drop(old);
        if let Some(text) = title {
            // SAFETY: the terminated window title outlives the call.
            unsafe { SetWindowTextW(hwnd, text.as_ptr()) };
        }
        if moved || opening.is_some() {
            let flags = opening.unwrap_or(SWP_NOACTIVATE | SWP_NOZORDER);
            // SAFETY: position and size are values. There are no pointers.
            let ok = unsafe {
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    bounds.x,
                    bounds.y,
                    bounds.w,
                    bounds.h,
                    flags,
                )
            };
            if ok == 0 {
                self.clear();
                return None;
            }
        }
        // SAFETY: null invalidates the entire client area.
        unsafe { InvalidateRect(hwnd, null(), 0) };
        Some(())
    }

    pub(super) fn refresh(&self, scene: &Scene) {
        let Some(old) = self.current() else {
            return;
        };
        let dpi = old.dpi;
        let mut input = self.input.get();
        let display = self.lay_out(scene, dpi, input, &old.fonts, old.work);
        input.focus = input
            .focus
            .filter(|a| display.targets.iter().any(|t| t.action == *a));
        input.hover = input
            .hover
            .filter(|a| display.targets.iter().any(|t| t.action == *a));
        self.input.set(input);
        let summary = scene.summary(input.turned);
        if let Some(parts) = display.damage(&old.display)
            && summary == old.summary
            && scene.repair == old.repair
        {
            self.touch(&old, display, &parts);
            return;
        }
        let Some(buffer) = Buffer::new(&display, &old.fonts).map(Rc::new) else {
            return;
        };
        let bounds = self.bounds(old.anchor, old.work, &display, dpi);
        let _ = self.present(
            Frame {
                display,
                buffer,
                fonts: Rc::clone(&old.fonts),
                anchor: old.anchor,
                work: old.work,
                bounds: Cell::new(bounds),
                dpi,
                summary,
                repair: scene.repair.clone(),
            },
            None,
        );
    }

    /// Shows a frame in which only some parts changed, in the same bitmap.
    fn touch(&self, old: &Frame, display: Display, parts: &[Rect]) {
        // A key may have come or gone without a trace on the picture.
        if parts.is_empty() && display.targets == old.display.targets {
            return;
        }
        old.buffer.repaint(&display, parts);
        let replaced = self.frame.replace(Some(Rc::new(Frame {
            display,
            buffer: Rc::clone(&old.buffer),
            fonts: Rc::clone(&old.fonts),
            summary: old.summary.clone(),
            repair: old.repair.clone(),
            bounds: old.bounds.clone(),
            ..*old
        })));
        drop(replaced);
        for part in parts {
            let area = native(*part);
            // SAFETY: the rectangle outlives the call.
            unsafe { InvalidateRect(self.window.get(), &raw const area, 0) };
        }
    }

    fn clear(&self) {
        if self.frame.take().is_some() {
            self.input.set(self.input.get().fresh());
            self.release();
            self.pressed.replace(None);
            self.let_through(false);
            self.raised.set(None);
            if !self.pinned() {
                self.spot.set(None);
            }
            // SAFETY: the call takes no pointers. Without such a timer it
            // fails and does no harm.
            unsafe { KillTimer(self.window.get(), MOTION) };
            // SAFETY: this popup is reused until shutdown.
            unsafe { ShowWindow(self.window.get(), SW_HIDE) };
        }
    }

    pub(super) fn destroy(&self) {
        self.clear();
        let hwnd = self.window.replace(null_mut());
        if !hwnd.is_null() {
            // SAFETY: detach the pointer before destroying the window.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            // SAFETY: this popup was created on the window thread.
            unsafe { DestroyWindow(hwnd) };
        }
    }

    fn paint(&self) {
        let hwnd = self.window.get();
        let mut paint = PAINTSTRUCT::default();
        // SAFETY: WM_PAINT for this window, with a writable paint record.
        let dc = unsafe { BeginPaint(hwnd, &raw mut paint) };
        if !dc.is_null()
            && let Some(frame) = self.current()
        {
            // SAFETY: both DCs stay alive. The source rectangle is the DIB.
            unsafe {
                BitBlt(
                    dc,
                    0,
                    0,
                    frame.display.width,
                    frame.display.height,
                    frame.buffer.dc.0,
                    0,
                    0,
                    SRCCOPY,
                )
            };
        }
        // SAFETY: the same window and record as BeginPaint.
        unsafe { EndPaint(hwnd, &raw const paint) };
    }

    /// Has the clicks on the window go to what is under it, or not.
    fn let_through(&self, on: bool) {
        if self.over_game.replace(on) != on {
            self.style(WS_EX_TRANSPARENT, on);
        }
    }

    /// Gives the window an extended style, or takes it away.
    fn style(&self, bit: u32, on: bool) {
        let hwnd = self.window.get();
        // SAFETY: the popup is this thread's own.
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        let bit = isize::try_from(bit).unwrap_or_default();
        let style = if on { style | bit } else { style & !bit };
        // SAFETY: only a style bit of our own window changes.
        unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style) };
    }

    fn raise(&self) {
        // SAFETY: only values are passed, and the window is not activated.
        unsafe {
            SetWindowPos(
                self.window.get(),
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            )
        };
    }

    fn hover(&self, app: &App, action: Option<Action>) {
        let mut input = self.input.get();
        if input.hover != action {
            input.hover = action;
            self.input.set(input);
            self.refresh(&app.scene());
        }
    }
}

/// What a key of the main window asks for, as the menu of the icon does.
fn wanted(key: Action, status: &Status) -> Option<model::Action> {
    match (key, status) {
        (Action::Play, Status::Stopped(_)) => Some(model::Action::Start),
        (Action::Play | Action::Pause, Status::Paused) => Some(model::Action::Resume),
        (Action::Pause, Status::Starting | Status::Running) => Some(model::Action::Pause),
        (Action::Open, _) => Some(model::Action::Edit),
        _ => None,
    }
}

impl App {
    pub(super) fn toggle_map(&self, x: i32, y: i32, keyboard: bool) {
        if self.busy.get() || self.over.get() {
            return;
        }
        let mut toggle = self.flyout.toggle.get();
        let select = toggle.select(keyboard, Instant::now());
        self.flyout.toggle.set(toggle);
        if select {
            if self.flyout.current().is_some() {
                self.hide_map(false);
            } else if self.flyout.open(self, x, y, keyboard).is_none() {
                self.shared.trouble("could not open the core map");
            }
        }
    }

    fn hide_map(&self, deactivated: bool) {
        if self.flyout.current().is_none() {
            return;
        }
        if deactivated {
            let over = icon_rect(self.window)
                .zip(cursor())
                .is_some_and(|(icon, p)| icon.contains(p.x, p.y));
            let mut toggle = self.flyout.toggle.get();
            toggle.deactivated(over, Instant::now());
            self.flyout.toggle.set(toggle);
        }
        self.flyout.clear();
        self.shared.bench().view.dismiss();
        if !self.over.get() {
            self.show();
        }
    }

    fn game_in_front(&self) -> bool {
        // SAFETY: no arguments.
        let front = super::outside::front::owner(unsafe { GetForegroundWindow() });
        let bench = self.shared.bench();
        let mut games = bench.roster.games.iter();
        games.any(|game| Some(game.process.pid) == front)
    }

    /// Whether a game covers the notification area, and with it the icon.
    pub(super) fn icon_is_covered(&self) -> bool {
        self.game_in_front() && fills_main_screen()
    }

    /// Keeps a pinned map above a game, out of the way of its clicks.
    /// Returns whether it is.
    fn watch_front(&self) -> bool {
        let popup = &self.flyout;
        if !popup.pinned() {
            return false;
        }
        let game = self.game_in_front();
        let came = game && !popup.is_over_game();
        popup.let_through(game);
        let recent = |at: Instant| at.elapsed() < RAISE_EVERY;
        if came || game && !popup.raised.get().is_some_and(recent) {
            popup.raised.set(Some(Instant::now()));
            popup.release();
            popup.pressed.replace(None);
            popup.hover(self, None);
            // A game can be topmost itself, and then covers this window
            // when it comes to the front or changes the screen.
            popup.raise();
        }
        game
    }

    fn pin(&self, frame: &Frame) {
        let popup = &self.flyout;
        let mut input = popup.input.get();
        input.pinned = !input.pinned;
        popup.input.set(input);
        // Without this a click leaves no window in front at all, and the
        // keyboard with none, even if the window refuses to be activated.
        popup.style(WS_EX_NOACTIVATE, input.pinned);
        if input.pinned {
            popup.spot.set(Some(frame.bounds.get()));
        } else {
            popup.let_through(false);
            // Closed by the next click elsewhere, which only a window in
            // front hears about.
            // SAFETY: the popup is this thread's own.
            unsafe { SetForegroundWindow(popup.window.get()) };
        }
        popup.refresh(&self.scene());
    }

    /// Has the displays show something else, and remembers it.
    fn turn(&self, turn: impl FnOnce(&mut Turned)) {
        let input = self.flyout.change(|input| turn(&mut input.turned));
        let file = self.shared.data.path().join(TURNED);
        if let Err(error) = fs::write(file, input.turned.text()) {
            self.shared
                .trouble(&format!("what the map shows could not be kept: {error}"));
        }
        self.flyout.refresh(&self.scene());
    }

    /// Opens the menu of the display that the pointer is on or that has the
    /// keyboard. Anything else has none.
    fn map_menu(&self, frame: &Frame, lparam: LPARAM) {
        let popup = &self.flyout;
        // The other button is down, and may be pulling the window.
        if popup.grip.get().is_some() || popup.pressed.borrow().is_some() {
            return;
        }
        let bounds = frame.bounds.get();
        // This place stands for the key, which has none.
        if lparam == -1 {
            let focus = self.flyout.input.get().focus;
            let mut targets = frame.display.targets.iter();
            let target = targets.find(|target| Some(target.action) == focus);
            if let Some((Action::Turn(part), area)) = target.map(|on| (on.action, on.rect)) {
                self.choose_view(part, bounds.x + area.x, bounds.y + area.bottom());
            }
            return;
        }
        let (x, y) = pointer(lparam);
        if let Some(Action::Turn(part)) = frame.display.hit(x - bounds.x, y - bounds.y) {
            self.choose_view(part, x, y);
        }
    }

    /// Opens a menu with what a display can show, at a place on the screen.
    fn choose_view(&self, part: Part, x: i32, y: i32) {
        if self.busy.get() {
            return;
        }
        let scene = self.scene();
        // The program may have gone since the map was drawn, and with it the
        // two names of the title.
        let file = scene.file.as_deref();
        if part == Part::Title && file.is_none() {
            return;
        }
        let turned = self.flyout.input.get().turned;
        let entries = model::views(part, turned, &scene.song, file.unwrap_or_default());
        let hwnd = self.flyout.window.get();
        // SAFETY: no arguments.
        let front = unsafe { GetForegroundWindow() };
        self.busy.set(true);
        // The map owns it, or it would close when the menu opens.
        let chosen = super::choose(hwnd, &entries, &self.bound.get(), x, y);
        self.busy.set(false);
        if self.over.get() {
            return;
        }
        // A pinned map takes the keyboard for the menu and no longer. A click
        // elsewhere has given it to another window already.
        // SAFETY: no arguments.
        let still = unsafe { GetForegroundWindow() } == hwnd;
        if self.flyout.pinned() && still && front != hwnd {
            // SAFETY: this takes any window, also one that is gone by now.
            let gone = unsafe { SetForegroundWindow(front) } == 0;
            // Then the next one has its turn, as after any window that closes,
            // and without one the desktop.
            if gone {
                let next = super::outside::front::uppermost().map(|(window, _)| window);
                // SAFETY: no arguments.
                let next = next.unwrap_or_else(|| unsafe { GetShellWindow() });
                // SAFETY: as above.
                unsafe { SetForegroundWindow(next) };
            }
        }
        if let Some(model::Chosen::View(view)) = chosen {
            self.turn(|turned| turned.show(view));
        }
    }

    /// Has the map open and pinned, so that it stays while something else is
    /// clicked, with the window LOGS or without if that matters.
    #[cfg(feature = "demo")]
    pub(super) fn keep_map_open(&self, logs: Option<bool>) {
        let popup = &self.flyout;
        popup.change(|input| input.logs = logs.unwrap_or(input.logs));
        if popup.current().is_some() {
            popup.refresh(&self.scene());
            return;
        }
        if popup.window(self).is_none() {
            return;
        }
        popup.change(|input| input.pinned = true);
        popup.style(WS_EX_NOACTIVATE, true);
        if popup.open(self, 0, 0, false).is_some() {
            let bounds = popup.current().map(|frame| frame.bounds.get());
            popup.spot.set(bounds);
        }
    }

    fn repair(&self, button: &Repair) {
        let remote = self.remote.try_borrow().ok().and_then(|r| r.clone());
        let now = Instant::now();
        // Mark it pending before sending. The serving thread can answer
        // before this thread gets back from reassert.
        let ready = {
            let mut bench = self.shared.bench();
            bench.mode == super::meter::Mode::Running && bench.view.begin(button, now)
        };
        if ready && !remote.is_some_and(|r| r.reassert(button.offenders.clone())) {
            let why = self.shared.bench().view.refused();
            self.shared.trouble(&format!("Not confirmed: {why}"));
        }
        self.show();
    }

    /// Does what a key is for. What it asks of corelane is what it stood for
    /// when that was looked at: the status may have changed since.
    fn activate(&self, action: Action, wanted: Option<model::Action>) {
        let Some(frame) = self.flyout.current() else {
            return;
        };
        if !frame.display.targets.iter().any(|t| t.action == action) {
            return;
        }
        match action {
            Action::Close => self.hide_map(false),
            Action::Play | Action::Pause | Action::Open => {
                if let Some(wanted) = wanted {
                    self.act(wanted, &self.shared.status(), super::By::Menu);
                }
            }
            Action::Pin => self.pin(&frame),
            Action::Turn(part) => self.turn(|turned| turned.turn(part)),
            Action::Cores => {
                self.flyout
                    .change(|input| input.hide_cores = !input.hide_cores);
                self.flyout.refresh(&self.scene());
            }
            Action::Logs => {
                self.flyout.change(|input| input.logs = !input.logs);
                self.flyout.refresh(&self.scene());
            }
            Action::Fix => {
                if let Some(button) = &frame.repair {
                    self.repair(button);
                }
            }
        }
    }

    fn map_key(&self, key: u16, display: &Display) -> bool {
        let mut input = self.flyout.input.get();
        match key {
            VK_ESCAPE => self.hide_map(false),
            VK_RETURN | VK_SPACE => {
                if let Some(action) = input.focus {
                    self.activate(action, wanted(action, &self.shared.status()));
                }
            }
            VK_TAB => {
                // SAFETY: the shift virtual key takes no pointers.
                let back = unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0;
                input.focus = display.tab(input.focus, back);
                self.flyout.input.set(input);
                self.flyout.refresh(&self.scene());
            }
            _ => return false,
        }
        true
    }

    fn map_message(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let popup = &self.flyout;
        // A close while hidden must not destroy the window we will reuse.
        if message == WM_CLOSE {
            self.hide_map(false);
            return Some(0);
        }
        let frame = popup.current()?;
        let hwnd = popup.window.get();
        let at = pointer(lparam);
        let hit = || frame.display.hit(at.0, at.1);
        let pressed = || {
            let action = hit()?;
            let status = self.shared.status();
            Some(Pressed::on(action, &status, frame.repair.as_ref()))
        };
        match message {
            WM_PAINT => popup.paint(),
            WM_TIMER if wparam == MOTION => {
                self.watch_front();
                self.frame();
            }
            WM_ERASEBKGND => return Some(1),
            WM_ACTIVATE if wparam & 0xffff == WA_INACTIVE as usize => {
                if !popup.pinned() {
                    self.hide_map(true);
                }
            }
            // A pinned map takes the keyboard from no other program.
            WM_MOUSEACTIVATE if popup.pinned() => return isize::try_from(MA_NOACTIVATE).ok(),
            WM_DPICHANGED | WM_DISPLAYCHANGE => {
                // A game that changes the resolution must not close it, nor
                // a screen of another density it is pulled to.
                let stays = popup.pinned() || popup.grip.get().is_some();
                if !stays || popup.renew(&self.scene()).is_none() {
                    self.hide_map(false);
                }
            }
            // One press does one thing, however long the key is held.
            WM_KEYDOWN
                if lparam & HELD != 0
                    && [VK_RETURN, VK_SPACE].map(usize::from).contains(&wparam) => {}
            WM_KEYDOWN if self.map_key(u16::try_from(wparam).ok()?, &frame.display) => {}
            // The game came to the front since the last look, and the click
            // was meant for it.
            WM_LBUTTONDOWN | WM_CONTEXTMENU if self.watch_front() => {}
            WM_LBUTTONDOWN => {
                let on = pressed();
                // A display can be clicked, and the window pulled by it.
                let loose = |key: &Pressed| matches!(key.action, Action::Turn(_));
                if on.as_ref().is_none_or(loose) {
                    popup.grab(at);
                }
                popup.pressed.replace(on);
            }
            // Another window has the mouse now, and hears it let go.
            WM_CAPTURECHANGED => {
                popup.grip.set(None);
                popup.pressed.replace(None);
            }
            WM_MOUSEMOVE if popup.grip.get().is_some() => {
                // Let go where a window in the background does not hear it.
                let grip = popup.grip.get()?;
                if wparam & MK_LBUTTON == 0 {
                    popup.release();
                    popup.pressed.replace(None);
                } else if popup.pressed.borrow().is_none() || !frame.slipped(grip) {
                    popup.pressed.replace(None);
                    popup.pull(&frame, grip);
                }
            }
            WM_MOUSEMOVE => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: bytes::<TRACKMOUSEEVENT>(),
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: track describes the live popup and is writable.
                unsafe { TrackMouseEvent(&raw mut track) };
                popup.hover(self, hit());
            }
            WM_MOUSELEAVE => {
                popup.pressed.replace(None);
                popup.hover(self, None);
            }
            WM_LBUTTONUP => {
                // It may have gone far without a message on the way.
                let grip = popup.grip.get();
                let slight = grip.is_none_or(|grip| frame.slight(grip, at));
                // Before the mouse is let go of, which forgets it.
                let before = popup.pressed.take();
                popup.release();
                let same = |key: &Pressed| slight && pressed().as_ref() == Some(key);
                if let Some(key) = before.filter(same) {
                    self.activate(key.action, key.wanted);
                }
            }
            // The other mouse button, or the key for a menu.
            WM_CONTEXTMENU => self.map_menu(&frame, lparam),
            WM_SETCURSOR => {
                let mut point = cursor()?;
                // SAFETY: the point is writable and belongs to this screen.
                if unsafe { ScreenToClient(hwnd, &raw mut point) } == 0
                    || frame.display.hit(point.x, point.y).is_none()
                {
                    return None;
                }
                // SAFETY: IDC_HAND is a shared Windows cursor.
                let pointer = unsafe { LoadCursorW(null_mut(), IDC_HAND) };
                // SAFETY: the cursor was just loaded.
                unsafe { SetCursor(pointer) };
                return Some(1);
            }
            _ => return None,
        }
        Some(0)
    }
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: read the value associated with this window.
    let kept = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    let app = std::ptr::with_exposed_provenance::<App>(kept.cast_unsigned());
    // SAFETY: null during creation and destruction. Otherwise this points
    // into the same live box as the main window, shared on this thread.
    if let Some(app) = unsafe { app.as_ref() }
        && let Some(result) = app.map_message(message, wparam, lparam)
    {
        return result;
    }
    // SAFETY: forward exactly the arguments Windows passed.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use corelane_core::skin::files::Choice;

    use super::*;
    use crate::flyout::Text;
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;

    #[test]
    fn text_reaches_the_bitmap_and_stays_inside_its_rectangle() {
        for dpi in [96, 192] {
            let fonts = Fonts::new(dpi).unwrap();
            let text = "Game & app";
            let (width, height) = fonts.size(text, Style::Bold, None);
            assert!(width > 0 && height > 0);
            let area = Rect::new(10, 10, width, height);
            let display = Display {
                width: width + 20,
                height: height + 20,
                texts: vec![Text {
                    rect: area,
                    value: text.into(),
                    style: Style::Bold,
                    colour: 0xff_ff_ff,
                    wrap: false,
                }],
                ..Display::default()
            };
            let buffer = Buffer::new(&display, &fonts).unwrap();
            // SAFETY: complete GDI work on this thread before reading the bits.
            unsafe { GdiFlush() };
            let length =
                usize::try_from(display.width.checked_mul(display.height).unwrap()).unwrap();
            // SAFETY: the live top-down bitmap contains precisely length
            // pixels of four bytes each. Nothing draws until this read ends.
            let pixels = unsafe { std::slice::from_raw_parts(buffer.bits, length) };
            let mut ink = 0;
            for (index, &[b, g, r, _]) in pixels.iter().enumerate() {
                if r | g | b != 0 {
                    let offset = i32::try_from(index).unwrap();
                    assert!(area.contains(offset % display.width, offset / display.width));
                    ink += 1;
                }
            }
            assert!(ink > 0);
        }
    }

    #[test]
    fn a_click_is_on_the_key_that_was_pressed_or_on_none() {
        let repair = |name: &str| Repair {
            owner: crate::scene::Owner::Apps,
            cores: "freq cores",
            name: name.into(),
            offenders: vec![],
            enabled: true,
        };
        let (render, encode) = (repair("Render"), repair("Encode"));
        let on = |action, repair| Pressed::on(action, &Status::Running, Some(repair));
        assert_eq!(on(Action::Fix, &render), on(Action::Fix, &render));
        // Another program has the wrong cores by now.
        assert_ne!(on(Action::Fix, &render), on(Action::Fix, &encode));
        // Which is nothing to the other keys.
        assert_eq!(on(Action::Pin, &render), on(Action::Pin, &encode));
        assert_ne!(on(Action::Pause, &render), on(Action::Open, &render));
        // Paused by the hotkey meanwhile: now it would go on again.
        let paused = Pressed::on(Action::Pause, &Status::Paused, None);
        assert_ne!(on(Action::Pause, &render), paused);
    }

    #[test]
    fn a_line_is_as_tall_alone_as_it_is_wrapped() {
        for dpi in [96, 144, 192] {
            let fonts = Fonts::new(dpi).unwrap();
            for style in [Style::Bold, Style::Body] {
                let (_, alone) = fonts.size("Ag", style, None);
                assert_eq!(alone, fonts.size("Ag", style, Some(1000)).1);
                assert!(alone >= scale(Style::HEIGHT, dpi));
            }
        }
    }

    #[test]
    fn a_path_wider_than_the_box_goes_on_in_the_next_line() {
        let fonts = Fonts::new(96).unwrap();
        let path = r"C:\Users\Somebody\AppData\Roaming\corelane\config.toml";
        let (whole, line) = fonts.size(path, Style::Body, None);
        let (width, height) = fonts.size(path, Style::Body, Some(whole * 2 / 3));
        assert!(width <= whole * 2 / 3);
        assert_eq!(height, 2 * line);
    }

    #[test]
    fn a_line_taller_than_its_box_keeps_its_tails() {
        let rows = |height: i32| {
            let fonts = Fonts::new(96).unwrap();
            let (width, line) = fonts.size("g", Style::Bold, None);
            let display = Display {
                width: width + 4,
                height: line + 20,
                texts: vec![Text {
                    rect: Rect::new(2, 10 + (line - height) / 2, width, height),
                    value: "g".into(),
                    style: Style::Bold,
                    colour: 0xff_ff_ff,
                    wrap: false,
                }],
                ..Display::default()
            };
            let buffer = Buffer::new(&display, &fonts).unwrap();
            // SAFETY: complete GDI work on this thread before reading the bits.
            unsafe { GdiFlush() };
            let length = usize::try_from(display.width * display.height).unwrap();
            // SAFETY: the live bitmap has exactly length pixels of four bytes.
            let pixels = unsafe { std::slice::from_raw_parts(buffer.bits, length) };
            pixels
                .chunks_exact(usize::try_from(display.width).unwrap())
                .filter(|row| row.iter().any(|&[b, g, r, _]| b | g | r != 0))
                .count()
        };
        let line = Fonts::new(96).unwrap().size("g", Style::Bold, None).1;
        assert!(rows(line) > 0);
        assert_eq!(rows(line), rows(line - 8));
    }

    #[test]
    fn keys_ask_only_for_what_the_menu_offers() {
        let stopped = Status::Stopped("why".into());
        for status in [Status::Starting, Status::Running, Status::Paused, stopped] {
            let offered = model::menu(&status, &[], &Choice::default(), None);
            for key in [Action::Play, Action::Pause, Action::Open] {
                if let Some(action) = wanted(key, &status) {
                    assert!(
                        offered.contains(&model::Entry::Item(action)),
                        "{key:?} {status:?}"
                    );
                }
            }
            assert_eq!(wanted(Action::Close, &status), None);
        }
        assert_eq!(wanted(Action::Play, &Status::Running), None);
        assert_eq!(
            wanted(Action::Pause, &Status::Running),
            Some(model::Action::Pause)
        );
        assert_eq!(
            wanted(Action::Play, &Status::Paused),
            Some(model::Action::Resume)
        );
    }

    #[test]
    fn a_popup_can_be_created_and_destroyed_without_showing_it() {
        let window = create().unwrap();
        // SAFETY: this test owns the hidden popup.
        let visible = unsafe { IsWindowVisible(window) };
        // SAFETY: destroy it once, on the creating thread.
        let destroyed = unsafe { DestroyWindow(window) };
        assert_eq!(visible, 0);
        assert_ne!(destroyed, 0);
    }
}
