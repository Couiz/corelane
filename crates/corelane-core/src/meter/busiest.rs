//! Which program takes the most, apart from the one the title is about.

use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

use super::Load;
use super::usage::file_name;
use crate::process::{Listed, ProcessKey};

/// How many looks back the time is counted from. With one a second, a
/// program that works in short bursts does not come and go.
const LOOKS: usize = 3;

/// The program that takes the most of the processor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Busy {
    /// Its name.
    pub name: String,
    /// What it takes of the whole processor, with every process of the same
    /// file name.
    pub load: Load,
}

struct Look {
    taken: Instant,
    times: BTreeMap<ProcessKey, u64>,
}

/// Compares the times of all processes over the last few looks.
#[derive(Default)]
pub struct Busiest(VecDeque<Look>);

impl Busiest {
    /// Finds the busiest program among the `listed` processes, leaving out
    /// those that `skip` names. The first look has nothing to compare with.
    ///
    /// `threads` is how many logical processors there are.
    pub fn look(
        &mut self,
        taken: Instant,
        threads: usize,
        listed: &[Listed],
        skip: impl Fn(&Listed) -> bool,
    ) -> Option<Busy> {
        let times = listed.iter().map(|p| (p.process, p.cpu_time)).collect();
        let busiest = self.0.front().and_then(|first| {
            let mut programs = BTreeMap::<&str, u64>::new();
            for process in listed.iter().filter(|process| !skip(process)) {
                // Every process is on the list, so one that was not there
                // then is new, and all of its time is from since.
                let then = first.times.get(&process.process).copied();
                let spent = process.cpu_time.saturating_sub(then.unwrap_or_default());
                let sum = programs.entry(&process.name).or_default();
                *sum = sum.saturating_add(spent);
            }
            let (name, busy) = programs.into_iter().max_by_key(|(_, busy)| *busy)?;
            let ticks = taken.checked_duration_since(first.taken)?.as_nanos() / 100;
            let threads = u64::try_from(threads).ok()?;
            let total = u64::try_from(ticks).ok()?.checked_mul(threads)?;
            Some(Busy {
                name: file_name(name),
                load: Load { busy, total },
            })
        });
        if self.0.len() == LOOKS {
            self.0.pop_front();
        }
        self.0.push_back(Look { taken, times });
        busiest
    }

    /// Whether there was one look and no more, so that the next one is the
    /// first to find something.
    pub fn is_new(&self) -> bool {
        self.0.len() == 1
    }

    /// Forgets everything: nobody looks.
    pub fn rest(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn process(pid: u32, name: &str, cpu_time: u64) -> Listed {
        Listed {
            process: ProcessKey { pid, created: 1 },
            name: name.into(),
            cpu_time,
        }
    }

    #[test]
    fn the_processes_of_a_program_count_together_and_the_title_not_at_all() {
        let start = Instant::now();
        let mut busiest = Busiest::default();
        let first = [
            process(4, "game.exe", 0),
            process(8, "browser.exe", 500),
            process(12, "browser.exe", 0),
            process(16, "backup.exe", 9_000_000),
        ];
        let game = |p: &Listed| p.process.pid == 4;
        assert_eq!(busiest.look(start, 2, &first, game), None);
        assert!(busiest.is_new());
        // One second of two threads is 20 million ticks.
        let second = [
            process(4, "game.exe", 10_000_000),
            process(8, "browser.exe", 1_000_500),
            process(12, "browser.exe", 500_000),
            process(16, "backup.exe", 9_100_000),
            // A new one.
            process(20, "browser.exe", 500_000),
        ];
        let later = start + Duration::from_secs(1);
        let found = busiest.look(later, 2, &second, game).unwrap();
        assert!(!busiest.is_new());
        assert_eq!(found.name, "browser");
        assert_eq!((found.load.busy, found.load.percent()), (2_000_000, 10));
        busiest.rest();
        assert_eq!(busiest.look(later, 2, &second, game), None);
    }

    #[test]
    fn a_short_burst_is_spread_over_three_looks() {
        let start = Instant::now();
        let mut busiest = Busiest::default();
        let mut look = |second: u32, time| {
            let taken = start + Duration::from_secs(second.into());
            let found = busiest.look(taken, 1, &[process(4, "a.exe", time)], |_| false);
            found.map(|busy| busy.load.percent())
        };
        let all = 9_000_000;
        assert_eq!(look(0, 0), None);
        assert_eq!(look(1, all), Some(90));
        assert_eq!(look(2, all), Some(45));
        assert_eq!(look(3, all), Some(30));
        assert_eq!(look(4, all), Some(0));
    }

    #[test]
    fn without_processes_or_time_there_is_nothing_to_say() {
        let start = Instant::now();
        let mut busiest = Busiest::default();
        assert_eq!(busiest.look(start, 2, &[], |_| false), None);
        assert_eq!(busiest.look(start, 2, &[], |_| false), None);
        let one = [process(4, "a.exe", 5)];
        let found = busiest.look(start, 2, &one, |_| false).unwrap();
        assert_eq!(found.load.percent(), 0);
    }
}
