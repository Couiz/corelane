//! Learning that a process started or exited, when it happens.
//!
//! Windows reports both through its event tracing: the kernel's process
//! provider writes an event for every start and every exit. Listening to it
//! costs nothing while nothing happens, which looking at the list of
//! processes over and over would not.
//!
//! The events of that provider are decoded here, where no operating system
//! is needed; the session that receives them is in `windows`.

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{WatchError, Watcher};

use crate::process::ProcessKey;

/// Something that happened to a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessEvent {
    /// A process started.
    Started {
        /// The new process.
        process: Subject,
        /// The id of the process that started it. Like every bare id, it
        /// may have passed to another process since. `None` when the event
        /// came in a layout this build does not know, or was too short to
        /// hold it.
        parent: Option<u32>,
    },
    /// A process exited.
    Exited {
        /// The process that is gone.
        process: Subject,
    },
}

/// The process an event is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subject {
    /// The process id.
    pub pid: u32,
    /// When the process was created, as in [`ProcessKey::created`]. `None`
    /// when the event came in a layout this build does not know, or was too
    /// short to hold it; the id is still right, but it does not say which
    /// process that has had the id.
    pub created: Option<u64>,
}

impl Subject {
    /// The process, when the event said enough to tell it from every other
    /// process that has had the id.
    #[must_use]
    pub fn key(self) -> Option<ProcessKey> {
        self.created.map(|created| ProcessKey {
            pid: self.pid,
            created,
        })
    }
}

/// Event id of `ProcessStart` in the Microsoft-Windows-Kernel-Process
/// provider.
const STARTED: u16 = 1;
/// Event id of `ProcessStop`.
const EXITED: u16 = 2;

/// Where the creation time sits in an event's data.
///
/// Every version of both events begins with the process id. The creation
/// time came right after it until a sequence number was put in between,
/// from version 3 of the start event and version 2 of the exit event.
fn created_offset(id: u16, version: u8) -> Option<usize> {
    match (id, version) {
        (STARTED, 0..=2) | (EXITED, 0..=1) => Some(4),
        (STARTED, 3..=4) | (EXITED, 2) => Some(12),
        _ => None,
    }
}

/// The bytes of a field of `N` bytes at `offset`, if the data is that long.
fn field<const N: usize>(data: &[u8], offset: usize) -> Option<[u8; N]> {
    data.get(offset..offset.checked_add(N)?)?.try_into().ok()
}

/// Reads an event of the kernel's process provider from its id, version and
/// data. Events other than a start or an exit, and data too short to hold a
/// process id, give `None`.
pub(crate) fn decode(id: u16, version: u8, data: &[u8]) -> Option<ProcessEvent> {
    let pid = u32::from_le_bytes(field(data, 0)?);
    let created_at = created_offset(id, version);
    let created = created_at
        .and_then(|at| field(data, at))
        .map(u64::from_le_bytes);
    let process = Subject { pid, created };
    match id {
        // The parent's id follows the creation time of a start event.
        STARTED => Some(ProcessEvent::Started {
            process,
            parent: created_at
                .and_then(|at| field(data, at + 8))
                .map(u32::from_le_bytes),
        }),
        EXITED => Some(ProcessEvent::Exited { process }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PID: u32 = 0x1234;
    const PARENT: u32 = 0x0BB8;
    const CREATED: u64 = 0x01DC_5A00_1122_3344;

    /// The start of a start event's data: the process id, a sequence number
    /// in the layouts that have one, the creation time, the parent's id,
    /// and something after. An exit event has other fields where the parent
    /// is, which a reader of exit events never looks at.
    fn data(with_sequence: bool) -> Vec<u8> {
        let mut data = PID.to_le_bytes().to_vec();
        if with_sequence {
            data.extend(0xAAAA_BBBB_CCCC_DDDDu64.to_le_bytes());
        }
        data.extend(CREATED.to_le_bytes());
        data.extend(PARENT.to_le_bytes());
        data.extend([0x77; 20]);
        data
    }

    fn subject(created: Option<u64>) -> Subject {
        Subject { pid: PID, created }
    }

    fn started(created: Option<u64>, parent: Option<u32>) -> ProcessEvent {
        ProcessEvent::Started {
            process: subject(created),
            parent,
        }
    }

    fn exited(created: Option<u64>) -> ProcessEvent {
        ProcessEvent::Exited {
            process: subject(created),
        }
    }

    #[test]
    fn every_known_version_of_the_start_event_is_read() {
        for version in 0..=2 {
            assert_eq!(
                decode(STARTED, version, &data(false)),
                Some(started(Some(CREATED), Some(PARENT))),
                "version {version}"
            );
        }
        for version in 3..=4 {
            assert_eq!(
                decode(STARTED, version, &data(true)),
                Some(started(Some(CREATED), Some(PARENT))),
                "version {version}"
            );
        }
    }

    #[test]
    fn every_known_version_of_the_exit_event_is_read() {
        for version in 0..=1 {
            assert_eq!(
                decode(EXITED, version, &data(false)),
                Some(exited(Some(CREATED))),
                "version {version}"
            );
        }
        assert_eq!(decode(EXITED, 2, &data(true)), Some(exited(Some(CREATED))));
    }

    #[test]
    fn a_layout_from_the_future_still_gives_the_process_id() {
        assert_eq!(decode(STARTED, 5, &data(true)), Some(started(None, None)));
        assert_eq!(decode(EXITED, 3, &data(true)), Some(exited(None)));
    }

    #[test]
    fn other_events_of_the_provider_are_ignored() {
        for id in [0, 3, 4, 5, 6, 15, u16::MAX] {
            assert_eq!(decode(id, 0, &data(false)), None, "event {id}");
        }
    }

    #[test]
    fn data_cut_short_gives_what_it_still_holds() {
        // Every layout, cut at every length: the id needs four bytes, the
        // creation time eight more after whatever precedes it, and the
        // parent of a start event four after that.
        for (id, version, with_sequence) in [
            (STARTED, 0, false),
            (STARTED, 1, false),
            (STARTED, 2, false),
            (STARTED, 3, true),
            (STARTED, 4, true),
            (EXITED, 0, false),
            (EXITED, 1, false),
            (EXITED, 2, true),
        ] {
            let full = data(with_sequence);
            let created_at = if with_sequence { 12 } else { 4 };
            for length in 0..=full.len() {
                let created = (length >= created_at + 8).then_some(CREATED);
                let parent = (length >= created_at + 12).then_some(PARENT);
                let expected = match (length >= 4, id) {
                    (false, _) => None,
                    (true, STARTED) => Some(started(created, parent)),
                    (true, _) => Some(exited(created)),
                };
                assert_eq!(
                    decode(id, version, &full[..length]),
                    expected,
                    "event {id} version {version}, {length} bytes"
                );
            }
        }
    }

    #[test]
    fn a_subject_is_a_process_only_with_its_creation_time() {
        assert_eq!(
            subject(Some(CREATED)).key(),
            Some(ProcessKey {
                pid: PID,
                created: CREATED
            })
        );
        assert_eq!(subject(None).key(), None);
    }
}
