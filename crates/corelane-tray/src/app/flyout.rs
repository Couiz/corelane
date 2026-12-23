//! One reusable popup on the window thread. No application message is
//! allowed through the message filter for this window. A frame owns its
//! bitmap, so a call back into the window cannot free a bitmap in use.

use std::cell::{Cell, RefCell};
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
    GetKeyState, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE, VK_RETURN,
    VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows_sys::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_DROPSHADOW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetCursorPos,
    GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, IDC_HAND, KillTimer, LoadCursorW, RegisterClassExW,
    SW_HIDE, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SetCursor, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, WA_INACTIVE,
    WM_ACTIVATE, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows_sys::core::w;

use super::{App, ICON};
use crate::flyout::{self, Action, Display, Interaction, Measure, Rect, Style, Toggle, scale};
use crate::model::{self, Status};
use crate::scene::{Repair, Scene};
use crate::wide::wide;

const WM_MOUSELEAVE: u32 = 0x02a3;
/// The timer of the moving bars.
const MOTION: usize = 1;
/// It comes round twice a frame, in milliseconds. Windows is not exact
/// enough to be asked for every frame just once.
const MOTION_EVERY: u32 = 16;
/// How long a long title stays before it moves on by a letter.
const SCROLL_EVERY: Duration = Duration::from_millis(200);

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

fn work_area(anchor: Rect) -> Option<Rect> {
    let area = native(anchor);
    // SAFETY: area is a screen rectangle valid for the call.
    let monitor = unsafe { MonitorFromRect(&raw const area, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: bytes::<MONITORINFO>(),
        ..Default::default()
    };
    // SAFETY: info's size identifies the writable structure.
    let ok = unsafe { GetMonitorInfoW(monitor, &raw mut info) };
    (ok != 0).then(|| rect(info.rcWork))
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
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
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
    (!hwnd.is_null()).then_some(hwnd)
}

struct Frame {
    display: Display,
    buffer: Rc<Buffer>,
    fonts: Rc<Fonts>,
    anchor: Rect,
    work: Rect,
    bounds: Rect,
    dpi: u32,
    summary: String,
    repair: Option<Repair>,
}

#[derive(Default)]
pub(super) struct Flyout {
    window: Cell<HWND>,
    toggle: Cell<Toggle>,
    input: Cell<Interaction>,
    /// When the core map was opened, from which a long title moves.
    opened: Cell<Option<Instant>>,
    frame: RefCell<Option<Rc<Frame>>>,
}

impl Flyout {
    pub(super) fn is_open(&self) -> bool {
        self.current().is_some()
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
        let work = work_area(anchor)?;
        // SAFETY: move the hidden window to its monitor before asking for DPI.
        unsafe {
            SetWindowPos(
                hwnd,
                null_mut(),
                anchor.x,
                anchor.y,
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
        self.opened.set(Some(Instant::now()));
        let scene = app.scene();
        let mut display = flyout::layout(&scene, dpi, self.input.get(), fonts.as_ref());
        if keyboard {
            let focus = display.tab(None, false);
            self.input.set(Interaction {
                focus,
                ..self.input.get()
            });
            display = flyout::layout(&scene, dpi, self.input.get(), fonts.as_ref());
        }
        let buffer = Rc::new(Buffer::new(&display, &fonts)?);
        let gap = scale(12, dpi);
        let bounds = flyout::place(anchor, work, (display.width, display.height), gap, gap);
        self.present(
            Frame {
                display,
                buffer,
                fonts,
                anchor,
                work,
                bounds,
                dpi,
                summary: scene.summary(),
                repair: scene.repair.clone(),
            },
            true,
        )?;
        // SAFETY: the popup is this thread's own, and no function is passed.
        unsafe { SetTimer(hwnd, MOTION, MOTION_EVERY, None) };
        // SAFETY: the popup belongs to this thread and takes the keyboard.
        unsafe { SetForegroundWindow(hwnd) };
        // SAFETY: the window is still owned by this thread.
        unsafe { SetFocus(hwnd) };
        Some(())
    }

    fn present(&self, frame: Frame, opening: bool) -> Option<()> {
        let hwnd = self.window.get();
        let previous = self.current();
        let bounds = frame.bounds;
        let moved = previous.as_ref().is_none_or(|old| old.bounds != bounds);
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
        if moved || opening {
            let flags = if opening {
                SWP_SHOWWINDOW
            } else {
                SWP_NOACTIVATE | SWP_NOZORDER
            };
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
        input.scroll = self.opened.get().map_or(0, |at| {
            let steps = at.elapsed().as_millis() / SCROLL_EVERY.as_millis();
            usize::try_from(steps).unwrap_or_default()
        });
        let display = flyout::layout(scene, dpi, input, old.fonts.as_ref());
        input.focus = input
            .focus
            .filter(|a| display.targets.iter().any(|t| t.action == *a));
        input.hover = input
            .hover
            .filter(|a| display.targets.iter().any(|t| t.action == *a));
        if scene.history.is_empty() || scene.repair.is_some() {
            input.expanded = false;
        }
        self.input.set(input);
        let summary = scene.summary();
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
        let gap = scale(12, dpi);
        let size = (display.width, display.height);
        let bounds = flyout::place(old.anchor, old.work, size, gap, gap);
        let _ = self.present(
            Frame {
                display,
                buffer,
                fonts: Rc::clone(&old.fonts),
                anchor: old.anchor,
                work: old.work,
                bounds,
                dpi,
                summary,
                repair: scene.repair.clone(),
            },
            false,
        );
    }

    /// Shows a frame in which only bars and the title moved, in the same
    /// bitmap.
    fn touch(&self, old: &Frame, display: Display, parts: &[Rect]) {
        if parts.is_empty() {
            return;
        }
        old.buffer.repaint(&display, parts);
        let replaced = self.frame.replace(Some(Rc::new(Frame {
            display,
            buffer: Rc::clone(&old.buffer),
            fonts: Rc::clone(&old.fonts),
            summary: old.summary.clone(),
            repair: old.repair.clone(),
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
        (Action::Reload, Status::Starting | Status::Running | Status::Paused) => {
            Some(model::Action::Reload)
        }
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
                self.shared.say("could not open the core map");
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
            self.shared.say(&format!("Not confirmed: {why}"));
        }
        self.show();
    }

    fn activate(&self, action: Option<Action>) {
        let Some(action) = action else {
            return;
        };
        let Some(frame) = self.flyout.current() else {
            return;
        };
        if !frame.display.targets.iter().any(|t| t.action == action) {
            return;
        }
        match action {
            Action::Close => self.hide_map(false),
            Action::Play | Action::Pause | Action::Open | Action::Reload => {
                // The status may have changed since the key was drawn.
                let status = self.shared.status();
                if let Some(wanted) = wanted(action, &status) {
                    self.act(wanted, &status, super::By::Menu);
                }
            }
            Action::Cores | Action::Alerts => {
                let mut input = self.flyout.input.get();
                if action == Action::Cores {
                    input.hide_cores = !input.hide_cores;
                } else {
                    input.hide_alerts = !input.hide_alerts;
                }
                self.flyout.input.set(input);
                self.flyout.refresh(&self.scene());
            }
            Action::Fix => {
                if let Some(button) = &frame.repair {
                    self.repair(button);
                }
            }
            Action::Review => {
                let mut input = self.flyout.input.get();
                input.expanded = !input.expanded;
                self.flyout.input.set(input);
                if input.expanded {
                    self.shared.bench().view.monitor.review();
                }
                self.show();
            }
        }
    }

    fn map_key(&self, key: u16, display: &Display) -> bool {
        let mut input = self.flyout.input.get();
        match key {
            VK_ESCAPE => self.hide_map(false),
            VK_RETURN | VK_SPACE => self.activate(input.focus),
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
        let hit = || {
            let [a, b, c, d, ..] = lparam.to_le_bytes();
            frame.display.hit(
                i16::from_le_bytes([a, b]).into(),
                i16::from_le_bytes([c, d]).into(),
            )
        };
        match message {
            WM_PAINT => popup.paint(),
            WM_TIMER if wparam == MOTION => self.frame(),
            WM_ERASEBKGND => return Some(1),
            WM_ACTIVATE if wparam & 0xffff == WA_INACTIVE as usize => self.hide_map(true),
            WM_DPICHANGED | WM_DISPLAYCHANGE => self.hide_map(false),
            WM_KEYDOWN if self.map_key(u16::try_from(wparam).ok()?, &frame.display) => {}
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
            WM_MOUSELEAVE => popup.hover(self, None),
            WM_LBUTTONUP => self.activate(hit()),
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
            let offered = model::menu(&status);
            for key in [Action::Play, Action::Pause, Action::Open, Action::Reload] {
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
