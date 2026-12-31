# Commands

Commands are typed in PowerShell, in the folder that holds corelane: `.\corelane status`. Each one explains itself with `--help`, as in `.\corelane run --help`.

| Command | What it does | Administrator terminal | What it changes |
| ------- | ------------ | ---------------------- | --------------- |
| `topology` | Shows your processor and the core groups it has. | not needed | Nothing. |
| `init` | Creates a configuration to start from, with every rule switched off. | refused ([with one exception](#the-configuration-file)) | Writes that one file. One that is there already is left as it is. |
| `validate [FILE]` | Checks a configuration and shows which cores each rule comes to. | not needed | Nothing. |
| `run [FILE]` | Places programs as the configuration says until Ctrl+C, then puts back what it changed. | required | The cores and priority of running programs, while it runs. |
| `status` | Says whether corelane is running, whether its programs and a task by its name are in place, and whether your configuration is valid. | shows more | Nothing. |
| `doctor` | Looks for what is in corelane's way, and says what to do about it. | shows more | Nothing. |
| `reset` | Puts back what a corelane that crashed or was killed left changed. | required | Puts those settings back, stops the listening for process starts it left going, and sets aside a record it cannot read. |
| `skin` | Makes and checks [skins](#skins), which say what the icon and the core map look like. | `skin new` is refused, like `init` | `skin new` writes one file, `skin folder` makes the folder if it is missing. |
| `install` | Copies corelane to `C:\Program Files\corelane`, or wherever Windows keeps programs, and starts it at every sign-in. | required | That folder and a sign-in task. |
| `uninstall` | Removes what `install` put in place. | required | Removes the task, the programs and corelane's own files, and puts back what is still on record. |
| `verify [FOLDER]` | Checks a downloaded release against its signed manifest, and says what else is in the folder. | not needed | Nothing. |

"Shows more": it takes an administrator terminal to read corelane's data folder. From one, `status` also lists what corelane has on record as changed and not put back, with the last lines of the log, and `doctor` counts those changes. Where they could not find something out, they say so instead of guessing.

## The configuration file

Without `FILE`, `validate` and `run` use `%APPDATA%\corelane\config.toml`: the file `init` creates, and the one the installed corelane reads. To use another, name it:

```powershell
.\corelane validate D:\shared\friend.toml
.\corelane run D:\shared\friend.toml
```

`%APPDATA%` belongs to the account the terminal runs as. If you open an administrator terminal with another account's password, corelane looks in that account's folder; name your file in full then. [Configuration](configuration.md) describes every setting, and [what `validate` prints](configuration.md#checking-a-file).

`init` writes to a folder of your own, so it is refused in a terminal that was elevated. Where every terminal has administrator rights, as with User Account Control switched off or under the built-in Administrator account, there is no other kind, and `init` works in any of them.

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

Ctrl+C puts everything back, and corelane then says `corelane has stopped.` If Windows refused a setting, an error after that says how many stay on record for `reset` to try again. Closing the terminal window, signing out and shutting down put things back too, in the few seconds Windows allows for it. corelane in the notification area writes the same lines to [its log](how-it-works.md#the-log).

With a configuration it cannot use, `run` places nothing, but it still puts back what an earlier corelane [left changed](how-it-works.md#undo).

## One corelane at a time

Only one corelane places programs: the one in the notification area, or one `corelane run`. A second one refuses to start, and `reset` refuses while one is running. `install` and `uninstall` ask the corelane in the notification area to leave, but they cannot ask a `corelane run` in a terminal, and refuse while one runs: stop it with Ctrl+C first. `uninstall` has removed the sign-in task by then, and says so. The commands that only look (`topology`, `validate`, `status`, `doctor`, `verify`) work at any time.

## Installing and updating

`install` needs `corelane.exe` and `corelane-tray.exe` next to each other. Keep them in a folder with nothing in it that does not come with the release ([why](releases.md#what-else-is-in-the-folder)). The sign-in task is for the account that runs `install`, so run it as yourself.

```console
> corelane install
corelane is installed in C:\Program Files\corelane and starts whenever you sign in.
It is running now: look for its icon in the notification area.
```

Running `install` again, from the folder of a newer release, puts the newer corelane over the older one ([Updating](releases.md#updating)):

- **Both programs or neither.** If an older program cannot be moved out of the way, because another program has it open and will not let go, both stay as they were. A later step that fails is taken back, or `install` says which program is where.
- **An older program that is still running** is moved out of the way all the same, as a rule to `C:\Program Files\corelane.old`, and goes when Windows is next started. `install` says where it is, and if Windows did not take that order: then delete the file yourself later.
- **corelane is away for a moment only.** It is asked to leave once the new programs are copied and everything else is found in order. If installing fails after that, `install` says what is in place by then, asks the task to start corelane again, and says whether it saw it start; from a folder it cannot trust, it starts nothing. Put right what it reports, then run `install` again.
- **A program folder that others than administrators can change** is not installed into, and `install` [removes a sign-in task](how-it-works.md#why-it-needs-administrator-rights) that starts corelane from it, or says that it could not.

`install` does not put corelane on the `PATH`. After it, the unzipped folder is no longer needed; call the installed copy by its full path:

```powershell
& "$env:ProgramFiles\corelane\corelane.exe" status
```

## Removing

`uninstall` removes the sign-in task first, so that nothing starts corelane with administrator rights from then on, whatever it finds next. If it cannot, it stops there. Then it stops corelane, which puts everything back, and removes the programs and corelane's own files in `C:\ProgramData\corelane`. Your configuration stays where it is.

```console
> corelane uninstall
corelane no longer starts when you sign in, and its programs are removed.
Your configuration is yours and stays where it is.
```

Changes that are still on record, because a corelane was ended without the chance to put them back, `uninstall` puts back itself before it removes the programs. It also stops the listening for process starts that such a corelane left Windows with. What stays, it says:

- **A change that cannot be put back** keeps the record and the programs. `reset` tries again, and then `uninstall` removes the rest.
- **A record that cannot be read** stays, as `journal`, and so does one that was [set aside](how-it-works.md#undo) as `journal.damaged` earlier. The programs go, and what a readable record of today lists is put back all the same.
- **A program that is still in use**, such as the installed `corelane.exe` when it is the one doing the removing, is moved, as a rule to `C:\Program Files\corelane.old`, and goes when Windows is next started, unless `uninstall` says that Windows did not take that order. The folder for the programs goes at once, if nothing else is in it or uses it.
- **A program folder that others than administrators can change** is left exactly as it is: what is in such a folder is not corelane's to remove.

[Troubleshooting](troubleshooting.md#installing-and-removing) says what to do about each.

## The icon and its menu

`corelane-tray.exe` does what `corelane run` does, without a terminal. `install` has Windows start it at sign-in; you can also start it yourself and allow it to make changes. Its icon in the notification area shows what it is doing:

| Icon | Meaning |
| ---- | ------- |
| Three horizontal bars | Starting, or waiting for a fresh reading. |
| Bars | Total load of each core, in the same order and at the same height as on the core map. A light taskbar gets darker shades of the same colours. The upper row is the cache or P cores, the lower row the other cores. Similar cores share a single row. On a small icon, neighbours share a bar when there are more than eight cores in a row. |
| Stripe | A [main program](configuration.md#main) is running, such as a game. The solid part shows the minimum share of its CPU time in the row its rule puts it in, also if the rule names only some cores of that row. If it names cores in both rows, or there is only one, it shows the program's share of busy time. A checkerboard fills the remainder. Diagonal ticks mean the time is unavailable. |
| Dashed baseline | A live alert on that row. Rest the pointer on the icon to read it. |
| Two upright bars | Paused: everything is put back, and nothing is placed until you resume. |
| A square | Not running. The menu says why. |

Left-click the icon to open the core map. It is laid out like a classic music player, as a stack of small windows. What it looks like is up to its [skin](#skins):

- **CORELANE** shows the running [main program](configuration.md#main), such as a game, where a player has the song, and the load of the whole processor where it has the time. The small bars under that are all cores at once. Its displays [show something else](#what-the-displays-show) when you click them. During a pause it says **Paused** and nothing about a main program, and the bars go on showing the load of the cores. A main program is called by its file, such as **HADES2.EXE**. A name too long for its display ends in dots. The number below is what the program takes of the threads Windows runs it on, and on the display beside it are their numbers, as in Task Manager and in [`cores`](configuration.md#cpu-numbers): **46% of threads 0-15**. A long list becomes their count. **main program** lights while one is running.

  Without a main program, the title is the program you are working with, and **in focus** lights. It has the name the program gives itself, as in Task Manager, such as **Visual Studio Code**. Click it for the name of its process, **Code.exe**, or for both. The name comes from the file of the program on a drive of this computer. The file of a program with a `main = true` rule is never read for it. It is counted with every process of the same file, such as all tabs of a browser. corelane does nothing to it. It is only looked at while the map is open. Windows does not count which program ran on which thread, so the number is for all of the threads together, and they are the ones its CPU Sets and its hard affinity allow, not proof of where it ran.
- **V-CACHE CORES** and **FREQ CORES**, which are the groups `cache` and `freq` of the configuration, or **P CORES** and **E CORES** on a hybrid processor, show the mean load of the group in the last second as a number, and the load of each core as a bar. The number under a bar is the number of that core, counted from 0 over the whole processor. Task Manager and the configuration count logical processors instead, so where every core has two of them, core 3 is CPUs 6 and 7 there.
- **ALERT** is there only while corelane can put something right. It says what is wrong and has the key that does it. If that failed, it says why until you close the map, also when there is no key any more.

The keys do the same as the menu of the icon:

| Key | What it does |
|---|---|
| ▶ | Resumes after a pause, or starts again after corelane stopped. It is held down while corelane is running. |
| ⏸ | Pauses: every program gets back the cores it had before corelane changed them. It is held down during a pause, and then resumes. |
| ⏏ | Opens the configuration in an editor. corelane reads it [when you save it](#the-menu). |
| **LOGS** | Shows and hides [what went wrong](#logs). The lamp is lit while it shows, and orange when something went wrong that you have not seen there. |
| **CORES** | Shows and hides the windows of the cores, until corelane is started again. The lamp is lit while they show. |
| The pin beside the cross | [Keeps the map on the screen](#keep-the-core-map-on-the-screen), or lets it close again. It is lit while the map is pinned. |

The bars show total load in physical core order, the way Winamp's spectrum analyser showed music: with a cap that hangs in the air for a moment after a bar drops. While the map is open, its bars move about 30 times a second and those of the icon at most ten times. While it is closed, or pinned over a game, the icon changes once a second. Behind a game that fills the main screen it changes only when corelane pauses, goes on or stops, because nobody sees it. During a pause only the map has bars. During a live alert, the bars of that row turn orange, or dark brown in the icon on a light taskbar. A pause mark means every logical processor on that core is parked. The line of numbers says whose cores they are. **MAIN** lights the cores where Windows allows the main program and its children to run, and **BACKGROUND**, in another colour, those that the CPU Sets of the programs corelane moved out of its way allow. A core is lit if one of its threads is allowed. Without a main program, **IN FOCUS** lights those of the program you are working with. A program that may run on every core lights none, and a group nobody is held to just says **CORE**. A program can also be held to some by a hard affinity that something else has set, such as a shortcut or the program that started it. corelane never sets one, but the threads and the marks of the main program and of the one in focus go by it as well. Where there are too many cores for numbers, they are blocks. The stripes of **Extra apps** and **Extra main** show unexpected defaults on the other bank. All of these show permission, never execution. Cores that managed apps may share with the main program, as `free` allows beside `cores = "2-15"`, are not marked for them.

When an alert and the **Extra** marks agree, the window **ALERT** opens under the cores. **Move** or **Keep** asks corelane to apply the configured cores again to the programs with those marks. It checks what Windows reports back, then measures again. If it cannot confirm the change, the map and recent activity say why. The change is [undone like any other](how-it-works.md#undo).

An alert with nothing to press, such as parked cores, only turns the bars orange. Rest the pointer on the icon to read what it is. An alert that is over leaves nothing behind.

Use Tab or Shift+Tab to move, Enter or Space to select, and Escape or the cross in the corner to close.

### Logs

**LOGS** opens a window at the bottom of the map with the time and the reason of what went wrong since corelane was started: a configuration that was not read, with the line of the first problem, a start that failed, a hotkey that another program has, a skin that cannot be used, a repair that was not confirmed. It also says when corelane began to run and when the configuration was read again, so after saving it you see that it took. The newest is at the top, and there is room for a few. Something from another day has the day in front.

Everything else corelane did, such as which program it placed where, is only in the [log](how-it-works.md#the-log).

### What the displays show

As in the player, a click on a display changes what it shows, and the next click changes it back or goes on to the next. Each goes by itself, and the map comes back the way you left it, also after a restart. Right-click a display to choose from a menu of all it can show.

| Click | It shows | Or |
|---|---|---|
| The title | The name of the program | The name of its process, such as **Code.exe**, and with one more click both. Its menu has both in full. A program that is only known by its file, such as a main program, has nothing to choose |
| The digits | The load of the whole processor | How long the program in the title has been running: minutes and seconds, and hours and minutes with an H between them from an hour on |
| The small chart | The load of each core now | The last minute: a line for each group of cores, a second for each pixel, the newest on the right. The second group has the colour of **BACKGROUND** |
| **main program** or **in focus** | What the title is | **background**: which other program takes the most, over the last three seconds, and how much of the whole processor that is |

The program named under **background** is neither the one in the title nor, while a main program runs, a child of a main one. All processes of the same file name count together. corelane only looks for it while the map is open and says it.

### Keep the core map on the screen

The core map closes when you click something else. Press the pin beside the cross and it stays, above all other windows and above a game. Pull it by any part without a key to where you want it, the displays included. It goes to an edge of the screen that is near. The icon and the cross still hide it, and it comes back pinned in the same place until corelane is started again. Turn **CORES** off to keep only the small window at the top, and **ALERT** while there is one.

While a game with a `main = true` rule is in front, clicks go through the map to the game, so press its keys before you play or after you switch away. A game in exclusive full-screen mode draws over every other window. If the map is not there, choose borderless or windowed mode in the game.

Windows has to put the map and the game together into one picture, which can cost a little latency or turn off variable refresh rate, depending on the graphics card. A picture that never changes can also wear an OLED screen.

### The menu

Right-click the icon for the menu. Its first line shows the version and the state.

- **Pause** and **Resume** get corelane out of the way for a while without closing it.
- **Reload configuration** reads the file again. You need it only to have the skin read too, or if the folder of the configuration did not answer: corelane notices within a few seconds when you save the file, and reads it by itself, also when it is not running because of that file. A file with a problem is not taken: the configuration in use stays in use. After saving, [**LOGS**](#logs) says what is wrong, and a notification if the core map is closed. After choosing this, a message does.
- **Edit configuration** opens the file in your editor, [without corelane's administrator rights](how-it-works.md#why-it-needs-administrator-rights).
- **Skin** changes [what the icon and the core map look like](#skins).
- **Show recent activity** shows the last lines of the log, and how to [read all of it](how-it-works.md#the-log).
- **Start** and **Why is it not running?** take the place of Pause and Reload while corelane is not running.
- **Exit** puts everything back and leaves.

[Hotkeys](configuration.md#hotkeys) can pause and reload from inside a game. corelane has them while it is running or paused, and gives them back while it is not running.

### Skins

Right-click the icon and choose one under **Skin**. The icon and an open core map change at once, and corelane remembers the choice.

- **corelane** is flat and quiet, and takes the least work to draw.
- **Classic** has the metal, the silver keys and the green and red bars of the music players of the late nineties, in the manner of Winamp.
- Those of your own follow, by the names of their files.
- **Large letters** changes between [two sizes](skins.md#size-of-the-letters) of the letters. It is grey in a skin whose letters have only one.
- **New skin** makes one that looks like the skin in use, puts it on and opens it in your editor.
- **Open skins folder** opens `%APPDATA%\corelane\skins`, where they are.

[Skins](skins.md) says how to change, share and add them. The same can be done in a terminal:

| Command | What it does |
| ------- | ------------ |
| `skin new [NAME] [--from SKIN]` | Creates a skin that looks like another one, or like corelane's own. |
| `skin check [SKIN]` | Says what is wrong with a skin, or with all of yours, and what is hard to read. `SKIN` is a name, or a file that ends in `.toml`. The exit code is 1 when a skin cannot be used. |
| `skin folder` | Prints where your skins are. |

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

Code 1 also means:

- `validate` found problems in the file.
- `doctor` listed something under "To put right".
- `run` could not put everything back when it stopped. That stays on record, and `reset` tries it again.
- `reset` could not put everything back, and can be run again; or a record is set aside as `journal.damaged`, so it cannot tell whether that was all.
- `uninstall` had to leave something behind. A program that goes when Windows is next started does not count.
- `verify` could not confirm the files the release names ([details](releases.md#checking-a-download-with-corelane)). What else the folder holds is in its report, and does not change the code.

`status` gives 0 whatever it finds: its answer is in what it prints.
