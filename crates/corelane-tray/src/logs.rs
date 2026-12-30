//! What the window LOGS of the core map tells: what went wrong since
//! corelane was started, and when the configuration was read. All of it is
//! in the log file too, among everything else corelane did.

use std::collections::VecDeque;

use corelane_core::text;

/// How many are kept. The map has room for the last few.
const MOST: usize = 20;
/// The length of the date in front of a time, with the space after it.
const DATE: usize = 11;

/// One thing that happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// When, as [`corelane_core::logfile::stamp`] says it.
    at: String,
    /// What, on one line.
    pub text: String,
    /// Whether something went wrong.
    pub trouble: bool,
}

impl Entry {
    /// When it was, for somebody who looks `now`: the time, or the day and the
    /// time without the seconds if it was on another day.
    pub fn when(&self, now: &str) -> &str {
        let (day, time) = self.at.split_at_checked(DATE).unwrap_or(("", &self.at));
        if now.starts_with(day) {
            time
        } else {
            // Without the year, `12-30 23:47`.
            self.at.get(5..16).unwrap_or(&self.at)
        }
    }
}

/// What happened, and whether somebody has to look.
#[derive(Clone, Debug, Default)]
pub struct Logs {
    entries: VecDeque<Entry>,
    /// Something went wrong since the window was last seen.
    unseen: bool,
}

impl Logs {
    /// Adds what happened `at` a time. The same again only changes the time.
    pub fn add(&mut self, at: String, what: &str, trouble: bool) {
        self.unseen |= trouble;
        let mut lines = what.lines().filter(|line| !line.trim().is_empty());
        let mut text = text::plain(lines.next().unwrap_or_default().trim());
        if let Some(first) = text.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        if let Some(last) = self.entries.back_mut()
            && (&last.text, last.trouble) == (&text, trouble)
        {
            last.at = at;
            return;
        }
        if self.entries.len() == MOST {
            self.entries.pop_front();
        }
        self.entries.push_back(Entry { at, text, trouble });
    }

    /// The newest first.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().rev()
    }

    /// Whether something went wrong that nobody has seen here.
    pub fn unseen(&self) -> bool {
        self.unseen
    }

    /// Somebody looks.
    pub fn see(&mut self) {
        self.unseen = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(time: &str) -> String {
        format!("2026-12-30 {time}")
    }

    #[test]
    fn the_newest_comes_first_and_the_same_again_is_not_told_twice() {
        let mut logs = Logs::default();
        logs.add(at("10:00:00"), "corelane is running", false);
        assert!(!logs.unseen());
        logs.add(at("10:00:05"), "line 3: wrong\nand more", true);
        logs.add(at("10:00:09"), "line 3: wrong", true);
        let told: Vec<_> = logs.entries().map(|e| (e.at.as_str(), &*e.text)).collect();
        let wanted = [
            ("2026-12-30 10:00:09", "Line 3: wrong"),
            ("2026-12-30 10:00:00", "Corelane is running"),
        ];
        assert_eq!(told, wanted);
        assert!(logs.unseen());
        logs.see();
        assert!(!logs.unseen());
        // Wrong once more after it was seen.
        logs.add(at("10:01:00"), "line 3: wrong", true);
        assert!(logs.unseen());
        for i in 0..50 {
            logs.add(at("11:00:00"), &format!("{i}"), false);
        }
        assert_eq!(logs.entries().count(), MOST);
        assert_eq!(logs.entries().next().unwrap().text, "49");
    }

    #[test]
    fn the_day_is_told_only_if_it_was_another() {
        let mut logs = Logs::default();
        logs.add(at("23:47:05"), "a\u{1b}[2J", true);
        let entry = logs.entries().next().unwrap();
        assert_eq!(entry.text, "A\u{fffd}[2J");
        assert_eq!(entry.when("2026-12-30 23:59:59"), "23:47:05");
        assert_eq!(entry.when("2026-12-31 00:00:01"), "12-30 23:47");
    }
}
