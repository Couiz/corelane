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
///
/// What a line that cannot be written means depends on where the lines go.
/// A terminal that refuses one is gone, and nothing more is written to it:
/// see [`Lines::to`]. A log that refuses one is still the log, and may take
/// the next: see [`Lines::to_log`].
pub struct Lines {
    waiting: SyncSender<String>,
    /// How many lines were left out and not owned up to yet. The writing
    /// thread looks at it once, when no more lines can come.
    left_out: Arc<AtomicUsize>,
    /// Closed by the writing thread when it has written all there was.
    written: Receiver<()>,
}

/// What is said in place of `count` lines that were left out, with the
/// reason.
fn note(count: usize, why: &str) -> String {
    if count == 1 {
        format!("(1 line was left out: {why})")
    } else {
        format!("({count} lines were left out: {why})")
    }
}

/// What is said in place of lines that were left out because they piled
/// up.
fn left_out_note(count: usize) -> String {
    note(count, "the output was not being read")
}

/// What is said in place of lines that a log did not take.
fn unwritten_note(count: usize) -> String {
    note(count, "the log could not be written")
}

/// What a line that could not be written says about the lines after it.
#[derive(Clone, Copy)]
enum Refusal {
    /// Nobody reads any more, so nothing more is written.
    Gone,
    /// That line is lost and the next may fare better.
    Passing,
}

/// Writes `line` and what ends it in one piece, so that a line is written
/// whole or, as far as that can be helped, not at all.
fn write_line(out: &mut impl Write, mut line: String) -> io::Result<()> {
    line.push('\n');
    out.write_all(line.as_bytes())
}

/// Writes the lines that wait, until no more can come, and then owns up
/// to those that were left out.
fn write_all_lines(
    mut out: impl Write,
    lines: Receiver<String>,
    left_out: &AtomicUsize,
    refusal: Refusal,
) {
    // Lines that could not be written and are not owned up to yet. Only a
    // log has any: for anything else the first one is the end.
    let mut unwritten = 0;
    let mut reading = true;
    for line in lines {
        if unwritten > 0 {
            if write_line(&mut out, unwritten_note(unwritten)).is_err() {
                // Still not: this line shares the lot of those before it.
                unwritten += 1;
                continue;
            }
            unwritten = 0;
        }
        if write_line(&mut out, line).is_err() {
            match refusal {
                // A reader that went away is no reason to go on.
                Refusal::Gone => {
                    reading = false;
                    break;
                }
                Refusal::Passing => unwritten += 1,
            }
        }
    }
    // No more lines can come, so what is still left out would otherwise
    // never be owned up to.
    if reading {
        if unwritten > 0 {
            let _ = write_line(&mut out, unwritten_note(unwritten));
        }
        let count = left_out.load(Ordering::Relaxed);
        if count > 0 {
            let _ = write_line(&mut out, left_out_note(count));
        }
    }
    let _ = out.flush();
}

impl Lines {
    /// Lines that are written to `out`, for as long as `out` takes them:
    /// after the first line it refuses, nothing more is written to it and
    /// it is let go of. This is for a terminal or a pipe, where a line
    /// that cannot be written means that the reader went away.
    ///
    /// # Errors
    ///
    /// Returns an error when the thread that writes them cannot be
    /// started.
    pub fn to(out: impl Write + Send + 'static) -> io::Result<Self> {
        Self::start(out, Refusal::Gone)
    }

    /// Lines that are written to a log, which is kept in hand until
    /// [`Lines::finish`], whatever becomes of the lines.
    ///
    /// A line the log does not take, because the disk is full for example,
    /// is left out and counted, and the count is said once the log takes
    /// lines again, or at the end. Whoever holds the log to keep others
    /// from it holds it for as long as there are lines to come.
    ///
    /// # Errors
    ///
    /// Returns an error when the thread that writes them cannot be
    /// started.
    pub fn to_log(log: impl Write + Send + 'static) -> io::Result<Self> {
        Self::start(log, Refusal::Passing)
    }

    fn start(out: impl Write + Send + 'static, refusal: Refusal) -> io::Result<Self> {
        let (waiting, lines) = sync_channel::<String>(WAITING_LINES);
        let (busy, written) = channel();
        let left_out = Arc::new(AtomicUsize::new(0));
        thread::Builder::new()
            .name("corelane-output".to_owned())
            .spawn({
                let left_out = Arc::clone(&left_out);
                move || {
                    write_all_lines(out, lines, &left_out, refusal);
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
    use std::sync::atomic::AtomicBool;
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

    /// Somewhere to write to that refuses some of what it is given, by
    /// the number of the attempt, and says when it is let go of.
    struct Refusing {
        page: Page,
        refused: std::ops::Range<usize>,
        attempts: usize,
        let_go: Arc<AtomicBool>,
    }

    impl Refusing {
        fn new(refused: std::ops::Range<usize>) -> (Self, Page, Arc<AtomicBool>) {
            let page = Page::default();
            let let_go = Arc::new(AtomicBool::new(false));
            let refusing = Self {
                page: page.clone(),
                refused,
                attempts: 0,
                let_go: Arc::clone(&let_go),
            };
            (refusing, page, let_go)
        }
    }

    impl Write for Refusing {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let attempt = self.attempts;
            self.attempts += 1;
            if self.refused.contains(&attempt) {
                return Err(io::ErrorKind::StorageFull.into());
            }
            self.page.write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Drop for Refusing {
        fn drop(&mut self) {
            self.let_go.store(true, Ordering::Relaxed);
        }
    }

    /// Waits until `page` ends with `end`, which shows that everything
    /// said so far was dealt with.
    fn wait_for(page: &Page, end: &str) {
        for _ in 0..10_000 {
            if page.text().ends_with(end) {
                return;
            }
            thread::sleep(Duration::from_millis(1));
        }
        panic!("never written: {end:?} after {:?}", page.text());
    }

    #[test]
    fn a_log_that_refuses_lines_is_kept_and_takes_the_next() {
        // The second, third and fourth attempts fail: the line "two", and
        // then the owning up to it in front of each of the next two.
        let (log, page, let_go) = Refusing::new(1..4);
        let mut lines = Lines::to_log(log).unwrap();
        for line in ["one", "two", "three", "four", "five", "six"] {
            lines.say(line.to_owned());
        }
        wait_for(&page, "six\n");

        // Three lines are gone and owned up to, and the log is still held:
        // whoever keeps others from it by holding it still does.
        assert_eq!(
            page.text(),
            "one\n(3 lines were left out: the log could not be written)\nfive\nsix\n"
        );
        assert!(!let_go.load(Ordering::Relaxed));

        // It is let go of when there is nothing more to come, and by the
        // time that is known.
        assert!(lines.finish(Duration::from_secs(10)));
        assert!(let_go.load(Ordering::Relaxed));
    }

    #[test]
    fn what_a_log_refused_is_owned_up_to_at_the_end_if_not_before() {
        let (log, page, _) = Refusing::new(1..2);
        let mut lines = Lines::to_log(log).unwrap();
        lines.say("one".to_owned());
        lines.say("two".to_owned());
        assert!(lines.finish(Duration::from_secs(10)));
        assert_eq!(
            page.text(),
            "one\n(1 line was left out: the log could not be written)\n"
        );
    }

    #[test]
    fn a_reader_that_refuses_a_line_is_written_to_no_more() {
        // Not a log: the first refusal is taken for the reader going away,
        // though this one would take the lines after it.
        let (reader, page, let_go) = Refusing::new(1..2);
        let mut lines = Lines::to(reader).unwrap();
        for line in ["one", "two", "three"] {
            lines.say(line.to_owned());
        }
        assert!(lines.finish(Duration::from_secs(10)));
        assert_eq!(page.text(), "one\n");
        assert!(let_go.load(Ordering::Relaxed));
    }
}
