# Contributing to corelane

Thanks for your interest in improving corelane.

## Ground rules

- **English only** in code, comments, commit messages, issues and pull requests.
- **No private data.** Do not paste user names, machine names, full local paths
  or lists of installed software into issues, pull requests, tests or fixtures.
  Redact them first.
- **Do no harm comes first.** A change that can leave a process or the system
  in a worse state after a crash needs a recovery story before it is merged.

## Workflow

1. Create a branch from `main`.
2. Make the change, with tests.
3. Open a pull request. `main` only accepts squash merges of pull requests
   whose checks are green and whose review threads are resolved.

Pull request titles follow [Conventional Commits], for example
`feat(topology): detect L3 cache domains`. The title becomes the commit on
`main`.

[Conventional Commits]: https://www.conventionalcommits.org/

## Checks

Run these before pushing. CI runs the same commands, with `RUSTDOCFLAGS` set
to `-D warnings`.

```console
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo doc --workspace --no-deps --locked
```

Tests that need administrator rights are named `elevated_*` and ignored by
default, so CI does not run them. Run them from an elevated terminal when you
change what they cover:

```console
cargo test --workspace --lib --locked -- --ignored elevated
```

One of them installs stand-ins for the programs to a folder of its own among
the machine's programs, under a task of its own, and removes both again; the
rest keep to temporary folders and to corelane's data directory.

Tests that only hold on one particular processor are named
`hardware_<processor>_*` and ignored as well. CI runs on GitHub's runners,
which are none of those processors, so run them when you have the processor,
with every core and SMT enabled, and change what they cover:

```console
cargo test -p corelane-core --lib --locked -- --ignored hardware_ryzen_9950x3d
```

`corelane-tray.exe` asks for administrator rights when it is started, so
`cargo run -p corelane-tray` only works from an elevated terminal. Its tests
do not: they are built from the library, which asks for nothing, and the one
that looks at the program reads it without starting it.

Dependency licences and advisories are checked with [cargo-deny]:

```console
cargo deny --locked check
```

[cargo-deny]: https://embarkstudios.github.io/cargo-deny/

## The demo

What the tray shows depends on the processor and on what runs. The demo is the
tray with a made-up computer: other processors, alerts, long names, entries in
LOGS and so on, chosen in a window beside the core map.

```console
cargo run -p corelane-tray --example corelane-demo --features demo
```

The windows, the menus and the meter are those of the tray. Only what it asks
Windows and has Windows do is replaced, in `src/app/demo`. So the demo places
nothing, needs no administrator rights, runs beside an installed corelane and
keeps its files in `corelane-demo-data` beside the program. The feature is off
in every other build. Check a change to it with:

```console
cargo clippy --workspace --all-targets --features corelane-tray/demo --locked -- -D warnings
cargo test --workspace --features corelane-tray/demo --locked -- demo:: titles
```

## Contributing your processor's layout

Core groups are tested against real processor layouts, and the project can
only capture the ones its maintainers own. If corelane resolves groups wrongly
on your processor, or you have one that is not covered yet, attach the output
of

```console
corelane topology --dump
```

to an issue. The dump contains the processor's name and the arrangement of its
cores and caches, nothing else. Captured dumps live in
`crates/corelane-core/fixtures/topology/`.

## Code standards

- Every `unsafe` block carries a `// SAFETY:` comment explaining why the
  operation is sound, and wraps a single unsafe operation where practical.
- Logic that does not need the operating system stays platform independent and
  is unit tested. Windows API access lives behind `cfg(windows)`.
- New dependencies need a reason. corelane stays resident for the whole
  session, so binary size and memory use are features.
- Behaviour that cannot be exercised on hosted CI runners (processor topology,
  vendor drivers, real games) is listed in the pull request together with how
  it was checked by hand.

## Licensing of contributions

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall
be dual licensed under the MIT and Apache-2.0 licenses, without any additional
terms or conditions.
