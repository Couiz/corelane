//! What Windows says of its CPU Sets that changes while the system runs.
//!
//! None of it is part of a [`Topology`](super::Topology): which processors
//! a machine has stays as it is, and what is here is how things stood when
//! Windows was asked.

use super::CpuSetId;

/// How one CPU Set stood when Windows was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuSetState {
    /// The CPU Set this is about.
    pub id: CpuSetId,
    /// Whether Windows has it parked: it keeps work off it for as long as
    /// it can do with the others.
    pub parked: bool,
    /// The scheduling class Windows gives it. Windows lists the field and
    /// does not say what it means, so nothing here does either: it is a
    /// number to report, not an order of preference to rely on.
    pub scheduling_class: u8,
}

/// The scheduling classes of some processors: the lowest and the highest
/// among them. Two groups with the same range need not have the same
/// classes in between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassRange {
    /// The lowest class any of them has.
    pub lowest: u8,
    /// The highest class any of them has.
    pub highest: u8,
}

impl ClassRange {
    /// The range of `classes`; `None` if there are none.
    pub fn of(classes: impl IntoIterator<Item = u8>) -> Option<Self> {
        classes.into_iter().fold(None, |range, class| {
            let (lowest, highest) = range.map_or((class, class), |range: Self| {
                (range.lowest.min(class), range.highest.max(class))
            });
            Some(Self { lowest, highest })
        })
    }

    /// Whether every class here is higher than every class of `other`.
    pub fn is_above(self, other: Self) -> bool {
        self.lowest > other.highest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(lowest: u8, highest: u8) -> ClassRange {
        ClassRange { lowest, highest }
    }

    #[test]
    fn a_range_is_the_lowest_and_the_highest_of_the_classes() {
        // In no particular order.
        assert_eq!(ClassRange::of([9, 12, 8]), Some(range(8, 12)));
        assert_eq!(ClassRange::of([12]), Some(range(12, 12)));
        assert_eq!(ClassRange::of([0, 255, 0]), Some(range(0, 255)));
        // Classes that differ in between give the same range.
        assert_eq!(ClassRange::of([0, 7]), ClassRange::of([7, 3, 0]));
        // There is no range of nothing.
        assert_eq!(ClassRange::of([]), None);
    }

    #[test]
    fn one_range_is_above_another_only_when_they_do_not_meet() {
        assert!(range(8, 14).is_above(range(0, 7)));
        assert!(!range(0, 7).is_above(range(8, 14)));
        // Sharing a class, overlapping and being the same are none of
        // them being above.
        assert!(!range(7, 14).is_above(range(0, 7)));
        assert!(!range(0, 9).is_above(range(8, 14)));
        assert!(!range(8, 14).is_above(range(0, 9)));
        assert!(!range(0, 7).is_above(range(0, 7)));
        assert!(!range(3, 3).is_above(range(3, 3)));
        assert!(range(4, 4).is_above(range(3, 3)));
    }
}
