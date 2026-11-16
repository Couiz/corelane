//! Reads the topology of the running system from Windows.

use std::collections::BTreeMap;
use std::fmt;
use std::mem::{offset_of, size_of};
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError};
use windows_sys::Win32::System::SystemInformation::{
    CACHE_RELATIONSHIP, CpuSetInformation, GROUP_AFFINITY, GetLogicalProcessorInformationEx,
    GetSystemCpuSetInformation, RelationCache, SYSTEM_CPU_SET_INFORMATION,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};

use super::{CpuSetId, GROUP_SIZE, L3Cache, LogicalProcessor, Topology, TopologyError};

/// How often a query is repeated when the amount of data changes between
/// asking for its size and fetching it (processors can be added at run time).
const ATTEMPTS: usize = 4;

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
    /// The processors Windows reported do not form a valid topology.
    Invalid(TopologyError),
}

impl fmt::Display for DetectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Os { call, code } => write!(f, "{call} failed with error {code}"),
            Self::Malformed(what) => write!(f, "Windows returned malformed {what}"),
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
/// Returns a [`DetectError`] when Windows refuses the queries or answers
/// with data that cannot be understood.
pub fn detect() -> Result<Topology, DetectError> {
    let l3_by_processor = read_l3_caches()?;
    let processors = read_cpu_sets()?
        .into_iter()
        .map(|mut processor| {
            processor.l3 = l3_by_processor
                .get(&(processor.group, processor.index))
                .copied();
            processor
        })
        .collect();
    Topology::new(processor_name(), processors).map_err(DetectError::Invalid)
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

/// Reads one [`LogicalProcessor`] per CPU Set, without cache information.
fn read_cpu_sets() -> Result<Vec<LogicalProcessor>, DetectError> {
    let call = "GetSystemCpuSetInformation";
    let buffer = RecordBuffer::fill(call, |buffer, capacity, needed| {
        // SAFETY: `buffer` is null with `capacity` zero, or points to
        // `capacity` writable bytes aligned for the record type; `needed`
        // is a valid place for the returned length. A null process handle
        // and zero flags are the documented way to ask about the system.
        let ok = unsafe {
            GetSystemCpuSetInformation(buffer.cast(), capacity, needed, ptr::null_mut(), 0)
        };
        ok != 0
    })?;

    let what = "CPU Set information";
    let mut processors = Vec::new();
    for record in buffer.records(what, offset_of!(SYSTEM_CPU_SET_INFORMATION, Size))? {
        let info: SYSTEM_CPU_SET_INFORMATION =
            read_at(record, 0).ok_or(DetectError::Malformed(what))?;
        if info.Type != CpuSetInformation {
            // The documentation asks callers to skip record types they do
            // not know.
            continue;
        }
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

/// Maps `(group, index)` of every logical processor that has an L3 cache to
/// that cache.
fn read_l3_caches() -> Result<BTreeMap<(u16, u8), L3Cache>, DetectError> {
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

    let what = "cache information";
    // A record is a small header followed by the relationship it describes.
    // The full record type is not read: it is sized for its largest variant,
    // and a cache record is shorter than that.
    let cache_offset = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
    let masks_offset = cache_offset + offset_of!(CACHE_RELATIONSHIP, Anonymous);

    let mut caches = BTreeMap::new();
    let mut domain: u16 = 0;
    for record in buffer.records(
        what,
        offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size),
    )? {
        // Only cache records were asked for, so every record holds one.
        let cache: CACHE_RELATIONSHIP =
            read_at(record, cache_offset).ok_or(DetectError::Malformed(what))?;
        if cache.Level != 3 {
            continue;
        }
        let l3 = L3Cache {
            domain,
            size_kib: cache.CacheSize / 1024,
        };
        domain = domain.checked_add(1).ok_or(DetectError::Malformed(what))?;

        // Windows versions that predate `GroupCount` leave it zero and
        // report a single group mask.
        let group_count = usize::from(cache.GroupCount.max(1));
        for n in 0..group_count {
            let offset = masks_offset + n * size_of::<GROUP_AFFINITY>();
            let affinity: GROUP_AFFINITY =
                read_at(record, offset).ok_or(DetectError::Malformed(what))?;
            for index in 0..GROUP_SIZE {
                let bit = affinity.Mask.checked_shr(u32::from(index)).unwrap_or(0) & 1;
                if bit == 1 {
                    caches.insert((affinity.Group, index), l3);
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
    // Vendors pad the string with spaces, sometimes in the middle.
    String::from_utf8_lossy(&bytes[..end])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The processor's brand string, or an empty string when it has none.
#[cfg(not(target_arch = "x86_64"))]
fn processor_name() -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use super::super::{GroupExpr, testing};
    use super::*;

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
    fn detection_matches_the_captured_dump_of_this_processor() {
        let topology = detect().expect("the running system has a readable topology");
        let captured = Topology::from_dump(testing::CAPTURED_RYZEN_9950X3D).unwrap();
        if topology.name() != captured.name() {
            // Not the processor the dump was captured from; nothing to
            // compare against.
            return;
        }
        assert_eq!(topology, captured);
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
