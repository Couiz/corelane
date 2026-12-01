# How it works

corelane runs with administrator rights and changes other programs. This page says what it changes, how it takes that back, and what it keeps on your PC, so you can decide before you let it.

## What it changes

On a program, two things and nothing else:

- **The cores it prefers.** Windows calls these the program's default CPU Sets: it keeps the program on those cores, but may still use others when it has to. corelane never sets a hard affinity mask, because that could not be undone in full ([why](configuration.md#cpu-sets-not-affinity-masks)).
- **Its priority**, only where a rule has `priority`, and never above `above-normal`.

Both belong to the running program. They are stored nowhere and are gone when the program exits, so restarting a program always clears them.

Which programs: the ones a rule matches, what a game starts, and, with `[background]`, the rest of your own programs except [those it never moves](configuration.md#background). A program Windows will not let corelane open is left as it is.

On your PC: [its own files](#where-its-files-are) and, once installed, a task that starts it at sign-in. It changes no registry setting, power plan or BIOS option, installs no driver or service, makes no network connection and has no telemetry.

## How it notices programs

Windows tells corelane the moment a program starts or exits, so corelane has nothing to do while nothing happens. It takes a few megabytes of memory and needs no runtime installed.

Those reports can get lost, so corelane does not rely on them alone. It looks over every running program when it starts, whenever Windows says reports were dropped, and every 30 seconds in any case.

It asks for each setting once. If you or another tool then give a program other cores, corelane does not fight over it.

## Undo

Every change follows three rules:

1. **Write down, then change.** Before a program is touched, a record on disk says what it had and what it is about to get. If corelane dies at any moment, the record names everything it could have left behind.
2. **Put back only what is still corelane's.** A setting is put back only if the program still has exactly what corelane gave it. If you or another program changed it since, it stays as it is.
3. **Remember the original.** When corelane changes a setting it had already changed, after a reload for example, what is put back in the end is still what the program had before the first change.

Everything is put back when you pause or exit, press Ctrl+C in `corelane run`, sign out or shut down. Background programs get their cores back when the last game is gone. A reload changes only what differs between the old configuration and the new one.

If corelane crashed or was killed, the record is still there. The next corelane to start puts back what is on it before doing anything else, and `corelane reset` does the same without starting corelane:

```console
> corelane reset
Put back 3 settings of 2 programs.
```

The limits:

- **The same value from someone else.** corelane knows its own setting by its value. If another program gives a program exactly the cores corelane gave it, corelane cannot tell the difference and puts the original back.
- **A gap between looking and changing.** Windows cannot compare and change in one step, so a change another program makes in the instant between the two is overwritten.
- **What Windows refuses** stays on record. A running corelane tries again every 30 seconds, and `corelane reset` each time it is run.
- **A record that cannot be read** is set aside as `journal.damaged`, and nothing is put back from it. The programs it named keep what they have until they are restarted.

## Why it needs administrator rights

For two reasons: Windows reports program starts and exits only to administrators, and the record that undo depends on has to be where only administrators can write ([below](#an-unsafe-data-folder-is-refused-not-repaired)).

What keeps those rights from reaching further:

- **Sign-in.** `install` registers a task that starts corelane with administrator rights when you sign in, without asking each time. It is for the account that installed it, and runs only while that account is signed in.
- **The program folder.** Whoever could replace a program in `C:\Program Files\corelane` would have administrator rights at your next sign-in. So corelane makes that folder one that only administrators can change, and refuses to install into one that is not.
- **What you open from the menu.** Edit configuration starts your editor without corelane's rights. Where that cannot be had, the file is not opened, and corelane says where it is.
- **Your configuration** is read as untrusted text. Nothing in it is run: all it can do is place programs on cores, set a priority and claim hotkeys ([more](configuration.md#sharing-a-configuration)).
- **Other programs** are opened with the narrowest rights that do the job, which is also what anti-cheat software is least likely to object to.

## Where its files are

| Where | What | Who can read it |
| ----- | ---- | --------------- |
| `C:\Program Files\corelane` | `corelane.exe` and `corelane-tray.exe` | Everyone. Only administrators can change it. |
| `C:\ProgramData\corelane` | The record of changes and the log | Administrators only. |
| Task Scheduler | A task named `corelane` that starts it at sign-in | |
| `%APPDATA%\corelane\config.toml` | Your configuration | You. With administrator rights corelane only reads it; `init`, which creates it, refuses to run with them. |

`uninstall` removes the first three and leaves your configuration.

## The log

corelane in the notification area writes what it does to `C:\ProgramData\corelane\log.txt`: one line for each thing, with the date and time, saying what [`corelane run` prints](commands.md#what-run-prints) in a terminal.

- It names the programs you run, so only administrators can read it.
- It is kept to about a megabyte, with the megabyte before that in `log.old.txt`.
- **Show recent activity** in the menu shows its last lines, and so does `corelane status` from an administrator terminal.

`corelane run` writes no log: what it does is in its terminal.

## An unsafe data folder is refused, not repaired

corelane acts on its record with administrator rights, so whoever can write to the record can have corelane change programs for them. And Windows lets any user create a folder in `C:\ProgramData`: a folder named `corelane` may have been put there by someone else, set up as they liked.

So corelane uses its data folder only if it belongs to Administrators or SYSTEM, lets nobody else in, and holds no file that does. That is how corelane creates it. A folder that fails is never repaired: whoever could write to it may have left anything in it, and may still have a file in it open. corelane refuses to start, says why, and makes a new folder once you have [deleted the old one](troubleshooting.md#corelane-says-its-data-folder-cannot-be-trusted).

## Game Mode and parked cores

A parked core is one Windows keeps work off while it can. On a Ryzen 9 X3D, two things do this together while a game runs: Windows' Game Mode, and the 3D V-Cache Performance Optimizer, a service AMD installs for these processors. They park the cores with less cache, so the game lands on the V-Cache cores, and so does everything else that is open. That is the top row of the picture in the README. Game Mode alone parks nothing.

corelane leaves both alone, and they get in its way: a program corelane places on a parked core may not get to run there, so background programs can end up back on the game's cores. Switch Game Mode off in **Settings > Gaming > Game Mode**. It is a setting of your Windows account, and it is on until you turn it off. AMD's service can stay.

With Game Mode off, no game has the other cores parked for it any more, so a game gets the V-Cache cores only if a rule gives them to it.

`corelane doctor` reports all three parts. On a PC where they are out of corelane's way:

```console
Game Mode is off for the account this runs as.
AMD 3D V-Cache Performance Optimizer is running.
No CPUs were parked when Windows was asked.
```
