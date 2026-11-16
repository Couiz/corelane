//! Topologies for tests.
//!
//! Only [`CAPTURED_RYZEN_9950X3D`] was read from real hardware. Everything
//! else is built from published core counts and cache sizes, laid out the way
//! Windows numbers processors on the captured machine; treat those as models
//! of a layout, not as a record of what the named product reports.

use super::{CpuSetId, L3Cache, LogicalProcessor, Topology};

/// Dump captured with `corelane topology --dump` on a Ryzen 9 9950X3D.
pub(crate) const CAPTURED_RYZEN_9950X3D: &str =
    include_str!("../../fixtures/topology/amd-ryzen-9-9950x3d.txt");

/// CPU Set identifiers start here on the captured machine.
const FIRST_ID: u32 = 256;

/// KiB in the L3 cache of a core complex with stacked cache (96 MiB).
const VCACHE_KIB: u32 = 98_304;
/// KiB in the L3 cache of a core complex without it (32 MiB).
const PLAIN_KIB: u32 = 32_768;

/// Shorthand for one logical processor; `l3` is `(domain, size in KiB)`.
pub(crate) fn lp(
    id: u32,
    group: u16,
    index: u8,
    core: u8,
    efficiency_class: u8,
    l3: Option<(u16, u32)>,
) -> LogicalProcessor {
    LogicalProcessor {
        id: CpuSetId(id),
        group,
        index,
        core,
        efficiency_class,
        l3: l3.map(|(domain, size_kib)| L3Cache { domain, size_kib }),
    }
}

/// Lays out runs of identical cores the way Windows numbers them: logical
/// processors of a core are adjacent, and a core is identified by the index
/// of its first logical processor.
struct Builder {
    name: &'static str,
    group: u16,
    next_index: u8,
    next_id: u32,
    processors: Vec<LogicalProcessor>,
}

impl Builder {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            group: 0,
            next_index: 0,
            next_id: FIRST_ID,
            processors: Vec::new(),
        }
    }

    /// Adds `count` cores with `threads` logical processors each.
    fn cores(mut self, count: u8, threads: u8, class: u8, l3: Option<(u16, u32)>) -> Self {
        for _ in 0..count {
            let core = self.next_index;
            for _ in 0..threads {
                self.processors.push(lp(
                    self.next_id,
                    self.group,
                    self.next_index,
                    core,
                    class,
                    l3,
                ));
                self.next_index += 1;
                self.next_id += 1;
            }
        }
        self
    }

    /// Starts a new processor group.
    fn next_group(mut self) -> Self {
        self.group += 1;
        self.next_index = 0;
        self
    }

    fn build(self) -> Topology {
        Topology::new(self.name, self.processors).expect("test topology is valid")
    }
}

/// 16 cores in two complexes, the first with stacked cache.
pub(crate) fn ryzen_9950x3d() -> Topology {
    Builder::new("AMD Ryzen 9 9950X3D 16-Core Processor")
        .cores(8, 2, 0, Some((0, VCACHE_KIB)))
        .cores(8, 2, 0, Some((1, PLAIN_KIB)))
        .build()
}

/// Same layout as the 9950X3D, one generation older.
pub(crate) fn ryzen_7950x3d() -> Topology {
    Builder::new("AMD Ryzen 9 7950X3D 16-Core Processor")
        .cores(8, 2, 0, Some((0, VCACHE_KIB)))
        .cores(8, 2, 0, Some((1, PLAIN_KIB)))
        .build()
}

/// 12 cores in two complexes of six, the first with stacked cache.
pub(crate) fn ryzen_9900x3d() -> Topology {
    Builder::new("AMD Ryzen 9 9900X3D 12-Core Processor")
        .cores(6, 2, 0, Some((0, VCACHE_KIB)))
        .cores(6, 2, 0, Some((1, PLAIN_KIB)))
        .build()
}

/// 8 cores in a single complex with stacked cache.
pub(crate) fn ryzen_9800x3d() -> Topology {
    Builder::new("AMD Ryzen 7 9800X3D 8-Core Processor")
        .cores(8, 2, 0, Some((0, VCACHE_KIB)))
        .build()
}

/// 16 cores in two complexes with the given L3 sizes in KiB. Equal sizes
/// model a processor without stacked cache, or with it on both complexes.
pub(crate) fn dual_ccd(first_kib: u32, second_kib: u32) -> Topology {
    Builder::new("Model: 16 cores in two complexes")
        .cores(8, 2, 0, Some((0, first_kib)))
        .cores(8, 2, 0, Some((1, second_kib)))
        .build()
}

/// Hybrid processor: 8 performance cores with two threads each, then 16
/// efficiency cores with one, all sharing one L3 cache.
pub(crate) fn intel_8p_16e() -> Topology {
    Builder::new("Model: hybrid, 8 performance and 16 efficiency cores")
        .cores(8, 2, 1, Some((0, 36_864)))
        .cores(16, 1, 0, Some((0, 36_864)))
        .build()
}

/// Hybrid processor whose efficiency cores have no L3 cache at all.
pub(crate) fn hybrid_ecores_without_l3() -> Topology {
    Builder::new("Model: hybrid, efficiency cores without L3")
        .cores(4, 1, 1, Some((0, 12_288)))
        .cores(4, 1, 0, None)
        .build()
}

/// Two processor groups of four cores each.
pub(crate) fn two_groups() -> Topology {
    Builder::new("Model: two processor groups")
        .cores(4, 2, 0, Some((0, PLAIN_KIB)))
        .next_group()
        .cores(4, 2, 0, Some((1, PLAIN_KIB)))
        .build()
}

/// Every test topology.
pub(crate) fn all() -> Vec<Topology> {
    vec![
        ryzen_9950x3d(),
        ryzen_7950x3d(),
        ryzen_9900x3d(),
        ryzen_9800x3d(),
        dual_ccd(VCACHE_KIB, VCACHE_KIB),
        dual_ccd(PLAIN_KIB, PLAIN_KIB),
        intel_8p_16e(),
        hybrid_ecores_without_l3(),
        two_groups(),
    ]
}
