# Troubleshooting

Start with `.\corelane doctor`: it looks at the processor, your configuration, Game Mode and what corelane left behind, and says what to do. To see what corelane did lately, choose **Show recent activity** in its menu. Below, the common cases by what you see.

## Placing

### The other cores stay idle during a game

Game Mode and AMD's 3D V-Cache Performance Optimizer are parking them, so background programs are back on the game's cores ([why](how-it-works.md#game-mode-and-parked-cores)). `doctor` says so under "Worth knowing". Switch Game Mode off: **Settings > Gaming > Game Mode**.

### A game is not picked up

Recent activity shows a line such as `game.exe (25116): CPUs 0-15 (rule on line 12)` for every program corelane placed. If your game has none:

- **No rule matches it.** Find the name of its executable in Task Manager (the **Details** tab, while the game runs) and give it a rule: `name = "game.exe"`.
- **Another rule matches it first.** Rules are tried from top to bottom and the first match decides. Move the rule for the game up.
- **Its launcher was gone too soon.** A game rule covers what the game starts, but not if the launcher exits the moment it has started the real executable. Give that executable a rule of its own.
- **corelane has not read your change.** After saving, choose **Reload configuration**.

Then check the file with `.\corelane validate`.

### A rule does nothing on this processor

The rule names a core group your processor does not have, such as `cache` on an X3D with V-Cache on every core. `validate` shows it as running "nowhere", with the reason:

```console
> corelane validate hybrid.toml
hybrid.toml is valid: 2 rules.

On AMD Ryzen 9 9950X3D 16-Core Processor:

  line  program    cores    runs on    notes
  2     game.exe   p-cores  nowhere    game; p-cores: every core has the same efficiency class
  8     other.exe  cache    CPUs 0-15  game
```

`.\corelane topology` lists the groups you have. For a file that should work on several processors, give alternatives: `cores = ["cache", "p-cores"]` ([core groups](configuration.md#cores)).

### Background programs stay moved after the game has closed

A game counts as running until the last program it started is gone, and one of them is still there: a launcher's helper or a crash reporter, for example. End it in Task Manager. To keep it from holding the others back next time, give it a rule of its own above the game's rule: `name = "helper.exe"` with `cores = "all"`.

### A program must be left alone

A program with a rule of its own is never moved as background, and `cores = "all"` leaves its cores as they are. That also suits something in your Steam library that is not a game. Put the rule above any other rule that would match the program: `name = "voicechat.exe"` with `cores = "all"`.

### Another tool is setting cores too

`status` and `doctor` say so when Process Lasso or CPU Set Setter is running. If both work on the same programs they undo each other's work. Use one at a time: exit the other tool, or choose **Exit** in corelane's menu.

### A hotkey does nothing

Another program has that key combination: corelane's menu shows the hotkeys it did get next to Pause and Reload. Hotkeys also work only for corelane in the notification area, not for `corelane run`. Choose another combination under [`[hotkeys]`](configuration.md#hotkeys), then **Reload configuration**.

## Starting and stopping

### The icon is a square

corelane is not running. Choose **Why is it not running?** in its menu, put that right, then choose **Start**. The usual reasons: there is no configuration yet (`.\corelane init`), the configuration has a problem (`.\corelane validate`), or a `corelane run` is going in a terminal (Ctrl+C there).

### There is no icon after signing in

Look under the arrow for hidden icons in the taskbar first. If it is not there, `.\corelane status` says whether corelane is running and installed. The sign-in task is for the account that ran `install`: if that was not you, run `.\corelane install` again as yourself.

### corelane says there is no configuration, but you made one

Your administrator terminal runs as another account, and corelane looked in that account's settings. Name your file: `.\corelane run C:\Users\you\AppData\Roaming\corelane\config.toml`.

### It says another corelane is running

Only one corelane places programs at a time. Choose **Exit** in the menu of the one in the notification area, or press Ctrl+C in the terminal where `corelane run` is going, then try again.

### corelane crashed, or you ended it in Task Manager

The programs it placed keep their cores until they are restarted or until corelane puts them back. Start corelane again, or run `.\corelane reset` from an administrator terminal.

## Installing and removing

### SmartScreen warns when corelane starts

Releases are signed with corelane's own key, which Windows does not know, so SmartScreen may warn about a program it has not seen often. [Check the download](releases.md#checking-a-download-without-corelane); if it passes, choose **More info**, then **Run anyway**.

### `uninstall` kept `C:\ProgramData\corelane`

The record there still lists changes that were not put back. Run `.\corelane reset`, then `.\corelane uninstall` again. If it says the record cannot be read, restart the programs corelane had placed and delete the folder with the command in the next entry.

### corelane says its data folder cannot be trusted

`C:\ProgramData\corelane` belongs to someone other than administrators, or lets someone else in. corelane neither uses nor repairs such a folder ([why](how-it-works.md#an-unsafe-data-folder-is-refused-not-repaired)). The log goes with the folder, and programs corelane had placed keep their cores until they are restarted. Delete it from an administrator PowerShell, and corelane makes a new one:

```powershell
Remove-Item -Recurse "$env:ProgramData\corelane"
```

## Asking for help

[Open an issue](https://github.com/Couiz/corelane/issues) with what `.\corelane doctor` printed and your `.\corelane topology --dump`, which holds the processor's name and core layout and nothing else.

The log helps too. It is `C:\ProgramData\corelane\log.txt`, readable from an administrator PowerShell:

```powershell
Get-Content "$env:ProgramData\corelane\log.txt" -Tail 40
```

Read it before you paste it: it names the programs you run, and the output of `doctor` and some log lines show the path of your configuration, which contains your account name. Replace what you would not post.
