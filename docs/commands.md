# Commands

Commands are typed in PowerShell, in the folder that holds corelane: `.\corelane status`. Each one explains itself with `--help`, as in `.\corelane run --help`.

| Command | What it does | Administrator terminal | What it changes |
| ------- | ------------ | ---------------------- | --------------- |
| `topology` | Shows your processor and the core groups it has. | not needed | Nothing. |
| `init` | Creates a configuration to start from, with every rule switched off. | refused | Writes that one file. One that is there already is left as it is. |
| `validate [FILE]` | Checks a configuration and shows which cores each rule comes to. | not needed | Nothing. |
| `run [FILE]` | Places programs as the configuration says until Ctrl+C, then puts everything back. | required | The cores and priority of running programs, while it runs. |
| `status` | Says whether corelane is running, installed and validly configured. | shows more | Nothing. |
| `doctor` | Looks for what is in corelane's way, and says what to do about it. | shows more | Nothing. |
| `reset` | Puts back what a corelane that crashed or was killed left changed. | required | Puts back, and changes nothing else. |
| `install` | Copies corelane to `C:\Program Files\corelane` and starts it at every sign-in. | required | That folder and a sign-in task. |
| `uninstall` | Removes what `install` put in place. | required | Removes the task, the programs and corelane's own files. |
| `verify [FOLDER]` | Checks a downloaded release against its signed manifest. | not needed | Nothing. |

"Shows more": from an administrator terminal, `status` also lists what corelane has on record as changed and not put back, with the last lines of the log, and `doctor` counts those changes. Where they could not find something out, they say so instead of guessing.

## The configuration file

Without `FILE`, `validate` and `run` use `%APPDATA%\corelane\config.toml`: the file `init` creates, and the one the installed corelane reads. To use another, name it:

```powershell
.\corelane validate D:\shared\friend.toml
.\corelane run D:\shared\friend.toml
```

`%APPDATA%` belongs to the account the terminal runs as. If you open an administrator terminal with another account's password, corelane looks in that account's folder; name your file in full then. [Configuration](configuration.md) describes every setting, and [what `validate` prints](configuration.md#checking-a-file).

## What `run` prints

It places the programs that are already running, then each program as it starts, and says what it does:

```console
> corelane run
corelane is running and has looked at 385 processes. Press Ctrl+C to stop.
game.exe (25116): CPUs 0-15 (rule on line 12)
game.exe (25116): priority above-normal (rule on line 12)
[background] applies from now on
browser.exe (9120): CPUs 16-31 (background)
```

Ctrl+C puts everything back; so does closing the terminal window, signing out or shutting down. corelane in the notification area writes the same lines to [its log](how-it-works.md#the-log).

## One corelane at a time

Only one corelane places programs: the one in the notification area, or one `corelane run`. A second one refuses to start, and `reset` refuses while one is running. `install` and `uninstall` ask the corelane in the notification area to leave, but they cannot ask a `corelane run` in a terminal: stop it with Ctrl+C first. The commands that only look (`topology`, `validate`, `status`, `doctor`, `verify`) work at any time.

## Installing, and the installed copy

- `install` needs `corelane.exe` and `corelane-tray.exe` next to each other. The sign-in task is for the account that runs `install`, so run it as yourself.
- Running `install` again, from the folder of a newer release, puts the newer corelane over the older one. See [Updating](releases.md#updating).
- `uninstall` leaves your configuration where it is. It also keeps `C:\ProgramData\corelane`, and says so, if changes are still on record there: run `reset`, then `uninstall` again.

`install` does not put corelane on the `PATH`. After it, the unzipped folder is no longer needed; call the installed copy by its full path:

```powershell
& "C:\Program Files\corelane\corelane.exe" status
```

## The icon and its menu

corelane in the notification area has no terminal. Its icon in the notification area shows what it is doing:

| Icon | Meaning |
| ---- | ------- |
| Three bars | Programs are being placed. |
| Two upright bars | Paused: everything is put back, and nothing is placed until you resume. |
| A square | Not running. The menu says why. |

The menu opens with either mouse button. Its first line shows the version and the state.

- **Pause** and **Resume** get corelane out of the way for a while without closing it.
- **Reload configuration** reads the file again. A file with a problem is not taken: the configuration in use stays in use, and the problems are shown.
- **Edit configuration** opens the file in your editor, [without corelane's administrator rights](how-it-works.md#why-it-needs-administrator-rights).
- **Show recent activity** shows the last lines of the log.
- **Start** and **Why is it not running?** take the place of Pause and Reload while corelane is not running.
- **Exit** puts everything back and leaves.

[Hotkeys](configuration.md#hotkeys) can pause and reload from inside a game.

## `topology --dump`

`.\corelane topology --dump` prints the processor's layout as plain text, for an issue or for [adding your processor to the tests](../CONTRIBUTING.md#contributing-your-processors-layout). It holds the processor's name and one line for each logical processor (its numbers, its core, its efficiency class and its cache), nothing else:

```console
> corelane topology --dump
corelane-topology 1
name AMD Ryzen 9 9950X3D 16-Core Processor
# cpu <cpu-set-id> <group> <index> <core> <efficiency-class> <l3-domain> <l3-kib>
cpu 256 0 0 0 0 0 98304
cpu 257 0 1 0 0 0 98304
```

and so on, to the last logical processor.

## Exit codes

| Code | Meaning |
| ---- | ------- |
| 0 | The command did what it was asked. |
| 1 | It could not, or it found something for you to do (see below). |
| 2 | The command line could not be understood. |

Code 1 also means: `validate` found problems in the file; `doctor` listed something under "To put right"; `reset` could not put everything back, and can be run again; `uninstall` had to leave something behind; `verify` could not confirm the download ([details](releases.md#checking-a-download-with-corelane)). `status` gives 0 whatever it finds: its answer is in what it prints.
