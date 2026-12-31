//! What can be chosen in the demo.

use corelane_core::topology::{CpuSetId, L3Cache, LogicalProcessor, Topology};

/// Cores of one kind that follow each other.
struct Run {
    cores: u8,
    /// Logical processors of each.
    threads: u8,
    /// Whether they are the fast ones of a hybrid processor.
    fast: bool,
    /// The number of their L3 cache and its size in MiB.
    l3: (u16, u32),
}

const fn cores(cores: u8, threads: u8, l3: (u16, u32)) -> Run {
    Run {
        cores,
        threads,
        fast: false,
        l3,
    }
}

/// A processor somebody could have. All but the first were put together from
/// what is known of them, numbered the way Windows does it there.
pub(super) struct Processor {
    pub(super) label: &'static str,
    runs: &'static [Run],
}

pub(super) const PROCESSORS: &[Processor] = &[
    Processor {
        label: "Ryzen 9 9950X3D: 8 with V-Cache + 8, SMT",
        runs: &[cores(8, 2, (0, 96)), cores(8, 2, (1, 32))],
    },
    Processor {
        label: "The same with SMT off",
        runs: &[cores(8, 1, (0, 96)), cores(8, 1, (1, 32))],
    },
    Processor {
        label: "Ryzen 9 9900X3D: 6 with V-Cache + 6, SMT",
        runs: &[cores(6, 2, (0, 96)), cores(6, 2, (1, 32))],
    },
    Processor {
        label: "Core i9-14900K: 8 P with HT + 16 E",
        runs: &[
            Run {
                fast: true,
                ..cores(8, 2, (0, 36))
            },
            cores(16, 1, (0, 36)),
        ],
    },
    Processor {
        label: "Core Ultra 9 285K: 8 P + 16 E, no HT",
        runs: &[
            Run {
                fast: true,
                ..cores(8, 1, (0, 36))
            },
            cores(16, 1, (0, 36)),
        ],
    },
    Processor {
        label: "Core i5-1235U: 2 P with HT + 8 E",
        runs: &[
            Run {
                fast: true,
                ..cores(2, 2, (0, 12))
            },
            cores(8, 1, (0, 12)),
        ],
    },
    Processor {
        label: "Ryzen 7 9800X3D: 8 alike, SMT",
        runs: &[cores(8, 2, (0, 96))],
    },
    Processor {
        label: "Ryzen 5 9600X: 6 alike, SMT",
        runs: &[cores(6, 2, (0, 32))],
    },
    Processor {
        label: "Core i5-9600K: 6 alike, no HT",
        runs: &[cores(6, 1, (0, 9))],
    },
    Processor {
        label: "Ryzen 9 9950X: 16 alike, SMT",
        runs: &[cores(8, 2, (0, 32)), cores(8, 2, (1, 32))],
    },
    Processor {
        label: "Threadripper 7970X: 32 alike, SMT",
        runs: &[
            cores(8, 2, (0, 32)),
            cores(8, 2, (1, 32)),
            cores(8, 2, (2, 32)),
            cores(8, 2, (3, 32)),
        ],
    },
    Processor {
        label: "64 alike, SMT off",
        runs: &[cores(32, 1, (0, 128)), cores(32, 1, (1, 128))],
    },
    Processor {
        label: "64 alike, SMT: more than can be measured",
        runs: &[cores(64, 2, (0, 256))],
    },
];

impl Processor {
    /// What Windows would say of it.
    pub(super) fn topology(&self) -> Topology {
        let mut all: Vec<LogicalProcessor> = Vec::new();
        for run in self.runs {
            for _ in 0..run.cores {
                // A core goes by its first logical processor.
                let first = all.len();
                for at in first..first + usize::from(run.threads) {
                    let number = u16::try_from(at).unwrap_or_default();
                    let core = u16::try_from(first).unwrap_or_default();
                    // Windows puts 64 of them in a group.
                    let within = |number: u16| u8::try_from(number % 64).unwrap_or_default();
                    all.push(LogicalProcessor {
                        id: CpuSetId(256 + u32::from(number)),
                        group: number / 64,
                        index: within(number),
                        core: within(core),
                        efficiency_class: run.fast.into(),
                        l3: Some(L3Cache {
                            // No cache is in two groups.
                            domain: run.l3.0 + 100 * (number / 64),
                            size_kib: run.l3.1 * 1024,
                        }),
                    });
                }
            }
        }
        Topology::new(self.label, all).expect("the processors of the demo are possible")
    }
}

/// What goes on there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Main,
    MainForHours,
    TwoMain,
    MainLongName,
    MainCyrillic,
    MainAndMuchElse,
    MainOnLower,
    MainOnParts,
    /// A program of the background may use the cores of the main one.
    Intruder,
    /// Three of them, two of which cannot be placed.
    Intruders,
    /// The main program is on the other cores too.
    Astray,
    OthersParked,
    MainNotHeld,
    AppsUnknown,
    Front,
    FrontHeld,
    FrontLongName,
    FrontPolish,
    FrontJapanese,
    FrontFileOnly,
    Nothing,
    NothingParked,
    Paused,
    Starting,
    NoConfig,
    BadConfig,
    /// What tells of new processes has ended.
    Ended,
}

pub(super) const STATES: &[(State, &str)] = &[
    (State::Main, "Main program on its cores"),
    (State::MainForHours, "Main program, running for hours"),
    (State::TwoMain, "Two main programs"),
    (State::MainLongName, "Main program with a long name"),
    (State::MainCyrillic, "Main program with Cyrillic letters"),
    (State::MainAndMuchElse, "Main program, others busy too"),
    (State::MainOnLower, "Main program on Freq or E cores"),
    (State::MainOnParts, "Main program on some cores of each"),
    (State::Intruder, "Alert: another on its cores, repair works"),
    (State::Intruders, "Alert: three others, repair fails"),
    (State::Astray, "Alert: it is on the other cores too"),
    (State::OthersParked, "Alert: the other cores are parked"),
    (State::MainNotHeld, "Main program not held to its cores"),
    (
        State::AppsUnknown,
        "Background program that does not answer",
    ),
    (State::Front, "Program in focus"),
    (State::FrontHeld, "Program in focus, held to some cores"),
    (State::FrontLongName, "Program in focus with a long name"),
    (State::FrontPolish, "Program in focus with Polish letters"),
    (
        State::FrontJapanese,
        "Program in focus with Japanese letters",
    ),
    (State::FrontFileOnly, "Program in focus with only a file"),
    (State::Nothing, "No program at all"),
    (State::NothingParked, "No program, some cores parked"),
    (State::Paused, "Paused"),
    (State::Starting, "Starting"),
    (State::NoConfig, "Stopped: no configuration yet"),
    (State::BadConfig, "Stopped: mistakes in the configuration"),
    (State::Ended, "Stopped: something ended it"),
];

impl State {
    /// Whether it is about two groups of cores.
    pub(super) fn compares(self) -> bool {
        matches!(
            self,
            Self::MainOnLower
                | Self::Intruder
                | Self::Intruders
                | Self::Astray
                | Self::OthersParked
                | Self::MainNotHeld
                | Self::AppsUnknown
        )
    }
}

/// How much there is to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Work {
    Changing,
    Hardly,
    Little,
    Much,
    Full,
}

pub(super) const WORK: &[(Work, &str)] = &[
    (Work::Changing, "Up and down"),
    (Work::Hardly, "Hardly any"),
    (Work::Little, "Low"),
    (Work::Much, "High"),
    (Work::Full, "All cores full"),
];

/// What LOGS tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Told {
    Nothing,
    One,
    /// The lamp of the key is on, and the window closed.
    Unseen,
    Few,
    Many,
    Long,
    Coming,
}

pub(super) const TOLD: &[(Told, &str)] = &[
    (Told::Nothing, "Empty"),
    (Told::One, "One plain entry"),
    (Told::Unseen, "A problem nobody has seen (lamp)"),
    (Told::Few, "Problems and plain entries"),
    (Told::Many, "More than there is room for"),
    (Told::Long, "Long ones"),
    (Told::Coming, "A new one every few seconds"),
];

/// Entries as the app makes them, how many minutes ago, and whether something
/// went wrong. The oldest first.
pub(super) const ENTRIES: &[(u32, &str, bool)] = &[
    (190, "corelane is running", false),
    (
        174,
        "the hotkey Ctrl+Alt+P could not be had; another program may have it",
        true,
    ),
    (151, "the configuration was read again", false),
    (
        120,
        "settings of a program could not be put back; the log says which",
        true,
    ),
    (97, "the configuration was read again", false),
    (
        96,
        "could not find the busiest program: Windows error 1450",
        true,
    ),
    (58, "the configuration was read again", false),
    (41, "Not confirmed: corelane did not answer", true),
    (33, "the configuration was read again", false),
    (
        12,
        "Not confirmed: Windows denied access to the process",
        true,
    ),
    (5, "the configuration was read again", false),
    (1, "could not measure core load: Windows error 1450", true),
];

pub(super) const LONG_ENTRIES: &[(u32, &str, bool)] = &[
    (
        44,
        "error: what an earlier corelane may have left changed could not be seen to: the session \
         that reports process starts and exits has ended; something else stopped it",
        true,
    ),
    (
        18,
        "whether the configuration was saved cannot be told: \
         \\\\server\\settings\\a-folder-with-a-very-long-name-and-no-space-in-it\\config.toml: \
         the network path was not found",
        true,
    ),
    (
        2,
        "settings that could not be put back and stay on record: 3. Start corelane again, or run \
         `corelane reset`, to try again.",
        true,
    ),
];
