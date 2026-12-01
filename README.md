# corelane

A lightweight Windows tool that keeps games and background work on separate
CPU cores.

> [!NOTE]
> corelane is in early development. It does not update itself yet.

## Why

On AMD processors where only one of two core complexes carries 3D V-Cache
(for example the Ryzen 9 9950X3D), games run best on the V-Cache cores. The
stock approach parks the other half of the processor while a game runs, so
everything else (browser, voice chat, capture, a compile) competes with the
game for the same cores while the rest sit idle.

corelane does the opposite: the game gets the cache cores, background work
gets the other cores, and both keep running.

## How it works

corelane assigns [CPU Sets] to processes. A CPU Set is a scheduling preference
rather than a hard limit: gentler than an affinity mask, and usable with most
games that reject affinity changes. corelane can take a CPU Set back
completely, which it could not do with an affinity mask, so it never sets
affinity masks.

Its goals, in priority order:

1. **Do no harm.** Every change is recorded so it can be undone, and
   `[background]` leaves system-critical processes alone.
2. **Stay light.** Event driven, with a look at every process each half
   minute for events that were missed, a few megabytes of memory, no runtime
   to install.
3. **Portable configuration.** One TOML file names cores by role (`cache`,
   `freq`, ...) rather than by mask, so it works on a different processor and
   can be shared.
4. **Work out of the box** on dual-complex X3D processors.
5. **Earn trust.** Open source, reviewed changes, signed releases, no
   telemetry.

[CPU Sets]: https://learn.microsoft.com/windows/win32/procthread/cpu-sets

## Getting started

1. Get `corelane.exe` and `corelane-tray.exe` from the
   [latest release](https://github.com/Couiz/corelane/releases/latest) and
   [check them](#checking-a-download), or [build them](#building). Keep the
   two in one folder, with nothing in it that does not come with the release.
2. In an ordinary terminal, run `corelane init`. It creates
   `%APPDATA%\corelane\config.toml`, with every kind of rule explained and
   none switched on.
3. Edit that file and check it with `corelane validate`.
4. In an elevated terminal, run `corelane install`. corelane now starts in
   the [notification area](#in-the-notification-area) whenever you sign in,
   and `install` says whether it saw it start just now.

To try it without installing, use `corelane run` in an elevated terminal:

```console
> corelane run
corelane is running and has looked at 385 processes. Press Ctrl+C to stop.
game.exe (25116): CPUs 0-15 (rule on line 12)
game.exe (25116): priority above-normal (rule on line 12)
[background] applies from now on
browser.exe (9120): CPUs 16-31 (background)
```

It places the programs that are running, then each program as it starts, and
says what it does. Ctrl+C stops it and puts everything back.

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
bottom. Cores are named by role, and corelane works out which cores those are
on the machine it runs on: `cache` is the cores with the largest L3 cache,
`freq` the rest. `corelane topology` shows every group on your processor.

[docs/configuration.md](docs/configuration.md) describes every setting and
[core group](docs/configuration.md#cores), and
[examples/corelane.toml](examples/corelane.toml) is a longer example.

## Commands

| Command | What it does | Elevated terminal |
| ------- | ------------ | ----------------- |
| `corelane topology` | Shows the processor's layout and its core groups. | not needed |
| `corelane init` | Creates a configuration to start from. One that is there already is left as it is. | refused |
| `corelane validate [FILE]` | Checks a configuration and shows the cores each rule gets. Changes nothing. | not needed |
| `corelane run [FILE]` | Places programs as the configuration says until Ctrl+C, then puts everything back. | required |
| `corelane status` | Says whether corelane is running, whether its programs and a task by its name are in place, and whether your configuration is valid. | shows more |
| `corelane doctor` | Looks for what keeps corelane from working, and says what to do about it. | shows more |
| `corelane reset` | Puts back what a corelane that could not clean up left changed. | required |
| `corelane install` | Installs corelane and starts it whenever you sign in. | required |
| `corelane uninstall` | Removes what `install` put in place. | required |
| `corelane verify [FOLDER]` | Checks a downloaded release against its signed manifest. | not needed |

Without `FILE`, `validate` and `run` use the configuration that `init`
creates. Every command explains itself with `--help`. Only one corelane runs
on a computer at a time, in the notification area or in a terminal.

`init` writes to a folder of your own, so it is refused in a terminal that
was elevated. Where every terminal has administrator rights, as with User
Account Control switched off or under the built-in Administrator account,
there is no other kind, and `init` works in any of them.

## In the notification area

`corelane-tray` does what `corelane run` does, without a terminal. Start it
and allow it to make changes; its icon shows what it is doing:

| Icon             | Meaning |
| ---------------- | ------- |
| Three bars       | Programs are being placed. |
| Two upright bars | Paused: everything is put back, and nothing is placed until you resume. |
| A square         | Not running. The menu says why. |

The menu opens with either mouse button:

- **Pause** and **Resume** get corelane out of the way for a while without
  closing it.
- **Reload configuration** reads the file again. A file with a problem is not
  taken: the configuration in use stays in use, and the problems are shown.
- **Edit configuration** opens the file in your editor. The editor runs
  without administrator rights, although corelane has them; where that
  cannot be had, the file is not opened and corelane says where it is.
- **Show recent activity** shows the last lines of the log.
- **Exit** puts everything back and leaves.

[`[hotkeys]`](docs/configuration.md#hotkeys) gives pausing and reloading key
combinations that work from inside a game.

What corelane does is written to `log.txt` in `%ProgramData%\corelane`. The
log names the programs you run, so only administrators can read it. It is
kept to about a megabyte, with the megabyte before that in `log.old.txt`.
Read it from an elevated terminal, for example with `notepad`, and do not
open the folder in File Explorer: Explorer offers to give your account access
for good, and corelane [refuses](#undoing-what-corelane-changed) a folder that
lets in anyone but administrators.

## Installing and removing

`corelane install`, from an elevated terminal, needs `corelane.exe` and
`corelane-tray.exe` next to each other.

- It copies the two to a folder of their own among the programs of the
  computer, as a rule `C:\Program Files\corelane`, and registers a task that
  starts corelane in the notification area, with administrator rights,
  whenever you sign in, without asking each time. It asks for corelane to be
  started right away as well, and says whether it saw it start.
- That is why only administrators can change the folder: whoever could
  replace a program in it would have those rights at your next sign-in.
  corelane makes the folder that way, and refuses to install into one that is
  not. If a task is there already that starts corelane from such a folder,
  `install` removes it, as `uninstall` would, and says so: corelane then no
  longer starts when you sign in, until the folder is put right and
  `install` has run again.
- The task is for the account that runs `corelane install`, so run it as
  yourself.
- Running it again installs a newer corelane over an older one. The two
  programs are replaced together or not at all: if one of the older ones
  cannot be moved out of the way, because another program has it open and
  will not let go, both stay as they were. A program of the older one that
  is still running is moved out of the way all the same, and goes when
  Windows is next started. If installing fails after that, it says what is
  in place by then.
- A program that is moved out of the way goes to a folder next to the one
  for the programs, as a rule `C:\Program Files\corelane.old`. corelane
  makes it for administrators only as well, and uses it only if it finds it
  that way: a program that still runs with administrator rights must not
  lie where anyone else could replace it. `install` and `uninstall` remove
  what is in it once nothing uses it, and the folder with the last of it.

`corelane uninstall`, also from an elevated terminal, removes the task
first, so that nothing starts corelane with administrator rights from then
on, whatever it finds next. Then it stops corelane, which puts everything
back, and removes the programs and corelane's own files in
`%ProgramData%\corelane`. Your configuration stays where it is.

Changes that are still on record then, because corelane was ended without
the chance to put them back, it puts back itself before it removes the
programs, and it stops the listening for process starts that such a corelane
left Windows with. What stays, it says:

- If a change cannot be put back, the record stays and so do the programs:
  `corelane reset` tries again, and then `corelane uninstall` removes the
  rest.
- A record that cannot be read stays, and so does one that was
  [set aside](#undoing-what-corelane-changed) as unreadable earlier. The
  programs go, and what the record of today lists is put back all the same.
- A program that is still in use, such as the `corelane.exe` that is doing
  the removing when it is the installed one, is moved out of its folder and
  goes when Windows is next started. The folder for the programs goes at
  once.
- A folder of programs that others than administrators have been let into
  is left exactly as it is: what is in such a folder is not corelane's to
  remove.

Both commands ask a corelane in the notification area to leave. They cannot
ask a `corelane run` in a terminal, and refuse while one runs: stop it with
Ctrl+C first. `uninstall` has removed the task by then, and says so.

`install` asks only when the new programs are copied and everything else is
found in order, so that corelane is away for a moment and not for as long as
installing takes. If installing fails after that, it asks the task to start
corelane again, and says whether it saw it start.

## Checking a download

Every release comes with a manifest, which names the size and the SHA-256 of
each of its files, and with the signature of corelane's makers on that
manifest. `corelane verify <folder>` checks a download against them with the
key built into the corelane that runs it, so run one you already trust: the
installed one, not the one just downloaded.

It opens only the files the release names, and it warns when the folder holds
anything else: Windows can make a program load what lies beside it, so a
program that is as signed can be made to run something that is not. Check a
download in a folder that holds nothing else, and start the programs from
that folder. The exit code answers for the files the release names; what
else is in the folder is in the report.

[docs/releases.md](docs/releases.md) shows what it prints, and how to check a
first download, with no corelane to check it with.

## When something is wrong

`corelane status` says whether a corelane is running, whether its programs
and a task by its name are where `corelane install` puts them, and whether
your configuration is valid. From an elevated terminal it also lists what
corelane has on record as changed and not put back, and the last lines of its
log. It says so when another program that may set cores on programs, such as
CPU Set Setter or Process Lasso, is running as well: two of them working on
the same programs undo each other's work.

`corelane doctor` looks at the same things, and at what else on the machine
decides where programs run: Game Mode, the service AMD installs for
processors with 3D V-Cache, and the cores Windows has parked. Then it says
what to do about what it found. What keeps corelane from working comes under
"To put right" and makes the exit code 1: for example a configuration it
cannot start with, a record of its changes that makes no sense, or changes
left on record with no corelane running to put them back.

Both only look. `status` says that it could not tell where it could not, and
`doctor` gives no advice about what it could not find out.

## Undoing what corelane changed

corelane changes two things about a program: its CPU Sets and, where a rule
asks for it, its priority. Before it changes one, it writes down what the
program had, and it puts that back when it is paused or stops. If it was
stopped without getting the chance, the next corelane that starts does it
before anything else, even one with no configuration it can use. `corelane
reset` does it without starting one, from an elevated terminal and with no
corelane running:

```console
> corelane reset
Put back 3 settings of 2 programs.
```

A setting that something else has changed in the meantime is left as it is.
One that Windows would not let corelane put back stays on record: corelane
says so, and `corelane reset` tries it again.

A lowered priority spreads: Windows starts a program at the priority of the
program that starts it when that is below normal. corelane writes that down
as a change of its own and puts it back like one, as far as it can tell that
the priority came from there;
[docs/configuration.md](docs/configuration.md#priority) says which programs
that leaves out.

That record is kept in `%ProgramData%\corelane`. What it says is acted on with
administrator rights, so corelane creates the folder for Administrators and
SYSTEM only, and refuses to use one that belongs to anyone else, lets anyone
else in, or holds a file that does. corelane never repairs such a folder:

- If anyone else could change it, there is no telling what was put in it.
  Delete it from an elevated terminal and corelane makes a new one.
- If they can only read it, they cannot have put anything in it, and nothing
  needs deleting. Explorer leaves the folder like that when you open it there
  and choose "Continue": it adds an entry for your account. corelane says so,
  and names the `icacls` commands that show the entry and take it away.

A record that cannot be read is set aside in that folder as
`journal.damaged`, and corelane goes on with a new one. Nothing can be put
back from it: the programs it listed keep what corelane gave them until they
are restarted. For as long as that file is there, corelane does not take the
slate for clean. `corelane reset` puts back what it can and says that there
is no telling what else is left, `status` and `doctor` say so too, and
`uninstall` keeps the folder. corelane never deletes the file by itself:
delete it once those programs have been restarted, for instance after
Windows was restarted.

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
