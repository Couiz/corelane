//! Hearing that the session is ending, in a program that has a console and
//! no window.
//!
//! Windows tells a console program of a logoff and of a shutdown through
//! its console control handler only for as long as it takes the program
//! for a console program, which it stops doing once the program has loaded
//! user32.dll or gdi32.dll. corelane has. It is then told the way programs
//! with windows are told: each of its top-level windows is sent
//! `WM_QUERYENDSESSION`, and then `WM_ENDSESSION`. A program without such
//! a window is told nothing and ended.
//!
//! So this makes one, which is never shown, on a thread of its own that
//! does nothing but wait for what the window is sent. It is an ordinary
//! window all the same, not one for messages only: those are not told
//! when the session ends.
//!
//! The process runs with administrator rights on a desktop where programs
//! without them run too. Windows keeps most of their messages from this
//! window, and the most that any message can do here is to have everything
//! put back.

use std::io;
use std::ptr::{self, null, null_mut};
use std::sync::mpsc::{Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows_sys::Win32::Foundation::{ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW,
    GetWindowLongPtrW, MSG, PostThreadMessageW, RegisterClassExW, SetWindowLongPtrW, WM_CLOSE,
    WM_ENDSESSION, WM_QUERYENDSESSION, WM_QUIT, WNDCLASSEXW,
};

use super::Remote;

/// Name of the window's class. It is not the one corelane has in the
/// notification area, by which `corelane install` finds that one.
const CLASS: &str = "corelane-run";
/// What the window is called, for whoever lists the windows there are.
const TITLE: &str = "corelane run";

/// What the window's procedure finds with the window.
struct Listener {
    stopper: Remote,
    /// How long the end of the session waits for serving to end.
    patience: Duration,
}

/// A window that is never shown, on a thread of its own, through which
/// Windows says that the session is ending. Serving is then asked to stop
/// and waited for, since Windows ends the program once it has answered.
///
/// A request to close the window, which is how one program asks another
/// to leave, asks for a stop as well, and leaves the window where it is.
///
/// When this is dropped, the thread is told to quit and waited for, and
/// the window goes with it.
pub(super) struct SessionEnd {
    /// The thread the window belongs to, as Windows numbers it.
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl SessionEnd {
    /// Starts to listen. When the session ends, `stopper` is asked for a
    /// stop, and serving is waited for, but no longer than `patience`.
    ///
    /// # Errors
    ///
    /// Returns an error when the thread cannot be started or Windows will
    /// not make the window.
    pub(super) fn start(stopper: Remote, patience: Duration) -> io::Result<Self> {
        Self::start_with_window(stopper, patience).map(|(listening, _)| listening)
    }

    /// [`SessionEnd::start`], which also returns the window, for a test
    /// to send it what Windows would.
    fn start_with_window(stopper: Remote, patience: Duration) -> io::Result<(Self, HWND)> {
        let (made, heard) = channel();
        let thread = thread::Builder::new()
            .name("corelane-session-end".to_owned())
            .spawn(move || listen(&Listener { stopper, patience }, &made))?;
        // It says whether it has a window before it waits for anything.
        match heard.recv() {
            Ok(Ok((window, thread_id))) => {
                let listening = Self {
                    thread_id,
                    thread: Some(thread),
                };
                // A handle is a name Windows knows the window by, and
                // points to nothing in this program: its address is all
                // there is to it.
                Ok((listening, ptr::without_provenance_mut(window)))
            }
            Ok(Err(error)) => Err(error),
            Err(_) => Err(io::Error::other(
                "the thread that listens for the end of the session ended before it began",
            )),
        }
    }
}

impl Drop for SessionEnd {
    fn drop(&mut self) {
        // SAFETY: the call takes no pointers.
        let told = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) } != 0;
        // A thread that could not be told is not waited for: it would not
        // come. It is left to go on listening, which does no harm.
        if let Some(thread) = self.thread.take().filter(|_| told) {
            // It does nothing that could panic; if it did, there is
            // nothing to be done about it here.
            let _ = thread.join();
        }
    }
}

/// Makes the window and deals with what it is sent, until this thread is
/// told to quit. `made` is told the window, by its address, and the
/// thread, or why there is no window.
fn listen(listener: &Listener, made: &Sender<io::Result<(usize, u32)>>) {
    let window = match window() {
        Ok(window) => window,
        Err(error) => {
            // If nobody waits to hear it, there is nobody to tell.
            let _ = made.send(Err(error));
            return;
        }
    };
    let kept = ptr::from_ref(listener).expose_provenance().cast_signed();
    // SAFETY: the call takes no pointers; what is kept is read back in
    // `procedure`.
    unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, kept) };
    // SAFETY: the call takes no arguments.
    let thread_id = unsafe { GetCurrentThreadId() };
    let _ = made.send(Ok((window.addr(), thread_id)));

    let mut message = MSG::default();
    // Zero is the request to quit, and less than zero an error.
    // SAFETY: `message` is valid for a write.
    while unsafe { GetMessageW(&raw mut message, null_mut(), 0, 0) } > 0 {
        // SAFETY: the message is the one that was just read.
        unsafe { DispatchMessageW(&raw const message) };
    }

    // SAFETY: the call takes no pointers; from here on the window's
    // procedure finds nothing kept with the window.
    unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, 0) };
    // SAFETY: the window is this thread's own.
    unsafe { DestroyWindow(window) };
}

/// Makes the window that is never shown.
fn window() -> io::Result<HWND> {
    let class: Vec<u16> = CLASS.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = TITLE.encode_utf16().chain([0]).collect();
    // SAFETY: with no name, the module is the program itself.
    let module = unsafe { GetModuleHandleW(null()) };
    let registration = WNDCLASSEXW {
        cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap_or(0),
        lpfnWndProc: Some(procedure),
        hInstance: module,
        lpszClassName: class.as_ptr(),
        ..WNDCLASSEXW::default()
    };
    // SAFETY: `registration` is valid for the call, and the name it points
    // to outlives it.
    if unsafe { RegisterClassExW(&raw const registration) } == 0 {
        let error = io::Error::last_os_error();
        // A class stays registered when its window is gone, so an earlier
        // window of this program has left it there.
        let registered = i32::try_from(ERROR_CLASS_ALREADY_EXISTS).ok();
        if error.raw_os_error() != registered {
            return Err(error);
        }
    }
    // With no parent it is a top-level window, which is what is told that
    // the session ends. Without the style that shows it, it stays unseen.
    // SAFETY: the class is registered, and both texts end with a zero and
    // outlive the call.
    let window = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            module,
            null(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(window)
}

/// What is kept with a window, if anything is.
///
/// # Safety
///
/// `window` must be a window of this module's class, and this must be
/// called on the window's own thread, by its procedure. What is returned
/// must not be kept for longer than the procedure deals with one message.
unsafe fn listener<'a>(window: HWND) -> Option<&'a Listener> {
    // SAFETY: the call takes no pointers.
    let kept = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) };
    let listener = ptr::with_exposed_provenance::<Listener>(kept.cast_unsigned());
    // SAFETY: what is kept with a window of this class is null or the
    // pointer `listen` put there, to a `Listener` that nothing changes and
    // that is there until `listen` has taken the pointer away again. That
    // happens on the window's thread, after it has dealt with its last
    // message, so not while the caller is dealing with one.
    unsafe { listener.as_ref() }
}

/// The window's procedure.
unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        // Signing out and shutting down are never held up.
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION => {
            // With zero, the session does not end after all.
            if wparam != 0 {
                // SAFETY: Windows calls this for a window of this class,
                // on the window's thread, and what is found is used right
                // here.
                let listener = unsafe { listener(window) };
                if let Some(listener) = listener {
                    // Windows may end the program as soon as this returns.
                    let _ = listener.stopper.stop_and_wait(listener.patience);
                }
            }
            0
        }
        WM_CLOSE => {
            // Nobody ends the program for this, so nothing is waited for.
            // And the window stays: what Windows would do with the
            // message is to destroy it, and then nothing would hear the
            // session end.
            // SAFETY: as above.
            let listener = unsafe { listener(window) };
            if let Some(listener) = listener {
                listener.stopper.stop();
            }
            0
        }
        // SAFETY: the arguments are those Windows gave.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::Instant;

    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindow, SendMessageW};

    use super::super::{Ending, Inbox};
    use super::*;

    /// Sends the window a message as Windows does, and returns the answer
    /// once the window's thread has dealt with it.
    fn send(window: HWND, message: u32, wparam: WPARAM) -> LRESULT {
        // SAFETY: the call takes no pointers. A window that is gone makes
        // it fail, with an answer of zero.
        unsafe { SendMessageW(window, message, wparam, 0) }
    }

    fn exists(window: HWND) -> bool {
        // SAFETY: the call takes no pointers.
        unsafe { IsWindow(window) != 0 }
    }

    /// Something that listens for the end of the session on behalf of
    /// `inbox`, and its window. Serving is waited for as long as
    /// `patience`.
    fn listening(inbox: &Inbox, patience: Duration) -> (SessionEnd, HWND) {
        SessionEnd::start_with_window(inbox.remote(), patience).unwrap()
    }

    #[test]
    fn the_end_of_the_session_asks_for_a_stop() {
        let inbox = Inbox::new();
        // Nobody serves, so nothing ends, and there is no point in waiting
        // for it.
        let (_listening, window) = listening(&inbox, Duration::from_millis(10));
        let asked = || inbox.stop.load(Ordering::Relaxed);

        // Asked whether the session may end: it may, and being asked stops
        // nothing.
        assert_eq!(send(window, WM_QUERYENDSESSION, 0), 1);
        assert!(!asked());
        // Told that it does not end after all.
        assert_eq!(send(window, WM_ENDSESSION, 0), 0);
        assert!(!asked());
        // Told that it ends.
        assert_eq!(send(window, WM_ENDSESSION, 1), 0);
        assert!(asked());
    }

    #[test]
    fn the_end_of_the_session_waits_for_serving_to_end() {
        let inbox = Inbox::new();
        let (_listening, window) = listening(&inbox, Duration::from_secs(20));
        let (stop, ended) = (Arc::clone(&inbox.stop), Arc::clone(&inbox.ended));
        let has_ended = || *inbox.ended.ended.lock().unwrap();

        thread::scope(|scope| {
            // Something that serves: once it is asked to stop, it takes a
            // moment to put everything back, and then has ended.
            scope.spawn(move || {
                let ending = Ending(ended);
                let patience = Instant::now() + Duration::from_secs(20);
                while !stop.load(Ordering::Relaxed) && Instant::now() < patience {
                    thread::sleep(Duration::from_millis(1));
                }
                thread::sleep(Duration::from_millis(50));
                drop(ending);
            });

            assert!(!has_ended());
            assert_eq!(send(window, WM_ENDSESSION, 1), 0);
            // Windows has its answer, and may end the program: by now
            // everything is put back.
            assert!(has_ended());
        });
    }

    #[test]
    fn a_request_to_close_asks_for_a_stop_and_leaves_the_window() {
        let inbox = Inbox::new();
        let (_listening, window) = listening(&inbox, Duration::from_millis(10));

        assert_eq!(send(window, WM_CLOSE, 0), 0);
        assert!(inbox.stop.load(Ordering::Relaxed));
        // It still hears the session end.
        assert!(exists(window));
        assert_eq!(send(window, WM_QUERYENDSESSION, 0), 1);
    }

    #[test]
    fn the_window_goes_with_what_listens() {
        let inbox = Inbox::new();
        let (listening, window) = listening(&inbox, Duration::from_millis(10));
        assert!(exists(window));

        drop(listening);
        assert!(!exists(window));
        // And there can be another after it.
        let again = SessionEnd::start(inbox.remote(), Duration::from_millis(10));
        assert!(again.is_ok(), "{:?}", again.err());
    }
}
