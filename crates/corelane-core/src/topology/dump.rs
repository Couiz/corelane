//! Text dump of a [`Topology`].
//!
//! `corelane topology --dump` prints this format so that owners of processors
//! the project has no access to can contribute their layout as a test
//! fixture. It holds nothing but the processor name and its layout.
//!
//! ```text
//! corelane-topology 1
//! name AMD Ryzen 9 9950X3D 16-Core Processor
//! # cpu <cpu-set-id> <group> <index> <core> <efficiency-class> <l3-domain> <l3-kib>
//! cpu 256 0 0 0 0 0 98304
//! cpu 257 0 1 0 0 0 98304
//! ```
//!
//! Blank lines and lines starting with `#` are ignored. A processor without
//! an L3 cache has `-` in both L3 columns.

use std::fmt::{self, Write as _};
use std::str::FromStr;

use super::{CpuSetId, L3Cache, LogicalProcessor, MAX_PROCESSORS, Topology, TopologyError};

const HEADER: &str = "corelane-topology";
const VERSION: &str = "1";
const NO_L3: &str = "-";

/// Number of fields on a `cpu` line.
const CPU_FIELDS: usize = 7;

/// Longest dump that is read, in bytes. A dump of the largest machine
/// Windows supports is about a fifth of this.
const MAX_DUMP_BYTES: usize = 1024 * 1024;

/// Why a text dump could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpError {
    /// One-based number of the offending line, or zero when the problem is
    /// with the dump as a whole.
    pub line: usize,
    /// What is wrong.
    pub kind: DumpErrorKind,
}

/// The ways a text dump can be wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DumpErrorKind {
    /// The text is longer than a dump can be; holds its length in bytes.
    TooLarge(usize),
    /// The first meaningful line is not the `corelane-topology` header.
    MissingHeader,
    /// The dump was written in a format version this build cannot read.
    UnsupportedVersion(String),
    /// The line starts with a word that has no meaning here.
    UnknownLine(String),
    /// There is more than one `name` line.
    DuplicateName,
    /// A `cpu` line does not have exactly seven fields after the keyword.
    WrongFieldCount(usize),
    /// A field of a `cpu` line is not a number in range.
    InvalidNumber {
        /// Name of the field.
        field: &'static str,
        /// The text that was found.
        value: String,
    },
    /// Only one of the two L3 columns is `-`.
    HalfMissingL3,
    /// The processors do not form a valid topology.
    Invalid(TopologyError),
}

impl fmt::Display for DumpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line > 0 {
            write!(f, "line {}: ", self.line)?;
        }
        match &self.kind {
            DumpErrorKind::TooLarge(len) => write!(
                f,
                "{len} bytes is more than a dump can be ({MAX_DUMP_BYTES} bytes)"
            ),
            DumpErrorKind::MissingHeader => {
                write!(f, "expected the header '{HEADER} {VERSION}'")
            }
            DumpErrorKind::UnsupportedVersion(version) => write!(
                f,
                "format version '{version}' is not supported (this build reads version {VERSION})"
            ),
            DumpErrorKind::UnknownLine(word) => write!(f, "unknown line type '{word}'"),
            DumpErrorKind::DuplicateName => f.write_str("the name is given twice"),
            DumpErrorKind::WrongFieldCount(count) => {
                write!(f, "a cpu line has 7 fields, found {count}")
            }
            DumpErrorKind::InvalidNumber { field, value } => {
                write!(f, "'{value}' is not a valid {field}")
            }
            DumpErrorKind::HalfMissingL3 => {
                write!(f, "either both L3 columns are '{NO_L3}' or neither is")
            }
            DumpErrorKind::Invalid(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for DumpError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.kind {
            DumpErrorKind::Invalid(error) => Some(error),
            _ => None,
        }
    }
}

impl Topology {
    /// Writes this topology as a text dump that [`Topology::from_dump`] reads
    /// back unchanged.
    #[must_use]
    pub fn to_dump(&self) -> String {
        let mut out = format!("{HEADER} {VERSION}\n");
        // `Topology::new` keeps the name to a single line, so it cannot
        // start a line of its own here.
        let _ = writeln!(out, "name {}", self.name());
        out.push_str(
            "# cpu <cpu-set-id> <group> <index> <core> <efficiency-class> <l3-domain> <l3-kib>\n",
        );
        for p in self.processors() {
            let _ = write!(
                out,
                "cpu {} {} {} {} {}",
                p.id, p.group, p.index, p.core, p.efficiency_class
            );
            let _ = match p.l3 {
                Some(l3) => writeln!(out, " {} {}", l3.domain, l3.size_kib),
                None => writeln!(out, " {NO_L3} {NO_L3}"),
            };
        }
        out
    }

    /// Reads a topology from a text dump.
    ///
    /// Dumps come from other people, so the text is treated as untrusted: it
    /// may be at most 1 MiB long and describe at most 4096 processors, and
    /// reading stops at the first line that breaks either limit or the
    /// format. A UTF-8 byte-order mark at the start is ignored.
    ///
    /// # Errors
    ///
    /// Returns a [`DumpError`] naming the offending line when the text is not
    /// a dump this build understands, or does not describe a valid topology.
    pub fn from_dump(text: &str) -> Result<Self, DumpError> {
        if text.len() > MAX_DUMP_BYTES {
            return Err(DumpError {
                line: 0,
                kind: DumpErrorKind::TooLarge(text.len()),
            });
        }
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut lines = text
            .lines()
            .enumerate()
            .map(|(index, line)| (index + 1, line.trim()))
            .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'));

        let fail = |line, kind| DumpError { line, kind };

        let (number, header) = lines
            .next()
            .ok_or_else(|| fail(0, DumpErrorKind::MissingHeader))?;
        let mut words = header.split_whitespace();
        if words.next() != Some(HEADER) {
            return Err(fail(number, DumpErrorKind::MissingHeader));
        }
        match (words.next(), words.next()) {
            (Some(VERSION), None) => {}
            (version, _) => {
                let version = version.unwrap_or_default().to_owned();
                return Err(fail(number, DumpErrorKind::UnsupportedVersion(version)));
            }
        }

        let mut name = None;
        let mut processors = Vec::new();
        for (number, line) in lines {
            let (keyword, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            match keyword {
                "name" => {
                    if name.replace(rest.trim()).is_some() {
                        return Err(fail(number, DumpErrorKind::DuplicateName));
                    }
                }
                "cpu" => {
                    // Refuse the surplus processor here instead of letting
                    // `Topology::new` count them after they are all stored.
                    if processors.len() == MAX_PROCESSORS {
                        let error = TopologyError::TooManyProcessors(MAX_PROCESSORS + 1);
                        return Err(fail(number, DumpErrorKind::Invalid(error)));
                    }
                    processors.push(parse_cpu(rest).map_err(|kind| fail(number, kind))?);
                }
                other => {
                    return Err(fail(number, DumpErrorKind::UnknownLine(other.to_owned())));
                }
            }
        }

        Topology::new(name.unwrap_or_default(), processors)
            .map_err(|error| fail(0, DumpErrorKind::Invalid(error)))
    }
}

/// Parses the fields of a `cpu` line.
fn parse_cpu(fields: &str) -> Result<LogicalProcessor, DumpErrorKind> {
    // The fields are taken one by one rather than collected, so that a line
    // with a huge number of them costs no memory.
    let mut words = fields.split_whitespace();
    let mut taken = [""; CPU_FIELDS];
    for (count, slot) in taken.iter_mut().enumerate() {
        *slot = words.next().ok_or(DumpErrorKind::WrongFieldCount(count))?;
    }
    let surplus = words.count();
    if surplus > 0 {
        return Err(DumpErrorKind::WrongFieldCount(CPU_FIELDS + surplus));
    }
    let [id, group, index, core, class, domain, size] = taken;

    let l3 = match (domain == NO_L3, size == NO_L3) {
        (true, true) => None,
        (false, false) => Some(L3Cache {
            domain: number("L3 domain", domain)?,
            size_kib: number("L3 size", size)?,
        }),
        _ => return Err(DumpErrorKind::HalfMissingL3),
    };
    Ok(LogicalProcessor {
        id: CpuSetId(number("CPU Set identifier", id)?),
        group: number("processor group", group)?,
        index: number("processor index", index)?,
        core: number("core index", core)?,
        efficiency_class: number("efficiency class", class)?,
        l3,
    })
}

/// Parses an unsigned decimal number, rejecting signs so that every value has
/// one spelling.
fn number<T: FromStr>(field: &'static str, value: &str) -> Result<T, DumpErrorKind> {
    let invalid = || DumpErrorKind::InvalidNumber {
        field,
        value: value.to_owned(),
    };
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    value.parse().map_err(|_| invalid())
}

#[cfg(test)]
mod tests {
    use super::super::testing;
    use super::*;

    fn error(text: &str) -> DumpError {
        Topology::from_dump(text).unwrap_err()
    }

    #[test]
    fn round_trips_every_test_topology() {
        for topology in testing::all() {
            let dump = topology.to_dump();
            assert_eq!(Topology::from_dump(&dump).as_ref(), Ok(&topology), "{dump}");
        }
    }

    #[test]
    fn captured_dumps_match_their_models() {
        // The synthetic 9950X3D used across the tests must be what a real one
        // reports; this dump was captured from hardware.
        let captured = Topology::from_dump(testing::CAPTURED_RYZEN_9950X3D).unwrap();
        assert_eq!(captured, testing::ryzen_9950x3d());
    }

    #[test]
    fn ignores_comments_blank_lines_and_surrounding_whitespace() {
        let text = "\n# leading comment\n  corelane-topology 1  \n\n\
                    name   Example   CPU  \n# a comment\n\
                    \tcpu 5 0 0 0 0 - -\r\n";
        let topology = Topology::from_dump(text).unwrap();
        assert_eq!(topology.name(), "Example CPU");
        assert_eq!(topology.processors().len(), 1);
        assert_eq!(topology.processors()[0].id, CpuSetId(5));
        assert_eq!(topology.processors()[0].l3, None);
    }

    #[test]
    fn name_is_optional() {
        let topology = Topology::from_dump("corelane-topology 1\ncpu 5 0 0 0 0 - -\n").unwrap();
        assert_eq!(topology.name(), "");
    }

    #[test]
    fn control_characters_in_a_name_cannot_forge_lines() {
        let processors = testing::ryzen_9800x3d().processors().to_vec();
        let topology = Topology::new("Evil\ncpu 999 0 63 63 0 - -", processors).unwrap();
        assert_eq!(topology.name(), "Evil cpu 999 0 63 63 0 - -");
        assert_eq!(Topology::from_dump(&topology.to_dump()), Ok(topology));
    }

    #[test]
    fn round_trips_awkward_names() {
        let processors = testing::ryzen_9800x3d().processors().to_vec();
        for name in [
            "",
            "A\tB",
            "  spaced   out  ",
            "# not a comment",
            "name",
            "é–ü",
        ] {
            let topology = Topology::new(name, processors.clone()).unwrap();
            let dump = topology.to_dump();
            assert_eq!(Topology::from_dump(&dump), Ok(topology), "{dump}");
        }
    }

    #[test]
    fn ignores_a_byte_order_mark() {
        let topology = Topology::from_dump("\u{feff}corelane-topology 1\ncpu 5 0 0 0 0 - -\n");
        assert_eq!(topology.map(|t| t.processors().len()), Ok(1));
    }

    #[test]
    fn rejects_text_longer_than_a_dump_can_be() {
        let text = "#".repeat(MAX_DUMP_BYTES + 1);
        assert_eq!(
            error(&text),
            DumpError {
                line: 0,
                kind: DumpErrorKind::TooLarge(MAX_DUMP_BYTES + 1)
            }
        );
    }

    #[test]
    fn stops_at_the_first_processor_beyond_the_limit() {
        // One more processor than is allowed, followed by a line that would
        // be reported instead if reading carried on.
        let mut text = String::from("corelane-topology 1\n");
        for n in 0..=MAX_PROCESSORS {
            let _ = writeln!(text, "cpu {n} {} {} {} 0 - -", n / 64, n % 64, n % 64);
        }
        text.push_str("bogus\n");
        assert_eq!(
            error(&text),
            DumpError {
                line: MAX_PROCESSORS + 2,
                kind: DumpErrorKind::Invalid(TopologyError::TooManyProcessors(MAX_PROCESSORS + 1))
            }
        );
    }

    #[test]
    fn accepts_as_many_processors_as_windows_supports() {
        let mut text = String::from("corelane-topology 1\n");
        for n in 0..MAX_PROCESSORS {
            let _ = writeln!(text, "cpu {n} {} {} {} 0 - -", n / 64, n % 64, n % 64);
        }
        assert!(text.len() < MAX_DUMP_BYTES);
        let topology = Topology::from_dump(&text).unwrap();
        assert_eq!(topology.processors().len(), MAX_PROCESSORS);
    }

    #[test]
    fn counts_surplus_fields_without_keeping_them() {
        let line = format!("cpu 5 0 0 0 0 - -{}", " x".repeat(10_000));
        let text = format!("corelane-topology 1\n{line}\n");
        assert_eq!(
            error(&text),
            DumpError {
                line: 2,
                kind: DumpErrorKind::WrongFieldCount(10_007)
            }
        );
    }

    #[test]
    fn requires_the_header() {
        assert_eq!(
            error(""),
            DumpError {
                line: 0,
                kind: DumpErrorKind::MissingHeader
            }
        );
        assert_eq!(
            error("# only a comment\ncpu 5 0 0 0 0 - -\n"),
            DumpError {
                line: 2,
                kind: DumpErrorKind::MissingHeader
            }
        );
    }

    #[test]
    fn rejects_other_format_versions() {
        for (text, version) in [
            ("corelane-topology 2\n", "2"),
            ("corelane-topology\n", ""),
            ("corelane-topology 1 extra\n", "1"),
        ] {
            assert_eq!(
                error(text),
                DumpError {
                    line: 1,
                    kind: DumpErrorKind::UnsupportedVersion(version.to_owned())
                },
                "{text:?}"
            );
        }
    }

    #[test]
    fn reports_the_line_of_a_bad_entry() {
        let cases = [
            (
                "bogus 1 2 3",
                DumpErrorKind::UnknownLine("bogus".to_owned()),
            ),
            ("cpu 5 0 0 0 0 -", DumpErrorKind::WrongFieldCount(6)),
            ("cpu 5 0 0 0 0 - - 9", DumpErrorKind::WrongFieldCount(8)),
            ("cpu 5 0 0 0 0 0 -", DumpErrorKind::HalfMissingL3),
            ("cpu 5 0 0 0 0 - 8", DumpErrorKind::HalfMissingL3),
            (
                "cpu +5 0 0 0 0 - -",
                DumpErrorKind::InvalidNumber {
                    field: "CPU Set identifier",
                    value: "+5".to_owned(),
                },
            ),
            (
                "cpu 5 0 256 0 0 - -",
                DumpErrorKind::InvalidNumber {
                    field: "processor index",
                    value: "256".to_owned(),
                },
            ),
            (
                "cpu 5 0 0 0 0 x 8",
                DumpErrorKind::InvalidNumber {
                    field: "L3 domain",
                    value: "x".to_owned(),
                },
            ),
        ];
        for (line, kind) in cases {
            let text = format!("corelane-topology 1\nname x\n{line}\n");
            assert_eq!(error(&text), DumpError { line: 3, kind }, "{line:?}");
        }
    }

    #[test]
    fn rejects_a_second_name() {
        assert_eq!(
            error("corelane-topology 1\nname a\nname b\n"),
            DumpError {
                line: 3,
                kind: DumpErrorKind::DuplicateName
            }
        );
    }

    #[test]
    fn rejects_processors_that_do_not_form_a_topology() {
        assert_eq!(
            error("corelane-topology 1\nname x\n"),
            DumpError {
                line: 0,
                kind: DumpErrorKind::Invalid(TopologyError::Empty)
            }
        );
        assert_eq!(
            error("corelane-topology 1\ncpu 5 0 0 0 0 - -\ncpu 5 0 1 1 0 - -\n"),
            DumpError {
                line: 0,
                kind: DumpErrorKind::Invalid(TopologyError::DuplicateId(CpuSetId(5)))
            }
        );
    }

    #[test]
    fn error_messages_name_the_line() {
        let message = error("corelane-topology 1\ncpu 5 0 0 0 0 -\n").to_string();
        assert_eq!(message, "line 2: a cpu line has 7 fields, found 6");
    }
}
