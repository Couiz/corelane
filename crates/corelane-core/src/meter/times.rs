use super::Core;

/// Cumulative times of one logical processor, in 100 ns units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuTimes {
    /// Time spent idle.
    pub idle: u64,
    /// Kernel time, including idle time.
    pub kernel: u64,
    /// Time spent in user mode.
    pub user: u64,
}

impl CpuTimes {
    /// What ran between two snapshots, unless the counters disagree.
    pub fn since(self, earlier: Self) -> Option<Load> {
        let kernel = self.kernel.checked_sub(earlier.kernel)?;
        let total = kernel.checked_add(self.user.checked_sub(earlier.user)?)?;
        let busy = total.checked_sub(self.idle.checked_sub(earlier.idle)?)?;
        Some(Load { busy, total })
    }

    /// Time spent working between two snapshots, however close together.
    /// Windows now and then takes idle time back, from the idle and the
    /// kernel counter alike, which leaves the difference as it was.
    pub fn busy_since(self, earlier: Self) -> Option<u64> {
        let busy = |t: Self| t.kernel.checked_add(t.user)?.checked_sub(t.idle);
        busy(self)?.checked_sub(busy(earlier)?)
    }
}

/// Busy time as a fraction of all processor time.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Load {
    /// Kernel and user time spent working.
    pub busy: u64,
    /// The same including idle time.
    pub total: u64,
}

impl Load {
    /// Adds times before dividing, giving each sibling its weight.
    pub fn combine(self, other: Self) -> Option<Self> {
        Some(Self {
            busy: self.busy.checked_add(other.busy)?,
            total: self.total.checked_add(other.total)?,
        })
    }

    /// The height of the bar in pixels, rounding halves up.
    pub fn pixels(self, height: u32) -> u32 {
        let total = u128::from(self.total);
        let part = u128::from(self.busy.min(self.total)) * u128::from(height);
        let pixels = (part + total / 2).checked_div(total).unwrap_or_default();
        u32::try_from(pixels).unwrap_or_default()
    }

    /// The nearest whole percent busy.
    pub fn percent(self) -> u32 {
        self.pixels(100)
    }
}

impl Core {
    pub(super) fn load(&self, before: &[CpuTimes], after: &[CpuTimes]) -> Option<Load> {
        self.processors
            .iter()
            .try_fold(Load::default(), |sum, &index| {
                let at = usize::from(index);
                sum.combine(after.get(at)?.since(*before.get(at)?)?)
            })
    }

    pub(super) fn busy(&self, before: &[CpuTimes], after: &[CpuTimes]) -> Option<u64> {
        self.processors.iter().try_fold(0_u64, |sum, &index| {
            let at = usize::from(index);
            sum.checked_add(after.get(at)?.busy_since(*before.get(at)?)?)
        })
    }
}

/// Busy time of a bank, allowing for the time it took to read the processes.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Bounds {
    /// During the interval common to every process.
    pub min: u64,
    /// Over the interval that covers every process.
    pub max: u64,
}

impl Bounds {
    /// Of two banks together.
    pub(super) fn and(self, other: Self) -> Option<Self> {
        Some(Self {
            min: self.min.checked_add(other.min)?,
            max: self.max.checked_add(other.max)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_is_part_of_kernel_time() {
        let a = CpuTimes {
            idle: 5,
            kernel: 10,
            user: 15,
        };
        let b = CpuTimes {
            idle: 10,
            kernel: 18,
            user: 17,
        };
        assert_eq!(b.since(a), Some(Load { busy: 5, total: 10 }));
        for bad in [
            CpuTimes { idle: 4, ..b },
            CpuTimes { kernel: 9, ..b },
            CpuTimes { user: 14, ..b },
            CpuTimes { idle: 16, ..b },
        ] {
            assert_eq!(bad.since(a), None);
        }
        let core = Core {
            processors: vec![0, 1],
            ..Core::default()
        };
        assert_eq!(
            core.load(&[a, a], &[b, b]),
            Some(Load {
                busy: 10,
                total: 20
            })
        );
        assert_eq!(core.load(&[a], &[b, b]), None);
    }

    #[test]
    fn idle_time_taken_back_leaves_the_busy_time() {
        let a = CpuTimes {
            idle: 50,
            kernel: 60,
            user: 15,
        };
        let b = CpuTimes {
            idle: 30,
            kernel: 41,
            user: 17,
        };
        assert_eq!(b.since(a), None);
        assert_eq!(b.busy_since(a), Some(3));
        assert_eq!(a.busy_since(b), None);
        assert_eq!(CpuTimes { idle: 90, ..b }.busy_since(a), None);
    }

    #[test]
    fn fractions_round_only_at_the_end() {
        assert_eq!(Load::default().percent(), 0);
        let half = Load { busy: 1, total: 8 };
        assert_eq!(half.percent(), 13);
        assert_eq!(half.pixels(4), 1);
        assert_eq!(half.pixels(3), 0);
        assert_eq!(
            Load {
                busy: u64::MAX,
                total: u64::MAX
            }
            .pixels(32),
            32
        );
    }
}
