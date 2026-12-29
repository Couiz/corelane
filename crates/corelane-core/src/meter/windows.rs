//! One snapshot of the processor group on a single-group machine.

use super::CpuTimes;
use std::fmt;
use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessorPerformanceInformation,
};
use windows_sys::Win32::System::Threading::GetActiveProcessorCount;
use windows_sys::Win32::System::WindowsProgramming::SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION as Record;

/// Why a processor snapshot was unusable.
#[derive(Debug)]
pub enum MeterError {
    /// The status returned by Windows.
    Os(i32),
    /// The size or a counter was out of range.
    Malformed,
}

impl fmt::Display for MeterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Os(status) => write!(f, "Windows could not read processor times ({status:#x})"),
            Self::Malformed => f.write_str("Windows returned invalid processor times"),
        }
    }
}

impl std::error::Error for MeterError {}

/// Reads the counters in logical processor order on a single-group machine.
///
/// # Errors
///
/// Returns a [`MeterError`] if Windows cannot supply a complete snapshot.
pub fn processor_times() -> Result<Vec<CpuTimes>, MeterError> {
    // SAFETY: group zero exists on every machine.
    let count = unsafe { GetActiveProcessorCount(0) };
    if !(1..=64).contains(&count) {
        return Err(MeterError::Malformed);
    }
    let mut records =
        vec![Record::default(); usize::try_from(count).map_err(|_| MeterError::Malformed)?];
    let bytes =
        u32::try_from(size_of_val(records.as_slice())).map_err(|_| MeterError::Malformed)?;
    let mut returned = 0;
    // SAFETY: records is aligned and writable for the byte count passed here.
    // The returned length has separate storage.
    let status = unsafe {
        NtQuerySystemInformation(
            SystemProcessorPerformanceInformation,
            records.as_mut_ptr().cast(),
            bytes,
            &raw mut returned,
        )
    };
    if status < 0 {
        return Err(MeterError::Os(status));
    }
    if returned != bytes {
        return Err(MeterError::Malformed);
    }
    let time = |v| u64::try_from(v).map_err(|_| MeterError::Malformed);
    records
        .into_iter()
        .map(|r| {
            Ok(CpuTimes {
                idle: time(r.IdleTime)?,
                kernel: time(r.KernelTime)?,
                user: time(r.UserTime)?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology;
    use std::time::Duration;

    #[test]
    fn one_counter_per_logical_processor() {
        let topology = topology::detect().unwrap();
        if topology.is_multi_group() {
            return;
        }
        assert_eq!(size_of::<Record>(), 48);
        let before = processor_times().unwrap();
        assert_eq!(before.len(), topology.processors().len());
        std::thread::sleep(Duration::from_millis(50));
        let after = processor_times().unwrap();
        assert_eq!(before.len(), after.len());
        for (start, end) in before.into_iter().zip(after) {
            // The idle time alone can go back over so short a time.
            assert!(end.busy_since(start).is_some());
        }
    }

    #[test]
    fn a_busy_process_fits_inside_the_processor_counters() {
        use crate::process::System;
        use std::time::Instant;

        if topology::detect().unwrap().is_multi_group() {
            return;
        }
        let key = System.key(std::process::id()).unwrap();
        let before = processor_times().unwrap();
        let first = System.measure(key).unwrap().cpu_time;
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(300) {
            std::hint::spin_loop();
        }
        let elapsed = System
            .measure(key)
            .unwrap()
            .cpu_time
            .checked_sub(first)
            .unwrap();
        let after = processor_times().unwrap();
        let allowance = 156_250_u64.saturating_mul(u64::try_from(before.len()).unwrap());
        let busy = before.into_iter().zip(after).fold(0_u64, |sum, (a, b)| {
            sum.saturating_add(b.busy_since(a).unwrap())
        });
        assert!(elapsed >= 2_000_000, "process time {elapsed}");
        assert!(
            elapsed <= busy.saturating_add(allowance),
            "{elapsed} exceeds {busy} plus {allowance}"
        );
    }
}
