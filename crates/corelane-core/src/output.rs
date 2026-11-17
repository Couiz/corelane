//! Writing lines for someone to read, without ever waiting for them to.

use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, channel, sync_channel};
use std::thread;
use std::time::Duration;

/// Most lines that wait to be written.
const WAITING_LINES: usize = 1024;

/// Lines on their way to a reader that may be slow, or stuck, or gone.
///
/// They are written on a thread of their own, so that whoever says them
/// never waits for the reader: the engine must go on placing programs, and
/// must hear a request to stop, whatever becomes of its output. When lines
/// pile up faster than they are read, the newest are left out and counted,
/// and the count is said once there is room again, or at the end.
pub struct Lines {
    waiting: SyncSender<String>,
    /// How many lines were left out and not owned up to yet. The writing
    /// thread looks at it once, when no more lines can come.
    left_out: Arc<AtomicUsize>,
    /// Closed by the writing thread when it has written all there was.
    written: Receiver<()>,
}

/// What is said in place of lines that were left out.
fn left_out_note(count: usize) -> String {
    format!("({count} lines were left out: the output was not being read)")
}

impl Lines {
    /// Lines that are written to `out`.
    ///
    /// # Errors
    ///
    /// Returns an error when the thread that writes them cannot be
    /// started.
    pub fn to(mut out: impl Write + Send + 'static) -> io::Result<Self> {
        let (waiting, lines) = sync_channel::<String>(WAITING_LINES);
        let (busy, written) = channel();
        let left_out = Arc::new(AtomicUsize::new(0));
        thread::Builder::new()
            .name("corelane-output".to_owned())
            .spawn({
                let left_out = Arc::clone(&left_out);
                move || {
                    let mut reading = true;
                    for line in lines {
                        // A reader that went away is no reason to go on.
                        if writeln!(out, "{line}").is_err() {
                            reading = false;
                            break;
                        }
                    }
                    // No more lines can come, so what is still left out
                    // would otherwise never be owned up to.
                    let count = left_out.load(Ordering::Relaxed);
                    if reading && count > 0 {
                        let _ = writeln!(out, "{}", left_out_note(count));
                    }
                    let _ = out.flush();
                    drop(busy);
                }
            })?;
        Ok(Self {
            waiting,
            left_out,
            written,
        })
    }

    /// Says a line, without waiting for anyone to read it.
    pub fn say(&mut self, line: String) {
        // Only this thread changes the count while lines can still be
        // said.
        let left_out = self.left_out.load(Ordering::Relaxed);
        if left_out > 0 {
            if self.waiting.try_send(left_out_note(left_out)).is_err() {
                self.left_out.store(left_out + 1, Ordering::Relaxed);
                return;
            }
            self.left_out.store(0, Ordering::Relaxed);
        }
        if self.waiting.try_send(line).is_err() {
            self.left_out.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Waits for what was said to be written, but no longer than
    /// `patience`. Returns whether it was.
    #[must_use]
    pub fn finish(self, patience: Duration) -> bool {
        drop(self.waiting);
        matches!(
            self.written.recv_timeout(patience),
            Err(RecvTimeoutError::Disconnected)
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::mpsc::Sender;

    use super::*;

    /// Somewhere to write to that can be looked at afterwards.
    #[derive(Clone, Default)]
    struct Page(Arc<Mutex<Vec<u8>>>);

    impl Page {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    impl Write for Page {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// A reader that takes nothing until it is let go.
    struct Stuck {
        page: Page,
        let_go: Receiver<()>,
        waiting: Option<Sender<()>>,
    }

    impl Write for Stuck {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            // Says that it is stuck, once, and then stays stuck until the
            // other end is dropped.
            drop(self.waiting.take());
            let _ = self.let_go.recv();
            self.page.write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn lines_are_written_in_the_order_they_were_said() {
        let page = Page::default();
        let mut lines = Lines::to(page.clone()).unwrap();
        for line in ["one", "two", "three"] {
            lines.say(line.to_owned());
        }
        assert!(lines.finish(Duration::from_secs(10)));
        assert_eq!(page.text(), "one\ntwo\nthree\n");
    }

    #[test]
    fn a_reader_that_is_stuck_keeps_nobody_waiting() {
        let page = Page::default();
        let (let_go, gate) = channel();
        let (waiting, stuck) = channel();
        let mut lines = Lines::to(Stuck {
            page: page.clone(),
            let_go: gate,
            waiting: Some(waiting),
        })
        .unwrap();
        lines.say("first".to_owned());
        // The writing thread has taken the first line and is stuck on it.
        assert!(stuck.recv().is_err());

        // Far more than can wait: saying them returns all the same.
        for number in 0..WAITING_LINES + 500 {
            lines.say(format!("line {number}"));
        }
        assert_eq!(lines.left_out.load(Ordering::Relaxed), 500);
        assert_eq!(page.text(), "");

        // Once it is read again, what was left out is owned up to.
        drop(let_go);
        while lines.left_out.load(Ordering::Relaxed) > 0 {
            lines.say("later".to_owned());
            thread::sleep(Duration::from_millis(1));
        }
        assert!(lines.finish(Duration::from_secs(10)));
        let text = page.text();
        assert!(text.starts_with("first\nline 0\n"), "{}", &text[..40]);
        assert!(text.contains(&format!("line {}\n", WAITING_LINES - 1)));
        assert!(!text.contains(&format!("line {WAITING_LINES}\n")));
        assert!(text.contains(" lines were left out: the output was not being read)\nlater\n"));
    }

    #[test]
    fn what_was_left_out_is_owned_up_to_at_the_end_if_not_before() {
        let page = Page::default();
        let (let_go, gate) = channel();
        let (waiting, stuck) = channel();
        let mut lines = Lines::to(Stuck {
            page: page.clone(),
            let_go: gate,
            waiting: Some(waiting),
        })
        .unwrap();
        lines.say("first".to_owned());
        assert!(stuck.recv().is_err());
        for number in 0..WAITING_LINES + 7 {
            lines.say(format!("line {number}"));
        }

        // Nothing more is said, and the reader comes back.
        drop(let_go);
        assert!(lines.finish(Duration::from_secs(10)));

        let last = format!(
            "line {}\n(7 lines were left out: the output was not being read)\n",
            WAITING_LINES - 1
        );
        assert!(page.text().ends_with(&last), "{}", page.text().len());
    }

    #[test]
    fn finishing_does_not_wait_for_a_reader_that_stays_stuck() {
        let (let_go, gate) = channel::<()>();
        let (waiting, stuck) = channel();
        let mut lines = Lines::to(Stuck {
            page: Page::default(),
            let_go: gate,
            waiting: Some(waiting),
        })
        .unwrap();
        lines.say("never read".to_owned());
        assert!(stuck.recv().is_err());

        assert!(!lines.finish(Duration::from_millis(50)));
        drop(let_go);
    }

    #[test]
    fn a_reader_that_went_away_is_no_trouble() {
        struct Gone;
        impl Write for Gone {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut lines = Lines::to(Gone).unwrap();
        for number in 0..WAITING_LINES * 2 {
            lines.say(format!("line {number}"));
        }
        assert!(lines.finish(Duration::from_secs(10)));
    }
}
