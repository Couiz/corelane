# corelane

A lightweight Windows tool that keeps games and background work on separate
CPU cores.

> [!WARNING]
> corelane is in early development. It can describe a processor
> (`corelane topology`), check a configuration (`corelane validate`) and
> place programs as one says for as long as it runs, in an elevated terminal
> (`corelane run`) or in the notification area (`corelane-tray`), where
> `corelane install` has Windows start it whenever you sign in. There are no
> releases to download yet, and it does not update itself; where this page
> goes beyond that, it describes what is being built.

## The problem

On AMD processors with two core complexes where only one carries 3D V-Cache
(for example the Ryzen 9 9950X3D), games run best on the V-Cache cores. The
stock approach is to park the other half of the processor while a game runs.
Everything else on the machine (browser, voice chat, capture, a compile) then
competes with the game for the same cores, while the remaining cores sit idle.

corelane takes the opposite approach: the game gets the cache cores, background
work gets the frequency cores, and both keep running.

## Design goals

In priority order:

1. **Do no harm.** Never leave a game or the system worse off. Every change is
   recorded so it can be undone, and system-critical processes are left alone.
2. **Stay light.** Event driven, no polling, a few megabytes of memory, one
   small native executable with no runtime to install.
3. **Portable configuration.** One readable TOML file that names core groups
   symbolically (`cache`, `freq`, ...) rather than by raw masks, so the same
   file works on a different processor and can be shared.
4. **Work out of the box** on dual-complex X3D processors.
5. **Earn trust.** Open source, reviewed changes, signed releases, no telemetry.

## How it works

corelane assigns [CPU Sets] to processes. A CPU Set is a scheduling preference
rather than a hard limit, which makes it gentler than classic affinity masks
and usable with most games that reject affinity changes. corelane can also
take a CPU Set back completely, which it could not do with an affinity mask,
so it does not set those.

[CPU Sets]: https://learn.microsoft.com/windows/win32/procthread/cpu-sets

## Running it

`corelane init`, from an ordinary terminal, creates a
[configuration](#configuration) to start from, with every kind of rule
explained and none switched on. It is `corelane\config.toml` among your
application settings, where `validate` and `run` look when they are not given
a file. Edit it, check it with `corelane validate`, and then, from an elevated
terminal:

```console
> corelane run
corelane is running and has looked at 385 processes. Press Ctrl+C to stop.
game.exe (25116): CPUs 0-15 (rule on line 12)
game.exe (25116): priority above-normal (rule on line 12)
[background] applies from now on
browser.exe (9120): CPUs 16-31 (background)
```

corelane places the programs that are running, then each program as it
starts, and says what it does. Ctrl+C stops it and puts everything back.

## In the notification area

`corelane-tray` does the same without a terminal. Start it and allow it to
make changes: it places programs as your configuration says, and shows an icon
in the notification area for as long as it runs.

| Icon             | Meaning |
| ---------------- | ------- |
| Three bars       | Programs are being placed. |
| Two upright bars | Paused: everything is put back, and nothing is placed until you resume. |
| A square         | Not running. The menu says why. |

The menu opens with either mouse button:

- **Pause** and **Resume**, for when you want corelane out of the way for a
  while without closing it.
- **Reload configuration**, after you have edited the file. A file with a
  problem is not taken: the configuration in use stays in use, and the
  problems are shown.
- **Edit configuration** opens the file in your editor. The editor runs
  without administrator rights, although corelane has them; where that
  cannot be had, the file is not opened and corelane says where it is.
- **Show recent activity** shows the last lines of the log.
- **Exit** puts everything back and leaves.

Pausing and reloading can also be given key combinations that work from
inside a game: see [`[hotkeys]`](docs/configuration.md#hotkeys).

What corelane does is written to `log.txt` in `%ProgramData%\corelane`. The
log names the programs you run, so only administrators can read it. It is
kept to about a megabyte, with the megabyte before that in `log.old.txt`.

Only one corelane runs on a computer at a time, in the notification area or
in a terminal.

## Installing it

Get `corelane.exe` and `corelane-tray.exe` from a
[release](https://github.com/Couiz/corelane/releases), once there is one,
or [build them](#building). With the two next to each other, from an
elevated terminal:

```console
> corelane install
corelane is installed in C:\Program Files\corelane and starts whenever you sign in.
It is running now: look for its icon in the notification area.
```

This copies the two programs to a folder of their own and registers a task
that starts corelane in the notification area, with administrator rights,
whenever you sign in, without asking each time. That is why the folder is
one only administrators can change: whoever could replace a program in it
would have those rights at your next sign-in. corelane makes the folder that
way, and refuses to install into one that is not.

The task is for the account that runs `corelane install`, so run it as
yourself. Running it again installs a newer corelane over an older one.

`corelane uninstall`, also from an elevated terminal, stops corelane, which
puts everything back, and removes the task, the programs and corelane's own
files in `%ProgramData%\corelane`. Those files are kept, and it says so, if
they record changes that were not put back. Your configuration stays where
it is.

## Checking a download

Every release comes with a manifest, which names the size and the SHA-256 of
each of its files, and with the signature of corelane's makers on that
manifest. A corelane you already have checks a download against them, with
the key that is built into it:

```console
> corelane verify Downloads\corelane
corelane.manifest in Downloads\corelane is signed by the makers of corelane. It is that of corelane 0.2.0:

  corelane.exe       800256 bytes  as signed
  corelane-tray.exe  633856 bytes  as signed

Every file of the release is here, and is the one the release names.
Whatever else is in the folder was not looked at.
```

[docs/releases.md](docs/releases.md) describes the two files, and how to check
a download without a corelane to check it with.

## Seeing how it is doing

`corelane status` says whether a corelane is running, whether its programs
and a task by its name are where `corelane install` puts them, and whether
your configuration is valid. From an elevated terminal it also lists what
corelane has on record as changed and not put back, which is what it works
from, and the last lines of its log:

```console
> corelane status
corelane-tray.exe, which puts corelane in the notification area, is running (C:\Program Files\corelane\corelane-tray.exe).
Its programs are in C:\Program Files\corelane. Windows has an entry for a task named corelane.
Configuration: C:\Users\you\AppData\Roaming\corelane\config.toml is valid: 4 rules and a background rule.

On record as changed by corelane and not put back:

  browser.exe (9120): CPUs 16-31
  game.exe (25116): CPUs 0-15
  game.exe (25116): priority above-normal
```

It also says so when another program that may set cores on programs, such
as CPU Set Setter or Process Lasso, is running as well: two of them working
on the same programs undo each other's work. It only looks, and says that it
could not tell where it could not.

## Finding what is in its way

`corelane doctor` looks at the same things, and at what else on the machine
decides where programs run: Game Mode, the service AMD installs for
processors with 3D V-Cache, and the cores Windows has parked. Then it says
what to do about what it found:

```console
> corelane doctor
Processor: AMD Ryzen 9 9950X3D 16-Core Processor. `cache` is CPUs 0-15, `freq` is CPUs 16-31.
Configuration: C:\Users\you\AppData\Roaming\corelane\config.toml is valid: 4 rules and a background rule.
corelane-tray.exe, which puts corelane in the notification area, is running (C:\Program Files\corelane\corelane-tray.exe).
Its programs are in C:\Program Files\corelane. Windows has an entry for a task named corelane.
Game Mode is on for the account this runs as.
AMD 3D V-Cache Performance Optimizer is running.
No CPUs were parked when Windows was asked.
What corelane has on record as changed and not put back can only be told from an elevated terminal.

Worth knowing:

  - Game Mode is on and AMD 3D V-Cache Performance Optimizer is running. Together they are made to park the cores with less cache while a game runs, which is what corelane does away with: what corelane places on those cores may not get to run there. Game Mode is switched off in Settings, under Gaming.
```

What keeps corelane from working comes under "To put right" and makes the
exit code 1: a configuration it cannot start with, a record of its changes
that makes no sense, or changes left on record with no corelane running to
put them back. Like `status`, it only looks, and
gives no advice about what it could not find out.

## Undoing what corelane changed

Before corelane changes a program, it writes down what the program had.
Everything is put back when corelane stops. If it was stopped without getting
the chance, `corelane reset` does it, from an elevated terminal:

```console
> corelane reset
Put back 3 settings of 2 programs.
```

A setting that something else has changed in the meantime is left as it is.

That record is kept in `%ProgramData%\corelane`. What it says is acted on with
administrator rights, so corelane creates the folder for Administrators and
SYSTEM only, and refuses to use one that belongs to anyone else, lets anyone
else in, or holds a file that does. Such a folder is never repaired, because
there is no telling what was put in it; delete it from an elevated terminal
and corelane makes a new one.

## Configuration

One TOML file says which programs run where:

```toml
# The game gets the cache cores.
[[rule]]
name = "game.exe"
cores = "cache"
game = true

# Everything else moves to the other cores while the game is running.
[background]
cores = "freq"
```

Rules match programs by executable name or by path, and are tried from top to
bottom. [docs/configuration.md](docs/configuration.md) describes every
setting, and [examples/corelane.toml](examples/corelane.toml) is a longer
example. `corelane validate <file>` checks a configuration and shows which
cores each rule comes to on your processor, without changing anything.

## Core groups

A configuration names cores by role, and corelane works out which cores those
are on the machine it runs on.

| Group     | Meaning |
| --------- | ------- |
| `all`     | Every logical processor. |
| `cache`   | The cores with the largest L3 cache. On an X3D processor with one stacked-cache complex these are the V-Cache cores. |
| `freq`    | Every core that is not in `cache`. |
| `ccdN`    | The cores sharing L3 domain `N`, counted from zero. On AMD processors an L3 domain is a core complex. |
| `p-cores` | The cores in the highest efficiency class of a hybrid processor. |
| `e-cores` | Every core that is not in `p-cores`. |

Append `:no-smt` to use one logical processor per physical core, for example
`cache:no-smt`, and `:no-core0` to leave out the first physical core of the
machine, for example `cache:no-core0`. Both can be combined.

A group only exists where it means something: `cache` and `freq` need cores
that differ in L3 size, `p-cores` and `e-cores` need more than one efficiency
class. A rule that names a group the processor does not have is left inactive;
corelane never substitutes other cores.

Groups describe how a processor is built, not how fast its cores are. `freq`
is "the cores with less cache", whatever they are: the full-speed second
complex of a 9950X3D, but the efficiency cores of a hybrid processor whose
efficiency cores have a smaller L3 or none. On a processor with more than two
efficiency classes, `e-cores` is everything below the fastest class. `ccdN`
follows the order in which Windows lists the processors. Check what a group
means on your machine before relying on a configuration written for another
one.

`corelane topology` shows the layout of your processor and what each group
resolves to on it:

```console
> corelane topology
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
```

## Building

corelane targets 64-bit Windows 11. The Rust toolchain version is pinned in
`rust-toolchain.toml` and is installed automatically by `rustup`.

```console
cargo build --release
cargo test --workspace
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). To report a vulnerability, follow
[SECURITY.md](SECURITY.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall
be dual licensed as above, without any additional terms or conditions.

corelane is an independent project. It is not affiliated with or endorsed by
AMD, Intel or Microsoft; product names are trademarks of their respective
owners.
