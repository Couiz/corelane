# How it works

corelane runs with administrator rights and changes other programs. This page says what it changes, how it takes that back, and what it keeps on your PC, so you can decide before you let it.

## What it changes

On a program, two things and nothing else:

- **The cores it prefers.** Windows calls these the program's default [CPU Sets](https://learn.microsoft.com/windows/win32/procthread/cpu-sets): it keeps the program on those cores, but may still use others when it has to. corelane never sets a hard affinity mask: that could not be undone in full, and some programs refuse one ([why](configuration.md#cpu-sets-not-affinity-masks)).
- **Its priority**, only where a rule has `priority`, and never above `above-normal`.

Both belong to the running program. Windows stores them nowhere and they are gone when the program exits, so restarting a program always clears them. What is on disk is corelane's own [record](#undo) of what it changed.

A lowered priority spreads: Windows starts a program at the priority of the program that starts it when that is below normal. corelane writes that down as a change of its own and puts it back like one, as far as it can tell that the priority came from there. [Configuration](configuration.md#priority) says which programs that leaves out.

Which programs: the ones a rule matches, what a game starts, and, with `[background]`, the rest of your own programs except [those it never moves](configuration.md#background). A program Windows will not let corelane open is left as it is.

On your PC: [its own files](#where-its-files-are) and, once installed, a task that starts it at sign-in. It changes no registry setting, power plan or BIOS option, installs no driver or service, makes no network connection and has no telemetry.

## How it notices programs

Windows tells corelane the moment a program starts or exits, so in between corelane only waits. It takes a few megabytes of memory and needs no runtime installed.

Those reports can get lost, and Windows does not always say so. So corelane does not rely on them alone: it looks over every running program when it starts, when it sees that reports came faster than it could take them, and every 30 seconds in any case.

It asks for each setting once. If you or another tool then give a program other cores, corelane does not fight over it.

## Undo

Every change follows three rules:

1. **Write down, then change.** Before a program is touched, a record on disk says what it had and what it is about to get. If corelane dies at any moment, the record names everything it could have left behind.
2. **Put back only what is still corelane's.** A setting is put back only if the program still has exactly what corelane gave it. If you or another program changed it since, it stays as it is.
3. **Remember the original.** When corelane changes a setting it had already changed, after a reload for example, what is put back in the end is still what the program had before the first change.

Everything is put back when you pause or exit, press Ctrl+C in `corelane run`, close its terminal, sign out or shut down, as far as Windows lets it: the limits are below. For the last three, Windows gives a program only a few seconds, and what is not put back by then stays on record. Background programs get their cores back when the last game is gone. A reload changes only what differs between the old configuration and the new one.

If corelane crashed or was killed, the record is still there. The next corelane to start puts back what is on it before doing anything else, even one with no configuration it can use. `corelane reset` does the same without starting corelane, from an administrator terminal and with no corelane running:

```console
> corelane reset
Put back 3 settings of 2 programs.
```

The limits:

- **The same value from someone else.** corelane knows its own setting by its value. If another program gives a program exactly the cores corelane gave it, corelane cannot tell the difference and puts the original back.
- **A gap between looking and changing.** Windows cannot compare and change in one step, so a change another program makes in the instant between the two is overwritten.
- **What Windows refuses** stays on record. A running corelane tries again every 30 seconds, and `corelane reset` each time it is run.
- **A record that cannot be read** is set aside as `journal.damaged` in [corelane's data folder](#where-its-files-are), and corelane goes on with a new one. Nothing can be put back from it: the programs it listed keep what corelane gave them until they are restarted.

For as long as `journal.damaged` is there, corelane does not take the slate for clean. `corelane reset` puts back what it can and says that there is no telling what else is left, `status` and `doctor` say so too, and `uninstall` keeps the folder. corelane never deletes the file by itself: [delete it](troubleshooting.md#corelane-says-an-earlier-record-could-not-be-read) once those programs have been restarted, for instance after Windows was restarted.

## Why it needs administrator rights

For two reasons: Windows reports program starts and exits only to administrators, and the record that undo depends on has to be where only administrators can write ([below](#an-unsafe-data-folder-is-refused-not-repaired)).

What keeps those rights from reaching further:

- **Sign-in.** `install` registers a task that starts corelane with administrator rights when you sign in, without asking each time. It is for the account that installed it, and runs only while that account is signed in.
- **The program folder.** Whoever could replace a program in `C:\Program Files\corelane` would have administrator rights at your next sign-in. So corelane makes that folder one that only administrators can change, and refuses to install into one that is not. If a task is there already that starts corelane from such a folder, `install` removes it, as `uninstall` would, or says that it could not. With the task gone, corelane no longer starts when you sign in, until the folder is put right and `install` has run again.
- **Programs moved out of the way.** A program that is still running can be neither replaced nor removed, so `install` and `uninstall` move it to a folder next to the one for the programs, as a rule `C:\Program Files\corelane.old`. corelane makes that folder, too, one that only administrators can change, and uses it only if it finds it that way: a program that still runs with administrator rights must not lie where anyone else could replace it. `install` and `uninstall` remove what is in it once nothing uses it, and the folder with the last of it.
- **What you open from the menu.** Edit configuration starts your editor without corelane's rights. Where that cannot be had, the file is not opened, and corelane says where it is.
- **Your configuration** is read as untrusted text. Nothing in it is run: all it can do is place programs on cores, set a priority and claim hotkeys ([more](configuration.md#sharing-a-configuration)).
- **Other programs** are opened with the narrowest rights that do the job, which is also what anti-cheat software is least likely to object to.
- **The privilege to debug programs**, which an administrator holds switched off, is left as corelane finds it: corelane never switches it on for itself. A few processes Windows makes without an executable file, such as `vmmemWSL` for WSL 2, refuse to be opened without it. When a process refuses, corelane asks once more with the privilege on for that one call, on one thread, and only with the narrow rights it asked for the first time. If the process then turns out to have an executable file, corelane closes it again at once without reading or changing anything else, and it stays refused. Only a process without a file is kept open that way.

## Where its files are

| Where | What | Who can read it |
| ----- | ---- | --------------- |
| `C:\Program Files\corelane` | `corelane.exe` and `corelane-tray.exe` | Every user of this PC. Only administrators can change it. |
| `C:\Program Files\corelane.old` | A program that was still in use when it was replaced or removed, until Windows is next started | Every user of this PC. Only administrators can change it. |
| `C:\ProgramData\corelane` | The record of changes and the log | Administrators only. |
| Task Scheduler | A task named `corelane` that starts it at sign-in | — |
| `%APPDATA%\corelane\config.toml` | Your configuration | You. corelane only reads it, except for `init`, which creates it and [is refused](commands.md#the-configuration-file) in an elevated terminal wherever there is another kind. |

The first three paths are the usual ones: Windows says where programs and their data go. `uninstall` removes all of these but your configuration; what it has to keep, [it says](commands.md#removing).

## The log

corelane in the notification area writes what it does to `C:\ProgramData\corelane\log.txt`: one line for each thing, with the date and time, saying what [`corelane run` prints](commands.md#what-run-prints) in a terminal.

- It names the programs you run, so only administrators can read it.
- It is kept to about a megabyte, with the megabyte before that in `log.old.txt`.
- **Show recent activity** in the menu shows its last lines, and so does `corelane status` from an administrator terminal.
- To read all of it, open it from an administrator terminal, for example with `notepad C:\ProgramData\corelane\log.txt`. Do not open the folder in File Explorer: Explorer offers to give your account access for good, and corelane [refuses](#an-unsafe-data-folder-is-refused-not-repaired) a folder that lets in anyone but administrators.

`corelane run` writes no log: what it does is in its terminal.

## An unsafe data folder is refused, not repaired

corelane acts on its record with administrator rights, so whoever can write to the record can have corelane change programs for them. And Windows lets any user create a folder in `C:\ProgramData`: a folder named `corelane` may have been put there by someone else, set up as they liked.

So corelane uses its data folder only if it belongs to Administrators or SYSTEM, lets nobody else in, and holds no file that does. That is how corelane creates it. A folder that fails is never repaired. corelane refuses to start and says why:

- **If anyone else could change it**, there is no telling what was put in it, and they may still have a file in it open. [Delete it](troubleshooting.md#corelane-says-its-data-folder-cannot-be-trusted) from an administrator terminal, and corelane makes a new one.
- **If they can only read it**, they cannot have put anything in it, and nothing needs deleting. Explorer leaves the folder like that when you open it there and choose "Continue": it adds an entry for your account. corelane says so, and names the `icacls` commands that show the entry and [take it away](troubleshooting.md#corelane-says-its-data-folder-cannot-be-used-as-it-is).

## Game Mode and parked cores

A parked core is one Windows keeps work off while it can. Whether Windows may park cores is up to its power configuration, which corelane does not change:

- **The power plan** says what share of the logical processors of each NUMA node stays unparked (`CPMINCORES`); a desktop processor is usually one node. At 100%, [Microsoft documents](https://learn.microsoft.com/windows-hardware/customize/power-settings/options-for-core-parking-cpmincores), core parking is off. `powercfg /qh scheme_current sub_processor CPMINCORES` shows it.
- **Power profiles** put values of their own in the plan's place while they are in force, and may allow more parking than the plan or less. The one named `GameMode` is, [Microsoft documents](https://learn.microsoft.com/windows-hardware/customize/power-settings/configure-processor-power-management-options), in force while Game Mode is on and a game is being played. On a Ryzen 9 9950X3D with AMD's software installed, the plan says 100% and that profile 50%: Game Mode lets Windows park half of the processor during a game. `powercfg /queryprofile scheme_current profile_gamemode` shows it.
- **AMD's 3D V-Cache Performance Optimizer**, a service AMD installs for these processors, does not park cores as far as the code of one version (1.0.0.12) was read; it was not watched at work. What was read has AMD's driver told which half of the processor ranks first: the V-Cache cores for a game. So the cores that are parked may be the others, and the game may then land on the V-Cache cores along with everything else that is open. That is what the top row of the picture in the README shows.

Parked cores get in corelane's way: a program corelane places on a parked core may not get to run there, so background programs can end up back on the game's cores. Where the plan says 100% and the `GameMode` profile allows parking, switching Game Mode off takes that profile out of force: **Settings > Gaming > Game Mode**. It is a setting of your Windows account, and it is on until you turn it off. AMD's service can stay. Other profiles can still allow parking, such as Battery Saver's on battery power, and so can `CPMINCORES1` for the cores of the second efficiency class of a hybrid processor; `doctor` reads neither. Where the plan itself allows parking, cores may be parked with Game Mode off too, and with Game Mode on the profile's value holds during a game instead, which may allow more parking or less.

With Game Mode off and the plan at 100%, the `GameMode` profile no longer lets Windows park the other cores for a game, and Windows runs a game where it sees fit unless a rule asks for the V-Cache cores. A rule asks: a game that places its own threads [keeps its say](configuration.md#cpu-sets-not-affinity-masks).

`corelane doctor` reads all of this: Game Mode, AMD's service, the plan's share and the profile's for the power supply in use (and for a plan on record as laid over the active one, the power mode chosen in Settings), and which CPUs are parked. On a processor with `cache` and `freq` cores it also shows the scheduling classes Windows gave each; Windows does not document what those mean, and the report says that preferring the higher ones is an assumption. It advises under "Worth knowing" only what follows from the power configuration, and suggests switching Game Mode off only where the plan itself switches parking off. On the Ryzen 9 9950X3D above, with Game Mode off:

```console
Game Mode is off for the account this runs as.
AMD 3D V-Cache Performance Optimizer is running.
Under the active power plan on AC power, the minimum share of the CPUs of each NUMA node to keep unparked (CPMINCORES) is 100%, which switches core parking off. Under that plan, Windows' power profile named GameMode puts 50% in its place, which allows core parking while that profile is in force.
Windows gave the CPUs of `freq` the higher scheduling classes when it was asked: 8-14, against 0-7 for `cache`. What a scheduling class means is not documented; that Windows prefers the CPUs with the higher ones is an assumption.
No CPUs were parked when Windows was asked.
```

Where the registry holds no value for the profile, `doctor` says so and concludes nothing from it: Windows may go by a value it keeps elsewhere, and `powercfg /queryprofile` asks it directly.
