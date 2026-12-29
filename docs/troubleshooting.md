# Troubleshooting

Start with `.\corelane doctor`: it looks at the processor, your configuration, Game Mode and what corelane left behind, and says what to do. To see what corelane did lately, choose **Show recent activity** in its menu. Below, the common cases by what you see.

## Placing

### The other cores stay idle during a game

The likely cause is Game Mode with AMD's 3D V-Cache Performance Optimizer: together they park those cores while a game runs, so background programs are back on the game's cores ([why](how-it-works.md#game-mode-and-parked-cores)). `doctor` says under "Worth knowing" when both are on. Switch Game Mode off: **Settings > Gaming > Game Mode**.

### A game is not picked up

Recent activity shows a line such as `game.exe (25116): CPUs 0-15 (rule on line 12)` for every program corelane placed. If your game has none:

- **No rule matches it.** Find the name of its executable in Task Manager (the **Details** tab, while the game runs) and give it a rule: `name = "game.exe"`.
- **Another rule matches it first.** Rules are tried from top to bottom and the first match decides. Move the rule for the game up.
- **Its launcher was gone too soon.** A game rule covers what the game starts, but not if the launcher exits the moment it has started the real executable. Give that executable a rule of its own.
- **corelane has not read your change.** After saving, choose **Reload configuration**.

Then check the file with `.\corelane validate`.

### WSL, or another program without an executable file, is not placed

Windows makes a few processes itself, with no file behind them, such as `vmmemWSL`, the virtual machine of WSL 2. Give one a `name` rule, written as the **Details** tab of Task Manager shows it and without `.exe`: `name = "vmmemWSL"`. A `path` rule never matches such a process, and `[background]` never moves one ([more](configuration.md#programs-without-an-executable-file)).

A line with `could not set` in recent activity means the change was not made, and the reason is at the end of the line. For `Registry` and `MemCompression` it is that Windows refuses the change whoever asks. There is a line for each value that could not be set, and corelane does not ask again for the same one while it runs. It asks once more after a pause, and after a reload that asked for another value in between.

### A rule does nothing on this processor

The rule names a core group your processor does not have, such as `cache` on an X3D with V-Cache on every core. `validate` shows it as running "nowhere", with the reason:

```console
> corelane validate hybrid.toml
hybrid.toml is valid: 2 rules.

On AMD Ryzen 9 9950X3D 16-Core Processor:

  line  program    cores    runs on                notes
  2     game.exe   p-cores  nowhere                main; p-cores: every core has the same efficiency class
  8     other.exe  cache    CPUs 0-15 (cores 0-7)  main
```

`.\corelane topology` lists the groups you have. For a file that should work on several processors, give alternatives: `cores = ["cache", "p-cores"]` ([core groups](configuration.md#cores)).

### Background programs stay moved after the game has closed

A game counts as running until the last program it started is gone. Most often one of them is still there: a launcher's helper or a crash reporter, for example. End it in Task Manager. To keep it from holding the others back next time, give it a rule of its own above the game's rule: `name = "helper.exe"` with `cores = "all"`.

If recent activity has a line with `could not put back` instead, Windows refused. corelane tries again by itself; restarting that program clears it too.

### A program must be left alone

A program with a rule of its own is never moved as background, and `cores = "all"` leaves its cores as they are. That also suits something in your Steam library that is not a game. Put the rule above any other rule that would match the program: `name = "voicechat.exe"` with `cores = "all"`.

### Another tool is setting cores too

`status` and `doctor` say so when Process Lasso or CPU Set Setter is running. If both work on the same programs they undo each other's work. Use one at a time: exit the other tool, or choose **Exit** in corelane's menu.

### A hotkey does nothing

Another program has that key combination: corelane's menu shows the hotkeys it did get next to Pause and Reload. Choose another combination under [`[hotkeys]`](configuration.md#hotkeys), then **Reload configuration**.

Hotkeys also work only for corelane in the notification area, not for `corelane run`, and only while it is running or paused: while the icon is a square, the keys are back with your other programs.

## The core map

The map names the two groups after what the processor has there. **V-Cache cores** are the group `cache` of the configuration and **freq cores** the group `freq`. On hybrid processors it says **P cores** and **E cores** instead, also in the messages below.

### The core map says “Freq cores parked”

Windows parked one or more cores of the group the other programs were moved to. For a main program on the freq cores that is the other group, and the map says “V-Cache cores parked”. If you have an X3D processor, check [Game Mode and parked cores](how-it-works.md#game-mode-and-parked-cores). Run `corelane doctor` to check for AMD's optimizer.

### The core map says that a main program is on the other cores

For example “Hades II on freq cores”. At least 10% of its CPU time ran outside the group its rule gives it. Look for **Extra main** on the other group, and check the rule and any other tool that sets the program's cores.

### The core map says that something is on the main program's cores

For example “Render on V-Cache cores” during a game. Other work accounts for at least 20% of busy time on the main program's group. This can happen even next to a light game. A program is named only when its CPU time could not have fit on the other bank. Check its rule and any **Extra** marks. “Other work” means the counters could not identify a managed program. There is no such message while the configuration itself has other programs on that group, unless one that may use none of it is proven to.

### The core map says “Not held to its cores”

At least one process of the main program has no default CPU Sets, although its rule gives it some. Another program may have taken them back. Look in recent activity for a change Windows refused.

### The core map says “Uses both groups of cores”

Nothing is wrong. The rule of the main program names cores in both groups, as with `cores = "all"`, or does nothing on this processor. Two main programs in different groups say the same. There is no right place to compare with, so there is no check and no alert.

### The core map says “Freq cores too busy to tell”

The main program and the programs corelane moved have the cores they should, but the other cores were busy enough that the counters cannot show the main program's time stayed on its own. Windows counts busy time per core, not per program on each core, so corelane only shows the check when it can prove it. Nothing needs to change; the check returns when the other cores are quieter.

### The core map says “Placement unclear”

Wait for more samples. The main program may be idle, or Windows may have refused a reading. The counters can also leave several placements possible. A missing check alone does not establish a problem.

### The core map says “App assignments unknown”

The defaults of at least one managed program could not be read. The map hides its group’s assignment marks until it has a complete reading.

## Starting and stopping

### The icon is a square

corelane is not running. Choose **Why is it not running?** in its menu, put that right, then choose **Start**. The usual reasons: there is no configuration yet (`.\corelane init`), the configuration has a problem (`.\corelane validate`), or a `corelane run` is going in a terminal (Ctrl+C there).

### There is no icon after signing in

Look under the arrow for hidden icons in the taskbar first. If it is not there, `.\corelane status` says whether corelane is running, and whether its programs and a task by its name are in place. The sign-in task is for the account that ran `install`: if that was not you, run `.\corelane install` again as yourself.

### `init` says it must not run from a terminal that was elevated

`init` writes to your own settings, so it wants an ordinary PowerShell, not one opened as administrator. Run it there; `install` and `run` still need the administrator one.

### corelane says there is no configuration, but you made one

Your administrator terminal runs as another account, and corelane looked in that account's settings. Name your file: `.\corelane run C:\Users\you\AppData\Roaming\corelane\config.toml`.

### It says another corelane is running

Only one corelane places programs at a time. Choose **Exit** in the menu of the one in the notification area, or press Ctrl+C in the terminal where `corelane run` is going, then try again.

### corelane crashed, or you ended it in Task Manager

The programs it placed keep their cores until they are restarted or until corelane puts them back. Start corelane again, which puts them back first even if it then cannot run, or run `.\corelane reset` from an administrator terminal.

## Installing and removing

### SmartScreen warns when corelane starts

Releases are signed with corelane's own key, which Windows does not know, so SmartScreen may warn about a program it has not seen often. [Check the download](releases.md#checking-a-download-without-corelane); if it passes, choose **More info**, then **Run anyway**.

### `verify` says the folder also holds things the release does not name

Windows can make a program load what lies beside it, so a program started from that folder may run something that was not checked. Move the files of the release to a new folder, or take everything else out, and check again ([more](releases.md#what-else-is-in-the-folder)).

### `install` or `uninstall` says a program goes when Windows is next started

Windows would not remove that file yet, as it will not while the program is running. corelane moved it to the place the message names, as a rule in `C:\Program Files\corelane.old`, and Windows removes it at its next start: there is nothing for you to do. Only if the message says that Windows did not take the order, delete the file it names yourself, from an administrator terminal after a restart.

### `install` says that installing stopped part of the way

It names what is in the program folder now and any program left outside it, and says what became of the sign-in task and whether corelane was started again. Put right what it complains of, then run `.\corelane install` again.

### `install` says `C:\Program Files\corelane` cannot be trusted

Others than administrators can change that folder or something in it, and what is installed there is started with administrator rights. corelane installs nothing there, and removes the sign-in task if there is one ([why](how-it-works.md#why-it-needs-administrator-rights)); if it says it could not, run `.\corelane uninstall` first. Then choose **Exit** in corelane's menu if it is running, delete the folder from an administrator PowerShell, and install again:

```powershell
Remove-Item -Recurse "$env:ProgramFiles\corelane"
```

If the folder the message names is `corelane.old`, the task was not touched: delete that folder instead.

### `uninstall` left something behind

It says what, and why. The sign-in task is gone by then: it goes first, and if it cannot be removed, `uninstall` stops there and removes nothing.

- **The programs stay, "so that `corelane reset` is there to try again".** A change could not be put back. Run `.\corelane reset`, then `.\corelane uninstall` again.
- **`C:\ProgramData\corelane` is kept** because a record in it cannot be read: `journal`, the record of today, or `journal.damaged`, one [set aside earlier](#corelane-says-an-earlier-record-could-not-be-read). Restart the programs corelane had placed, or Windows. Then, if `uninstall` said "The folder can go with that file", delete the folder with the command [below](#corelane-says-its-data-folder-cannot-be-trusted). If it kept the programs for `reset` too, delete only `journal.damaged`, then run `reset` and `uninstall` again.
- **The program folder is left as it is** because it cannot be trusted. Delete it yourself, with the command above.
- **A folder is "empty, but in use".** A terminal has it as its current folder. Leave the folder there, then delete it.

## corelane's own files

### corelane says its data folder cannot be trusted

`C:\ProgramData\corelane` belongs to someone other than administrators, or lets someone else change it. corelane neither uses nor repairs such a folder ([why](how-it-works.md#an-unsafe-data-folder-is-refused-not-repaired)). The log goes with the folder, and programs corelane had placed keep their cores until they are restarted. Delete it from an administrator PowerShell, and corelane makes a new one:

```powershell
Remove-Item -Recurse "$env:ProgramData\corelane"
```

### corelane says its data folder cannot be used as it is

Someone other than administrators can read the folder, though not change it. That is what File Explorer leaves when you open the folder there and choose "Continue": an entry for your account. Nothing needs deleting. From an administrator PowerShell, the first command shows who the entry is for, and the second takes it away, with that name in place of `<who>`:

```powershell
icacls "C:\ProgramData\corelane"
icacls "C:\ProgramData\corelane" /remove:g <who> /T
```

### corelane says an earlier record could not be read

The record of its changes was damaged, and corelane set it aside as `C:\ProgramData\corelane\journal.damaged`. Nothing can be put back from it, so the programs it listed keep what corelane gave them until they are restarted. While the file is there, `reset`, `status` and `doctor` keep saying that there is no telling what is left, and `uninstall` keeps the folder.

Restart those programs; restarting Windows does it for all of them. Then delete the file from an administrator PowerShell:

```powershell
Remove-Item "$env:ProgramData\corelane\journal.damaged"
```

If `uninstall` names `journal` instead, or keeps the folder, see [above](#uninstall-left-something-behind).

## Asking for help

[Open an issue](https://github.com/Couiz/corelane/issues) with what `.\corelane doctor` printed and your `.\corelane topology --dump`, which holds the processor's name and core layout and nothing else.

The log helps too. It is `C:\ProgramData\corelane\log.txt`, readable from an administrator PowerShell:

```powershell
Get-Content "$env:ProgramData\corelane\log.txt" -Tail 40
```

Do not open its folder in File Explorer instead: Explorer offers to give your account access for good, and corelane then [refuses the folder](#corelane-says-its-data-folder-cannot-be-used-as-it-is).

Read it before you paste it: it names the programs you run, and the output of `doctor` and some log lines show the path of your configuration, which contains your account name. Replace what you would not post.
