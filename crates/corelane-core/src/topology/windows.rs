//! Reads the topology of the running system from Windows.

use std::collections::BTreeMap;
use std::fmt;
use std::mem::{offset_of, size_of};
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError};
use windows_sys::Win32::System::SystemInformation::{
    CACHE_RELATIONSHIP, CacheData, CacheUnified, CpuSetInformation, GROUP_AFFINITY,
    GetLogicalProcessorInformationEx, GetSystemCpuSetInformation, RelationCache,
    SYSTEM_CPU_SET_INFORMATION, SYSTEM_CPU_SET_INFORMATION_PARKED,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};

use super::{
    CpuSetId, CpuSetState, GROUP_SIZE, L3Cache, LogicalProcessor, Topology, TopologyError,
};

/// How often a query is repeated when what it reads changes underneath it
/// (processors can be added while the system runs).
const ATTEMPTS: usize = 4;

/// The L3 cache of each logical processor that has one, by `(group, index)`.
type CacheMap = BTreeMap<(u16, u8), L3Cache>;

/// Why the topology of the running system could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetectError {
    /// A Windows API call failed.
    Os {
        /// Name of the function that failed.
        call: &'static str,
        /// The `GetLastError` code.
        code: u32,
    },
    /// Windows returned data that does not have the documented layout.
    Malformed(&'static str),
    /// Two L3 caches claim the same logical processor, so it is not clear
    /// which one describes it.
    OverlappingL3 {
        /// Processor group of the processor.
        group: u16,
        /// Index of the processor inside its group.
        index: u8,
    },
    /// The set of processors kept changing while it was being read.
    Unstable,
    /// The processors Windows reported do not form a valid topology.
    Invalid(TopologyError),
}

impl fmt::Display for DetectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Os { call, code } => write!(f, "{call} failed with error {code}"),
            Self::Malformed(what) => write!(f, "Windows returned malformed {what}"),
            Self::OverlappingL3 { group, index } => write!(
                f,
                "two L3 caches are reported for processor {index} in group {group}"
            ),
            Self::Unstable => {
                f.write_str("the set of processors kept changing while it was being read")
            }
            Self::Invalid(error) => {
                write!(f, "Windows reported an inconsistent topology: {error}")
            }
        }
    }
}

impl std::error::Error for DetectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Invalid(error) => Some(error),
            _ => None,
        }
    }
}

/// Reads the topology of the machine this process runs on.
///
/// # Errors
///
/// Returns a [`DetectError`] when Windows refuses the queries, answers with
/// data that cannot be understood, or the processors keep changing.
pub fn detect() -> Result<Topology, DetectError> {
    let (mut processors, caches) = stable_snapshot(read_cpu_sets, read_l3_caches)?;
    for processor in &mut processors {
        processor.l3 = caches.get(&(processor.group, processor.index)).copied();
    }
    Topology::new(processor_name(), processors).map_err(DetectError::Invalid)
}

/// Reads the processors and their caches so that both describe the same
/// moment.
///
/// The two come from separate queries. A processor added between them would
/// be listed without a cache, which would look like a core that really has
/// none. The processors are therefore read before and after the caches, and
/// everything is read again until they agree.
fn stable_snapshot(
    mut read_processors: impl FnMut() -> Result<Vec<LogicalProcessor>, DetectError>,
    mut read_caches: impl FnMut() -> Result<CacheMap, DetectError>,
) -> Result<(Vec<LogicalProcessor>, CacheMap), DetectError> {
    // Windows does not promise an order, and the same processors listed in
    // a different order are not a change.
    let mut read_sorted = || {
        read_processors().map(|mut processors| {
            processors.sort_by_key(|p| (p.group, p.index, p.id));
            processors
        })
    };

    let mut before = read_sorted()?;
    for _ in 0..ATTEMPTS {
        let caches = read_caches()?;
        let after = read_sorted()?;
        if after == before {
            return Ok((after, caches));
        }
        before = after;
    }
    Err(DetectError::Unstable)
}

/// Types that are valid for every bit pattern, so that they can be read from
/// bytes Windows wrote.
///
/// # Safety
///
/// Implementors must consist only of integers, and of arrays, structs and
/// unions of integers.
unsafe trait PlainData: Copy {}

// SAFETY: an integer.
unsafe impl PlainData for u32 {}
// SAFETY: an integer.
unsafe impl PlainData for i32 {}
// SAFETY: integers and unions of integers, as generated from the Windows
// headers.
unsafe impl PlainData for SYSTEM_CPU_SET_INFORMATION {}
// SAFETY: integers, a byte array and a union of `GROUP_AFFINITY` values.
unsafe impl PlainData for CACHE_RELATIONSHIP {}
// SAFETY: integers and an array of integers.
unsafe impl PlainData for GROUP_AFFINITY {}

/// Copies a `T` out of `bytes` at `offset`, or returns `None` when it does
/// not fit.
fn read_at<T: PlainData>(bytes: &[u8], offset: usize) -> Option<T> {
    let end = offset.checked_add(size_of::<T>())?;
    let source = bytes.get(offset..end)?;
    // SAFETY: `source` is exactly `size_of::<T>()` readable bytes,
    // `read_unaligned` places no alignment requirement on the pointer, and
    // `PlainData` guarantees that any bit pattern is a valid `T`.
    Some(unsafe { source.as_ptr().cast::<T>().read_unaligned() })
}

/// A buffer filled by a Windows query that reports how much space it needs.
///
/// The storage is made of `u64` so that it is aligned for the records
/// Windows writes into it.
struct RecordBuffer {
    words: Vec<u64>,
    len: usize,
}

impl RecordBuffer {
    /// Runs `query` until it succeeds with a buffer of the size it asks for.
    ///
    /// `query` receives a buffer pointer, the buffer's length in bytes and a
    /// place for the length Windows needs or used, and returns whether the
    /// call succeeded. The first call gets a null buffer of length zero.
    fn fill(
        call: &'static str,
        mut query: impl FnMut(*mut u8, u32, &mut u32) -> bool,
    ) -> Result<Self, DetectError> {
        let mut words: Vec<u64> = Vec::new();
        for _ in 0..ATTEMPTS {
            let capacity = u32::try_from(words.len() * size_of::<u64>()).unwrap_or(u32::MAX);
            let buffer = if words.is_empty() {
                ptr::null_mut()
            } else {
                words.as_mut_ptr().cast::<u8>()
            };
            let mut needed = 0;
            if query(buffer, capacity, &mut needed) {
                let len = needed.min(capacity) as usize;
                return Ok(Self { words, len });
            }
            // SAFETY: `GetLastError` has no preconditions; it reads the
            // calling thread's last-error value.
            let code = unsafe { GetLastError() };
            if code != ERROR_INSUFFICIENT_BUFFER {
                return Err(DetectError::Os { call, code });
            }
            words = vec![0; (needed as usize).div_ceil(size_of::<u64>())];
        }
        Err(DetectError::Os {
            call,
            code: ERROR_INSUFFICIENT_BUFFER,
        })
    }

    /// The bytes Windows wrote.
    fn bytes(&self) -> &[u8] {
        // SAFETY: `words` owns at least `len` initialised bytes (`fill`
        // clamps `len` to the allocation), `u8` has no alignment
        // requirement, and the borrow of `self` keeps the allocation alive
        // and unchanged for the lifetime of the slice.
        unsafe { std::slice::from_raw_parts(self.words.as_ptr().cast::<u8>(), self.len) }
    }

    /// Splits the buffer into its variable-sized records.
    ///
    /// Each record stores its own total size as a `u32` at `size_offset`.
    /// Every returned slice is long enough to hold that field.
    fn records(&self, what: &'static str, size_offset: usize) -> Result<Vec<&[u8]>, DetectError> {
        let mut records = Vec::new();
        let mut rest = self.bytes();
        while !rest.is_empty() {
            let size: u32 = read_at(rest, size_offset).ok_or(DetectError::Malformed(what))?;
            let size = size as usize;
            if size < size_offset + size_of::<u32>() || size > rest.len() {
                return Err(DetectError::Malformed(what));
            }
            let (record, tail) = rest.split_at(size);
            records.push(record);
            rest = tail;
        }
        Ok(records)
    }
}

const CPU_SETS: &str = "CPU Set information";
const CACHES: &str = "cache information";

/// How every CPU Set stands: whether Windows has it parked, and the
/// scheduling class Windows gives it. Both change from one moment to the
/// next. They come out of one answer, so that what is said of the one and
/// of the other is how it was at the same moment: when Windows was asked.
///
/// # Errors
///
/// Returns an error when Windows would not say, or said something that
/// makes no sense.
pub fn cpu_set_states() -> Result<Vec<CpuSetState>, DetectError> {
    let buffer = cpu_set_buffer()?;
    let size_offset = offset_of!(SYSTEM_CPU_SET_INFORMATION, Size);
    parse_states(&buffer.records(CPU_SETS, size_offset)?)
}

/// Reads what Windows says about its CPU Sets.
fn cpu_set_buffer() -> Result<RecordBuffer, DetectError> {
    let call = "GetSystemCpuSetInformation";
    RecordBuffer::fill(call, |buffer, capacity, needed| {
        // SAFETY: `buffer` is null with `capacity` zero, or points to
        // `capacity` writable bytes aligned for the record type; `needed`
        // is a valid place for the returned length. A null process handle
        // and zero flags are the documented way to ask about the system.
        let ok = unsafe {
            GetSystemCpuSetInformation(buffer.cast(), capacity, needed, ptr::null_mut(), 0)
        };
        ok != 0
    })
}

/// Reads one [`LogicalProcessor`] per CPU Set, without cache information.
fn read_cpu_sets() -> Result<Vec<LogicalProcessor>, DetectError> {
    let buffer = cpu_set_buffer()?;
    let size_offset = offset_of!(SYSTEM_CPU_SET_INFORMATION, Size);
    parse_cpu_sets(&buffer.records(CPU_SETS, size_offset)?)
}

/// Reads out of CPU Set records how each CPU Set stands.
fn parse_states(records: &[&[u8]]) -> Result<Vec<CpuSetState>, DetectError> {
    let malformed = || DetectError::Malformed(CPU_SETS);
    let type_offset = offset_of!(SYSTEM_CPU_SET_INFORMATION, Type);

    let mut states = Vec::new();
    for record in records {
        // As in `parse_cpu_sets`: the type first.
        let kind: i32 = read_at(record, type_offset).ok_or_else(malformed)?;
        if kind != CpuSetInformation {
            continue;
        }
        let info: SYSTEM_CPU_SET_INFORMATION = read_at(record, 0).ok_or_else(malformed)?;
        // SAFETY: `Type` says the union holds the `CpuSet` variant, which is
        // plain data that is valid for any bit pattern.
        let set = unsafe { info.Anonymous.CpuSet };
        // SAFETY: both variants of this union are one byte of flags.
        let flags = unsafe { set.Anonymous1.AllFlags };
        // SAFETY: both variants of this union are integers that begin at
        // its first byte, which is the class.
        let scheduling_class = unsafe { set.Anonymous2.SchedulingClass };
        states.push(CpuSetState {
            id: CpuSetId(set.Id),
            parked: u32::from(flags) & SYSTEM_CPU_SET_INFORMATION_PARKED != 0,
            scheduling_class,
        });
    }
    Ok(states)
}

/// Turns CPU Set records into logical processors.
fn parse_cpu_sets(records: &[&[u8]]) -> Result<Vec<LogicalProcessor>, DetectError> {
    let malformed = || DetectError::Malformed(CPU_SETS);
    let type_offset = offset_of!(SYSTEM_CPU_SET_INFORMATION, Type);

    let mut processors = Vec::new();
    for record in records {
        // The type is checked before anything else is read: the
        // documentation asks callers to skip record types they do not know,
        // and such a record may be shorter than the one known here.
        let kind: i32 = read_at(record, type_offset).ok_or_else(malformed)?;
        if kind != CpuSetInformation {
            continue;
        }
        let info: SYSTEM_CPU_SET_INFORMATION = read_at(record, 0).ok_or_else(malformed)?;
        // SAFETY: `Type` says the union holds the `CpuSet` variant, which is
        // plain data that is valid for any bit pattern.
        let set = unsafe { info.Anonymous.CpuSet };
        processors.push(LogicalProcessor {
            id: CpuSetId(set.Id),
            group: set.Group,
            index: set.LogicalProcessorIndex,
            core: set.CoreIndex,
            efficiency_class: set.EfficiencyClass,
            l3: None,
        });
    }
    Ok(processors)
}

/// Maps every logical processor that has an L3 cache to that cache.
fn read_l3_caches() -> Result<CacheMap, DetectError> {
    let call = "GetLogicalProcessorInformationEx";
    let buffer = RecordBuffer::fill(call, |buffer, capacity, needed| {
        *needed = capacity;
        // SAFETY: `buffer` is null with a length of zero, or points to
        // `capacity` writable bytes aligned for the record type; `needed`
        // holds that length on entry and is a valid place for the required
        // length on return.
        let ok = unsafe { GetLogicalProcessorInformationEx(RelationCache, buffer.cast(), needed) };
        ok != 0
    })?;
    let size_offset = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size);
    parse_l3_caches(&buffer.records(CACHES, size_offset)?)
}

/// Turns logical processor information records into the L3 cache of each
/// processor.
///
/// Only unified and data caches count: they are what a core's working set
/// lives in. Every such cache becomes one L3 domain.
fn parse_l3_caches(records: &[&[u8]]) -> Result<CacheMap, DetectError> {
    let malformed = || DetectError::Malformed(CACHES);
    let relationship_offset = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Relationship);
    // A record is a small header followed by the relationship it describes.
    // The full record type is not read: it is sized for its largest variant,
    // and a cache record is shorter than that.
    let cache_offset = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
    let masks_offset = cache_offset + offset_of!(CACHE_RELATIONSHIP, Anonymous);

    let mut caches = CacheMap::new();
    let mut domain: u16 = 0;
    for record in records {
        let relationship: i32 = read_at(record, relationship_offset).ok_or_else(malformed)?;
        if relationship != RelationCache {
            continue;
        }
        let cache: CACHE_RELATIONSHIP = read_at(record, cache_offset).ok_or_else(malformed)?;
        if cache.Level != 3 || !(cache.Type == CacheUnified || cache.Type == CacheData) {
            continue;
        }
        let l3 = L3Cache {
            domain,
            size_kib: cache.CacheSize / 1024,
        };
        domain = domain.checked_add(1).ok_or_else(malformed)?;

        // Windows versions that predate `GroupCount` leave it zero and
        // report a single group mask.
        let group_count = usize::from(cache.GroupCount.max(1));
        for n in 0..group_count {
            let offset = masks_offset + n * size_of::<GROUP_AFFINITY>();
            let affinity: GROUP_AFFINITY = read_at(record, offset).ok_or_else(malformed)?;
            for index in 0..GROUP_SIZE {
                let bit = affinity.Mask.checked_shr(u32::from(index)).unwrap_or(0) & 1;
                if bit == 1 && caches.insert((affinity.Group, index), l3).is_some() {
                    return Err(DetectError::OverlappingL3 {
                        group: affinity.Group,
                        index,
                    });
                }
            }
        }
    }
    Ok(caches)
}

/// The processor's brand string, or an empty string when it has none.
#[cfg(target_arch = "x86_64")]
fn processor_name() -> String {
    use std::arch::x86_64::__cpuid;

    const EXTENDED_BASE: u32 = 0x8000_0000;
    const BRAND_LEAVES: std::ops::RangeInclusive<u32> = 0x8000_0002..=0x8000_0004;

    if __cpuid(EXTENDED_BASE).eax < *BRAND_LEAVES.end() {
        return String::new();
    }
    let mut bytes = Vec::with_capacity(48);
    for leaf in BRAND_LEAVES {
        let registers = __cpuid(leaf);
        for register in [registers.eax, registers.ebx, registers.ecx, registers.edx] {
            bytes.extend_from_slice(&register.to_le_bytes());
        }
    }
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    // Vendors pad the string with spaces; `Topology::new` tidies it.
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// The processor's brand string, or an empty string when it has none.
#[cfg(not(target_arch = "x86_64"))]
fn processor_name() -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use windows_sys::Win32::System::SystemInformation::{
        CacheInstruction, SYSTEM_CPU_SET_INFORMATION_0_0,
    };

    use super::super::{GroupExpr, testing};
    use super::*;

    /// What `stable_snapshot` returns.
    type Snapshot = Result<(Vec<LogicalProcessor>, CacheMap), DetectError>;

    const KNOWN: usize = size_of::<SYSTEM_CPU_SET_INFORMATION>();

    /// Writes `value` into `bytes` at `offset`.
    fn put(bytes: &mut [u8], offset: usize, value: &[u8]) {
        bytes[offset..offset + value.len()].copy_from_slice(value);
    }

    /// A CPU Set record of `len` bytes for a processor in group 0 with
    /// efficiency class 1.
    fn cpu_set_record(len: usize, kind: i32, id: u32, index: u8, core: u8) -> Vec<u8> {
        let set = offset_of!(SYSTEM_CPU_SET_INFORMATION, Anonymous);
        let mut bytes = vec![0; len];
        put(&mut bytes, 0, &u32::try_from(len).unwrap().to_le_bytes());
        put(
            &mut bytes,
            offset_of!(SYSTEM_CPU_SET_INFORMATION, Type),
            &kind.to_le_bytes(),
        );
        put(
            &mut bytes,
            set + offset_of!(SYSTEM_CPU_SET_INFORMATION_0_0, Id),
            &id.to_le_bytes(),
        );
        bytes[set + offset_of!(SYSTEM_CPU_SET_INFORMATION_0_0, LogicalProcessorIndex)] = index;
        bytes[set + offset_of!(SYSTEM_CPU_SET_INFORMATION_0_0, CoreIndex)] = core;
        bytes[set + offset_of!(SYSTEM_CPU_SET_INFORMATION_0_0, EfficiencyClass)] = 1;
        bytes
    }

    /// A cache record with one group mask per entry of `masks`, declaring
    /// `group_count` of them.
    fn cache_record(
        level: u8,
        kind: i32,
        size_bytes: u32,
        group_count: u16,
        masks: &[(u16, usize)],
    ) -> Vec<u8> {
        let cache = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
        let first_mask = cache + offset_of!(CACHE_RELATIONSHIP, Anonymous);
        let len = first_mask + masks.len() * size_of::<GROUP_AFFINITY>();
        let mut bytes = vec![0; len];
        put(&mut bytes, 0, &RelationCache.to_le_bytes());
        put(
            &mut bytes,
            offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size),
            &u32::try_from(len).unwrap().to_le_bytes(),
        );
        bytes[cache + offset_of!(CACHE_RELATIONSHIP, Level)] = level;
        put(
            &mut bytes,
            cache + offset_of!(CACHE_RELATIONSHIP, CacheSize),
            &size_bytes.to_le_bytes(),
        );
        put(
            &mut bytes,
            cache + offset_of!(CACHE_RELATIONSHIP, Type),
            &kind.to_le_bytes(),
        );
        put(
            &mut bytes,
            cache + offset_of!(CACHE_RELATIONSHIP, GroupCount),
            &group_count.to_le_bytes(),
        );
        for (n, (group, mask)) in masks.iter().enumerate() {
            let at = first_mask + n * size_of::<GROUP_AFFINITY>();
            put(
                &mut bytes,
                at + offset_of!(GROUP_AFFINITY, Mask),
                &mask.to_le_bytes(),
            );
            put(
                &mut bytes,
                at + offset_of!(GROUP_AFFINITY, Group),
                &group.to_le_bytes(),
            );
        }
        bytes
    }

    fn slices(records: &[Vec<u8>]) -> Vec<&[u8]> {
        records.iter().map(Vec::as_slice).collect()
    }

    fn l3(domain: u16, size_kib: u32) -> L3Cache {
        L3Cache { domain, size_kib }
    }

    #[test]
    fn detects_a_consistent_topology_on_this_machine() {
        let topology = detect().expect("the running system has a readable topology");

        assert_ne!(topology.processors(), []);
        assert!(topology.core_count() <= topology.processors().len());
        let all: GroupExpr = "all".parse().unwrap();
        assert_eq!(
            topology.resolve(all).unwrap().processors().len(),
            topology.processors().len()
        );
        // The dump format must be able to carry whatever real hardware
        // reports.
        assert_eq!(Topology::from_dump(&topology.to_dump()), Ok(topology));
    }

    #[test]
    #[ignore = "needs a Ryzen 9 9950X3D with every core and SMT enabled"]
    fn hardware_ryzen_9950x3d_matches_the_captured_dump() {
        let topology = detect().expect("the running system has a readable topology");
        let captured = Topology::from_dump(testing::CAPTURED_RYZEN_9950X3D).unwrap();
        assert_eq!(topology, captured);
    }

    #[test]
    fn parses_cpu_set_records() {
        let records = [
            cpu_set_record(KNOWN, CpuSetInformation, 256, 0, 0),
            cpu_set_record(KNOWN, CpuSetInformation, 257, 1, 0),
        ];
        assert_eq!(
            parse_cpu_sets(&slices(&records)),
            Ok(vec![
                testing::lp(256, 0, 0, 0, 1, None),
                testing::lp(257, 0, 1, 0, 1, None)
            ])
        );
    }

    #[test]
    fn reads_how_each_cpu_set_stands() {
        let set = offset_of!(SYSTEM_CPU_SET_INFORMATION, Anonymous);
        let flags = set + offset_of!(SYSTEM_CPU_SET_INFORMATION_0_0, Anonymous1);
        let class = set + offset_of!(SYSTEM_CPU_SET_INFORMATION_0_0, Anonymous2);
        let state = |id, parked, scheduling_class| CpuSetState {
            id: CpuSetId(id),
            parked,
            scheduling_class,
        };
        let mut records = [
            cpu_set_record(KNOWN, CpuSetInformation, 256, 0, 0),
            cpu_set_record(KNOWN, CpuSetInformation, 257, 1, 0),
            cpu_set_record(KNOWN, CpuSetInformation, 258, 2, 1),
            // Of a type that is not known: skipped, whatever it holds.
            cpu_set_record(KNOWN, 7, 259, 3, 1),
        ];
        assert_eq!(
            parse_states(&slices(&records)),
            Ok(vec![
                state(256, false, 0),
                state(257, false, 0),
                state(258, false, 0)
            ])
        );

        // Parked, and parked along with flags that say other things.
        records[1][flags] = 0b0001;
        records[2][flags] = 0b1011;
        // Not parked, with every other flag set.
        records[0][flags] = 0b1111_1110;
        records[3][flags] = 0b0001;
        // The class is the first byte of its four, whatever the rest hold.
        records[0][class] = 14;
        records[1][class] = 7;
        put(&mut records[2], class, &[0, 0xff, 0xff, 0xff]);
        records[3][class] = 9;
        assert_eq!(
            parse_states(&slices(&records)),
            Ok(vec![
                state(256, false, 14),
                state(257, true, 7),
                state(258, true, 0)
            ])
        );

        // A record too short for what it claims to be is not read.
        let mut short = vec![0; 16];
        put(&mut short, 0, &16u32.to_le_bytes());
        put(&mut short, 4, &CpuSetInformation.to_le_bytes());
        assert_eq!(
            parse_states(&[&short]),
            Err(DetectError::Malformed(CPU_SETS))
        );

        // Asking this machine works, and says of each CPU Set how it
        // stands, once. That it is about the same CPUs as a processor read
        // at another moment is not asked of it here: processors can be
        // added in between.
        let states = cpu_set_states().unwrap();
        assert_ne!(states, []);
        for state in &states {
            let same = states.iter().filter(|other| other.id == state.id);
            assert_eq!(same.count(), 1, "{:?}", state.id);
        }
    }

    #[test]
    fn skips_cpu_set_records_of_an_unknown_type_even_when_they_are_short() {
        let mut unknown = vec![0; 12];
        put(&mut unknown, 0, &12u32.to_le_bytes());
        put(&mut unknown, 4, &7i32.to_le_bytes());
        let records = [
            unknown,
            cpu_set_record(KNOWN, CpuSetInformation, 256, 0, 0),
            cpu_set_record(KNOWN, 7, 999, 9, 9),
        ];
        assert_eq!(
            parse_cpu_sets(&slices(&records)),
            Ok(vec![testing::lp(256, 0, 0, 0, 1, None)])
        );
    }

    #[test]
    fn accepts_cpu_set_records_that_grew_in_a_later_windows_version() {
        let records = [cpu_set_record(KNOWN + 16, CpuSetInformation, 256, 3, 2)];
        assert_eq!(
            parse_cpu_sets(&slices(&records)),
            Ok(vec![testing::lp(256, 0, 3, 2, 1, None)])
        );
    }

    #[test]
    fn rejects_cpu_set_records_too_short_for_what_they_claim_to_be() {
        let mut short = vec![0; 16];
        put(&mut short, 0, &16u32.to_le_bytes());
        put(&mut short, 4, &CpuSetInformation.to_le_bytes());
        assert_eq!(
            parse_cpu_sets(&[&short]),
            Err(DetectError::Malformed(CPU_SETS))
        );
        // Too short to even say what it is.
        assert_eq!(
            parse_cpu_sets(&[&4u32.to_le_bytes()]),
            Err(DetectError::Malformed(CPU_SETS))
        );
    }

    #[test]
    fn maps_processors_to_their_l3_cache() {
        let mib = 1024 * 1024;
        let records = [
            cache_record(3, CacheUnified, 96 * mib, 1, &[(0, 0x0F)]),
            cache_record(3, CacheData, 32 * mib, 1, &[(0, 0xF0)]),
        ];
        let expected: CacheMap = (0..4)
            .map(|index| ((0, index), l3(0, 96 * 1024)))
            .chain((4..8).map(|index| ((0, index), l3(1, 32 * 1024))))
            .collect();
        assert_eq!(parse_l3_caches(&slices(&records)), Ok(expected));
    }

    #[test]
    fn ignores_other_cache_levels_and_instruction_caches() {
        let records = [
            cache_record(2, CacheUnified, 1024, 1, &[(0, 0b01)]),
            cache_record(3, CacheInstruction, 2048, 1, &[(0, 0b01)]),
            cache_record(3, CacheUnified, 4096, 1, &[(0, 0b10)]),
        ];
        // The ignored records do not use up a domain number either.
        assert_eq!(
            parse_l3_caches(&slices(&records)),
            Ok(CacheMap::from([((0, 1), l3(0, 4))]))
        );
    }

    #[test]
    fn reads_a_single_mask_when_the_group_count_is_zero() {
        let records = [cache_record(3, CacheUnified, 1024, 0, &[(2, 0b11)])];
        assert_eq!(
            parse_l3_caches(&slices(&records)),
            Ok(CacheMap::from([((2, 0), l3(0, 1)), ((2, 1), l3(0, 1))]))
        );
    }

    #[test]
    fn reads_a_cache_that_spans_processor_groups() {
        let last = u8::try_from(usize::BITS - 1).unwrap();
        let records = [cache_record(
            3,
            CacheUnified,
            1024,
            2,
            &[(0, 1 << last), (1, 0b1)],
        )];
        assert_eq!(
            parse_l3_caches(&slices(&records)),
            Ok(CacheMap::from([((0, last), l3(0, 1)), ((1, 0), l3(0, 1))]))
        );
    }

    #[test]
    fn rejects_two_l3_caches_for_one_processor() {
        let records = [
            cache_record(3, CacheUnified, 1024, 1, &[(0, 0b011)]),
            cache_record(3, CacheData, 2048, 1, &[(0, 0b110)]),
        ];
        assert_eq!(
            parse_l3_caches(&slices(&records)),
            Err(DetectError::OverlappingL3 { group: 0, index: 1 })
        );
    }

    #[test]
    fn rejects_a_cache_record_too_short_for_its_group_masks() {
        // Declares two masks but carries one.
        let records = [cache_record(3, CacheUnified, 1024, 2, &[(0, 0b1)])];
        assert_eq!(
            parse_l3_caches(&slices(&records)),
            Err(DetectError::Malformed(CACHES))
        );
    }

    /// Runs `stable_snapshot` against a scripted sequence of processor
    /// readings, where each reading is the identifier of the only processor.
    /// Returns the snapshot and how many processor readings were taken.
    ///
    /// The cache reading reports, as its size, how many processor readings
    /// came before it, which shows which reading of the caches was kept.
    fn snapshot_of(readings: &[u32]) -> (Snapshot, usize) {
        let taken = Cell::new(0);
        let result = stable_snapshot(
            || {
                let id = readings[taken.get().min(readings.len() - 1)];
                taken.set(taken.get() + 1);
                Ok(vec![testing::lp(id, 0, 0, 0, 0, None)])
            },
            || {
                let preceding = u32::try_from(taken.get()).unwrap();
                Ok(CacheMap::from([((0, 0), l3(0, preceding))]))
            },
        );
        (result, taken.get())
    }

    #[test]
    fn a_snapshot_is_accepted_when_the_processors_did_not_change() {
        let (result, readings) = snapshot_of(&[5, 5]);
        assert_eq!(
            result,
            Ok((
                vec![testing::lp(5, 0, 0, 0, 0, None)],
                CacheMap::from([((0, 0), l3(0, 1))])
            ))
        );
        assert_eq!(readings, 2);
    }

    #[test]
    fn a_snapshot_is_retried_until_the_processors_stop_changing() {
        // The processors change once, between the first two readings.
        let (result, readings) = snapshot_of(&[5, 6, 6]);
        // The caches kept are the ones read between the two equal readings.
        assert_eq!(
            result,
            Ok((
                vec![testing::lp(6, 0, 0, 0, 0, None)],
                CacheMap::from([((0, 0), l3(0, 2))])
            ))
        );
        assert_eq!(readings, 3);
    }

    #[test]
    fn a_snapshot_that_never_settles_is_an_error() {
        let (result, readings) = snapshot_of(&[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(result, Err(DetectError::Unstable));
        assert_eq!(readings, ATTEMPTS + 1);
    }

    #[test]
    fn a_snapshot_does_not_mind_the_order_processors_are_listed_in() {
        let a = testing::lp(1, 0, 0, 0, 0, None);
        let b = testing::lp(2, 0, 1, 1, 0, None);
        let readings = Cell::new(0);
        let result = stable_snapshot(
            || {
                readings.set(readings.get() + 1);
                // Alternates between the two orders.
                Ok(if readings.get() % 2 == 1 {
                    vec![a.clone(), b.clone()]
                } else {
                    vec![b.clone(), a.clone()]
                })
            },
            || Ok(CacheMap::new()),
        );
        assert_eq!(result, Ok((vec![a.clone(), b.clone()], CacheMap::new())));
        assert_eq!(readings.get(), 2);
    }

    #[test]
    fn a_snapshot_reports_a_failed_reading() {
        let failure = DetectError::Os {
            call: "test",
            code: 5,
        };
        let result = stable_snapshot(|| Ok(Vec::new()), || Err(failure.clone()));
        assert_eq!(result, Err(failure));
    }

    #[test]
    fn splits_a_buffer_into_records() {
        // Two records: 8 bytes with the size first, then 4 bytes.
        let buffer = RecordBuffer {
            words: vec![8 | (0xAAAA_AAAA << 32), 4],
            len: 12,
        };
        assert_eq!(
            buffer.records("test data", 0),
            Ok(vec![
                &[8, 0, 0, 0, 0xAA, 0xAA, 0xAA, 0xAA][..],
                &[4, 0, 0, 0][..]
            ])
        );

        // One record of 8 bytes with the size in its second half.
        let buffer = RecordBuffer {
            words: vec![0xAAAA_AAAA | (8 << 32)],
            len: 8,
        };
        assert_eq!(
            buffer.records("test data", 4),
            Ok(vec![&[0xAA, 0xAA, 0xAA, 0xAA, 8, 0, 0, 0][..]])
        );
    }

    #[test]
    fn rejects_records_that_overrun_or_cannot_hold_their_size() {
        for size in [0u64, 3, 9] {
            let buffer = RecordBuffer {
                words: vec![size],
                len: 8,
            };
            assert_eq!(
                buffer.records("test data", 0),
                Err(DetectError::Malformed("test data")),
                "record size {size}"
            );
        }
        // Trailing bytes too short to hold a size.
        let buffer = RecordBuffer {
            words: vec![4, 0],
            len: 6,
        };
        assert_eq!(
            buffer.records("test data", 0),
            Err(DetectError::Malformed("test data"))
        );
    }

    #[test]
    fn read_at_refuses_to_read_past_the_end() {
        let bytes = [1u8, 0, 0, 0, 2];
        assert_eq!(read_at::<u32>(&bytes, 0), Some(1));
        assert_eq!(read_at::<u32>(&bytes, 1), Some(0x0200_0000));
        assert_eq!(read_at::<u32>(&bytes, 2), None);
        assert_eq!(read_at::<u32>(&bytes, usize::MAX), None);
    }
}
