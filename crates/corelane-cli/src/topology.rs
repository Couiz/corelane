//! The `corelane topology` command.

use std::fmt::Write as _;

use corelane_core::topology::{Group, GroupExpr, LogicalProcessor, Topology};

/// Describes a processor and the core groups it provides, for people.
pub(crate) fn render(topology: &Topology) -> String {
    let multi_group = topology.is_multi_group();
    let list = |processors: &[&LogicalProcessor]| cpu_list(processors, multi_group);
    let mut out = String::new();

    let name = match topology.name() {
        "" => "Unknown processor",
        name => name,
    };
    let _ = writeln!(out, "{name}");
    let _ = writeln!(
        out,
        "{} cores, {} logical processors",
        topology.core_count(),
        topology.processors().len()
    );

    out.push_str("\nL3 cache\n");
    let mut rows = Vec::new();
    for n in 0..topology.l3_domain_count() {
        if let Ok(domain) = topology.resolve(Group::Ccd(n).into()) {
            let size = domain.processors()[0].l3.map_or(0, |l3| l3.size_kib);
            rows.push([
                format!("ccd{n}"),
                size_text(size),
                format!("CPUs {}", list(domain.processors())),
            ]);
        }
    }
    let without: Vec<_> = topology
        .processors()
        .iter()
        .filter(|p| p.l3.is_none())
        .collect();
    if !without.is_empty() {
        rows.push([
            "none".to_owned(),
            "-".to_owned(),
            format!("CPUs {}", list(&without)),
        ]);
    }
    table(&mut out, &rows);

    out.push_str("\nCore groups\n");
    let mut groups = vec![Group::All, Group::Cache, Group::Freq];
    groups.extend((0..topology.l3_domain_count()).map(Group::Ccd));
    groups.extend([Group::PCores, Group::ECores]);
    let rows: Vec<_> = groups
        .into_iter()
        .map(|group| {
            let members = match topology.resolve(group.into()) {
                Ok(selection) => list(selection.processors()),
                Err(reason) => format!("unavailable: {reason}"),
            };
            [GroupExpr::from(group).to_string(), members]
        })
        .collect();
    table(&mut out, &rows);

    // Show a modifier only where it changes something, on a group that
    // exists here.
    let example = |modified: fn(Group) -> GroupExpr| {
        [Group::Cache, Group::PCores, Group::All]
            .into_iter()
            .find_map(|group| {
                let whole = topology.resolve(group.into()).ok()?;
                let expr = modified(group);
                let reduced = topology.resolve(expr).ok()?;
                (reduced.processors().len() < whole.processors().len())
                    .then(|| (expr, list(reduced.processors())))
            })
    };
    let no_smt = |group: Group| GroupExpr {
        no_smt: true,
        ..group.into()
    };
    if let Some((expr, members)) = example(no_smt) {
        let _ = write!(
            out,
            "\nAppend :no-smt to a group for one logical processor per core,\n\
             for example {expr} is {members}.\n"
        );
    }
    let no_core0 = |group: Group| GroupExpr {
        no_core0: true,
        ..group.into()
    };
    if let Some((expr, members)) = example(no_core0) {
        let _ = write!(
            out,
            "\nAppend :no-core0 to a group to leave out the first core,\n\
             for example {expr} is {members}.\n"
        );
    }
    out
}

/// Appends `rows` as left-aligned columns, indented by two spaces.
pub(crate) fn table<const N: usize>(out: &mut String, rows: &[[String; N]]) {
    let mut widths = [0; N];
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    for row in rows {
        let mut line = String::new();
        for (cell, width) in row.iter().zip(widths) {
            let _ = write!(line, "  {cell:<width$}");
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
}

/// Cache size for people: whole mebibytes where possible.
fn size_text(kib: u32) -> String {
    if kib.is_multiple_of(1024) {
        format!("{} MiB", kib / 1024)
    } else {
        format!("{kib} KiB")
    }
}

/// Writes processor numbers compactly, for example `0-3,8,10`.
///
/// The numbers are the ones Task Manager shows. With more than one processor
/// group each group's processors are prefixed with it, for example
/// `g0:0-63 g1:0-15`.
pub(crate) fn cpu_list(processors: &[&LogicalProcessor], multi_group: bool) -> String {
    let mut out = String::new();
    let mut previous_group = None;
    let mut rest = processors;
    while let Some(first) = rest.first() {
        // Longest run of consecutive processors in the same group. It
        // includes `first` itself, so it is never empty.
        let run = rest
            .iter()
            .zip(first.index..=u8::MAX)
            .take_while(|(p, index)| p.group == first.group && p.index == *index)
            .count();
        let last = rest[run - 1];

        if multi_group && previous_group != Some(first.group) {
            if previous_group.is_some() {
                out.push(' ');
            }
            let _ = write!(out, "g{}:", first.group);
        } else if previous_group.is_some() {
            out.push(',');
        }
        previous_group = Some(first.group);

        let _ = match run {
            1 => write!(out, "{}", first.index),
            _ => write!(out, "{}-{}", first.index, last.index),
        };
        rest = &rest[run..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const RYZEN_9950X3D: &str =
        include_str!("../../corelane-core/fixtures/topology/amd-ryzen-9-9950x3d.txt");

    fn topology(dump: &str) -> Topology {
        Topology::from_dump(dump).unwrap()
    }

    #[test]
    fn renders_a_dual_complex_x3d_processor() {
        let expected = "\
AMD Ryzen 9 9950X3D 16-Core Processor
16 cores, 32 logical processors

L3 cache
  ccd0  96 MiB  CPUs 0-15
  ccd1  32 MiB  CPUs 16-31

Core groups
  all      0-31
  cache    0-15
  freq     16-31
  ccd0     0-15
  ccd1     16-31
  p-cores  unavailable: every core has the same efficiency class
  e-cores  unavailable: every core has the same efficiency class

Append :no-smt to a group for one logical processor per core,
for example cache:no-smt is 0,2,4,6,8,10,12,14.

Append :no-core0 to a group to leave out the first core,
for example cache:no-core0 is 2-15.
";
        assert_eq!(render(&topology(RYZEN_9950X3D)), expected);
    }

    #[test]
    fn renders_a_hybrid_processor_whose_small_cores_have_no_l3() {
        let dump = "\
corelane-topology 1
cpu 256 0 0 0 1 0 12288
cpu 257 0 1 0 1 0 12288
cpu 258 0 2 2 1 0 12288
cpu 259 0 3 2 1 0 12288
cpu 260 0 4 4 0 - -
cpu 261 0 5 5 0 - -
";
        let expected = "\
Unknown processor
4 cores, 6 logical processors

L3 cache
  ccd0  12 MiB  CPUs 0-3
  none  -       CPUs 4-5

Core groups
  all      0-5
  cache    0-3
  freq     4-5
  ccd0     0-3
  p-cores  0-3
  e-cores  4-5

Append :no-smt to a group for one logical processor per core,
for example cache:no-smt is 0,2.

Append :no-core0 to a group to leave out the first core,
for example cache:no-core0 is 2-3.
";
        assert_eq!(render(&topology(dump)), expected);
    }

    #[test]
    fn renders_processor_groups_and_omits_the_smt_hint_without_smt() {
        let dump = "\
corelane-topology 1
name Two groups
cpu 1 0 0 0 0 0 1000
cpu 2 0 1 1 0 0 1000
cpu 3 1 0 0 0 1 1000
cpu 4 1 2 2 0 1 1000
";
        let expected = "\
Two groups
4 cores, 4 logical processors

L3 cache
  ccd0  1000 KiB  CPUs g0:0-1
  ccd1  1000 KiB  CPUs g1:0,2

Core groups
  all      g0:0-1 g1:0,2
  cache    unavailable: every core has the same amount of L3 cache
  freq     unavailable: every core has the same amount of L3 cache
  ccd0     g0:0-1
  ccd1     g1:0,2
  p-cores  unavailable: every core has the same efficiency class
  e-cores  unavailable: every core has the same efficiency class

Append :no-core0 to a group to leave out the first core,
for example all:no-core0 is g0:1 g1:0,2.
";
        assert_eq!(render(&topology(dump)), expected);
    }

    #[test]
    fn cpu_lists_collapse_runs() {
        let dump = "\
corelane-topology 1
cpu 1 0 0 0 0 - -
cpu 2 0 1 1 0 - -
cpu 3 0 2 2 0 - -
cpu 4 0 5 5 0 - -
cpu 5 0 7 7 0 - -
cpu 6 0 8 8 0 - -
cpu 7 0 63 63 0 - -
";
        let topology = topology(dump);
        let all: Vec<_> = topology.processors().iter().collect();
        assert_eq!(cpu_list(&all, false), "0-2,5,7-8,63");
        assert_eq!(cpu_list(&all, true), "g0:0-2,5,7-8,63");
        assert_eq!(cpu_list(&[], false), "");
    }
}
