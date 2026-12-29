# Configuration

One [TOML](https://toml.io) file says which programs run on which cores. It
can name cores by role instead of by number, so the same file works on a
different processor and can be shared.

`corelane init` creates yours, `corelane validate`
[checks one](#checking-a-file), and `corelane run` and `corelane-tray` apply
one until they are stopped.

## An example

```toml
# The game gets the cache cores.
[[rule]]
name = "game.exe"
cores = "cache"
main = true

# Everything else moves to the other cores while the game is running.
[background]
cores = "freq"
```

A longer one is in [`examples/corelane.toml`](../examples/corelane.toml), and
one for rendering, video editing and music in
[`examples/creative.toml`](../examples/creative.toml).

## Rules

Each `[[rule]]` table places the programs it matches. Rules are tried from top
to bottom, and the first one that matches a program decides where it runs.

| Key        | Value | Meaning |
| ---------- | ----- | ------- |
| `name`     | text  | The file name of the executable, such as `"game.exe"`, or the name of a [program that has none](#programs-without-an-executable-file). |
| `path`     | text  | The full path of the executable, such as `"**/steamapps/common/**"`. |
| `cores`    | text or a list of text | The [core group](#cores) or [CPU numbers](#cpu-numbers) to run on. Required. |
| `main`     | `true` or `false` | Whether this is a [main program](#main), which the others make room for. Default `false`. |
| `priority` | `"below-normal"`, `"normal"` or `"above-normal"` | The priority class to give the program. Left alone unless set. |

A rule has either `name` or `path`, never both.

### `name`

Compared with the file name of the executable, whatever folder it is in.
`?` stands for one character and `*` for any number of characters, so
`"shooter*.exe"` matches `shooter-win64.exe`.

A [program without an executable file](#programs-without-an-executable-file)
is compared by the name Windows has for it.

### `path`

Compared with the full path of the executable. `/` and `\` mean the same.

- `?` stands for one character and `*` for any number of characters within
  one folder or file name.
- `**` between separators stands for any number of folders, including none.
  End a path with `**` to cover everything in a folder.
- A path must be complete (`C:/Games/**`, `//server/share/**`) or begin with
  `**/` to match in any folder. `?:/Games/**` matches the folder on any drive.

In TOML, a backslash inside double quotes starts an escape sequence. Write
Windows paths in single quotes or with forward slashes:

```toml
path = 'C:\Games\**'
path = "C:/Games/**"
```

A [program without an executable file](#programs-without-an-executable-file)
has no path, and `path` never matches it.

### Letter case

`name` and `path` ignore case one character at a time, and never more loosely
than Windows does when it compares file names: `game.exe` matches `GAME.EXE`
and `żółw.exe` matches `ŻÓŁW.EXE`, but `ß` does not match `SS`. A few Greek
letters with an iota subscript are compared more strictly than Windows
compares them, and match only in the case they are written in.

### Programs without an executable file

Windows creates a few processes itself, with no executable file behind them,
and knows each only by a name. One of them is `vmmemWSL`, the virtual machine
of WSL 2: whatever runs inside WSL shows up as its processor time. A `name`
rule matches such a process by the name Windows has for it:

```toml
# The process of the WSL 2 virtual machine.
[[rule]]
name = "vmmemWSL"
cores = ["freq", "e-cores"]
```

This rule sets the CPU Sets of the virtual machine's process, as a whole:
corelane cannot place single Linux programs. Measured once, on a Ryzen 9
9950X3D with WSL kept busy on every virtual processor, the work inside WSL
ran on the CPUs the rule gave. Those are what Windows prefers, not a promise:
it [may still use others](#cpu-sets-not-affinity-masks) when it has to. Like
every rule, it
[changes nothing](#groups-a-processor-does-not-have) on a processor that has
none of its groups, and then writes nothing to the log either:
`corelane validate` shows which processors the rule comes to on yours.

- The name is compared like a file name, with the same wildcards and the same
  rules for [letter case](#letter-case). It has no `.exe` at its end, so
  write none. A pattern such as `"vmmem*"` matches these names as well.
- Write the name as Windows reports it. For `vmmemWSL` that is the name in
  the Details tab of Task Manager.
- `path` never matches such a process, because it has no path.
- [`[background]`](#background) never moves one, whatever session it is in.
  Only a rule of its own places it, or the rule of a [main program](#main) that
  started it.

Such a rule works like any other: what it changes is written to the log, and
put back when corelane pauses or stops. When the configuration is reloaded
without the rule, the next rule that matches the process applies to it, and
what no rule asks for any more is put back.

Windows does not let every one of these processes be changed. On Windows 11,
`vmmemWSL` accepts [CPU Sets](#cpu-sets-not-affinity-masks). `Registry` and
`MemCompression`, which Task Manager lists as "Memory Compression", have
names but refuse the change, and corelane says in its log that it could not
set their cores. `System` and `Secure System` have no name corelane can read,
so no rule can match them.

### `main`

`main = true` marks a program that the others make room for: a game, a
renderer, a video editor. It is what [`[background]`](#background) waits for.
`game = true` is its earlier name and means the same. A rule takes one of them.

- Such a rule also covers the processes the program starts, and what those
  start in turn: they get the same cores and priority, unless a rule of their
  own matches them. One rule therefore covers a launcher that starts the real
  executable, and a game together with its helpers.
- A main program counts as running until the last of those processes is gone. If one
  stays behind after you close it, the background stays where it was
  moved until that process exits too.
- What follows is said of a game, and holds for every main program. A process
  corelane has taken for a game's stays the game's for as long as it runs, also after the game that started it has exited. Pausing and
  resuming does not change that. Neither does reloading the configuration, as
  long as the program that was the game is still a game in it: the process is
  then placed as the new configuration places that game.
- corelane only takes a process for a game's if the game is still running
  when it learns of the process: a fraction of a second after the process
  starts, or when corelane itself starts, since it remembers nothing from one
  run to the next. A launcher that exits the moment it has started the real
  executable does not bring it along; give that executable a rule of its own.

### `priority`

Priorities above `above-normal` are not offered: a program that never yields
could starve the rest of the system from there.

`below-normal` reaches further than the rule says. Windows starts a program
at the priority of the program that starts it when that is below normal, so
whatever a program with `priority = "below-normal"` starts from then on
begins at below normal too. corelane takes that for a change of its own, and
keeps in mind what the program would have started with instead, which is
normal as a rule:

- A program whose own rule asks for `below-normal` keeps it, and gets the
  other back when everything is put back: when corelane is paused or stops.
- A program whose own rule asks for another priority gets that one, and goes
  back to what it would have started with, not to below normal.
- Every other program gets it back as soon as corelane sees the program, a
  fraction of a second after it starts. To keep what a program starts at the
  low priority as well, give those programs a rule that asks for it.

It does so only where it can tell that a program has the low priority from
corelane's change and from nothing else. One thing it cannot tell: a program
that a lowered program starts at below normal on purpose, or that lowers
itself the moment it starts, looks no different from one that only took the
priority over, and is treated like it. These keep the low priority until they
exit:

- a program whose starter had exited before corelane saw the program;
- what was started by a program that corelane could not put back when it was
  paused, or that an earlier corelane left lowered when it was stopped without
  the chance to clean up;
- what a program started in the moment before corelane put that program back
  itself;
- a program Windows will not let corelane look at or change.

## Background

The optional `[background]` table places every program that no rule matched.

| Key     | Value | Meaning |
| ------- | ----- | ------- |
| `cores` | text or a list of text | The [core group](#cores), [CPU numbers](#cpu-numbers) or [`free`](#free) to run on. Required. |
| `when`  | `"main-running"` or `"always"` | When programs are moved. Default `"main-running"`, whose earlier name `"game-running"` means the same. |

With `when = "main-running"`, background programs are only moved while a
program matched by a `main = true` rule is running. Afterwards corelane puts
back the cores each one had, if the program still has the cores corelane gave
it and Windows lets it. A configuration that asks for this but has no
rule for a main program is rejected, because the table would never do anything.

### `free`

`free` stands for the cores that no running main program has. Only
`[background]` takes it. With it, main programs can run in different places,
and the rest finds out where there is room:

```toml
[[rule]]
name = "game.exe"
cores = "cache"
main = true

[[rule]]
name = "video-editor.exe"
cores = "freq"
main = true

[[rule]]
name = "renderer.exe"
cores = "all"
main = true

[background]
cores = ["free", "24-31"]
```

| Running | Everything else |
| ------- | --------------- |
| the game | `freq` |
| the video editor | `cache` |
| the renderer | CPUs 24-31, because nothing is free |
| the game and the video editor | CPUs 24-31, for the same reason |
| none of them | where it was |

- No main program decides about another. Each runs where its own rule says.
- A core counts as taken as a whole, also if a main program has only one of
  its logical processors, as with `:no-smt`.
- A main program that is not restricted takes every core: one with
  `cores = "all"`, or with groups that do not exist on the processor.
- If nothing is free, the next entry of the list is tried. Without one,
  everything else has the cores it had at first.
- `free` is taken literally. While a game has CPUs 2-15, the first core is
  free too, although it shares the cache with the game. `free:no-core0`
  leaves it out.

Everything else moves only when a main program starts or exits and the free
cores change with it. `corelane validate` shows where it goes beside each main
program, and beside all of them at once if that is another place than beside
any one of them. It says so if that is fewer than four cores.

### What it never moves


Some programs are never moved by `[background]`, because moving them could
do more harm than good:

- programs in another session than yours, which are services and the programs
  of other users;
- everything in the Windows directory, such as the desktop compositor and the
  audio engine;
- anti-cheat services, game launchers and their helpers, the companions and
  overlays of graphics drivers, and the drivers of pen tablets by Wacom, Huion
  and XP-Pen, by their file names;
- [programs without an executable file](#programs-without-an-executable-file),
  such as the virtual machine of WSL 2, whatever session they are in;
- programs Windows will not let corelane look at or change.

A rule still applies to them, as far as Windows lets corelane look at and
change the program: `[background]` is cautious on its own account, and a rule
says what you want. To keep one more program out of the
background, give it a rule of its own with `cores = "all"`.

## Hotkeys

The optional `[hotkeys]` table names key combinations that work wherever they
are pressed, in a game included, while corelane is in the notification area.
`corelane run` in a terminal does not listen for them.

| Key      | Value | Meaning |
| -------- | ----- | ------- |
| `pause`  | text  | Pauses corelane, and has it go on when it is paused. |
| `reload` | text  | Reads the configuration again. |

```toml
[hotkeys]
pause = "Ctrl+Alt+F9"
reload = "Ctrl+Alt+F10"
```

A combination is `Ctrl`, `Alt`, `Shift` or `Win`, in any order, and then one
key: a letter, a digit, `F1` to `F24`, `Pause`, `ScrollLock`, `Insert`,
`Delete`, `Home`, `End`, `PageUp` or `PageDown`. Two kinds are refused, because
they are how people type:

- a key with nothing but `Shift`, or nothing at all. A hotkey needs `Ctrl`,
  `Alt` or `Win`; only `F13` to `F24`, which keyboards with spare keys can
  send, may stand alone or with `Shift`.
- `Ctrl` and `Alt` with a letter or a digit, unless `Win` is held too. To
  Windows that is the `AltGr` key, which types characters on many keyboards:
  `ą` on a Polish one, `@` on a German one.

Two more are refused because they would never fire: Windows lets a program
claim them, and then never tells it that they were pressed.

- `Ctrl` with `Pause` or `ScrollLock`, whatever else is held. While `Ctrl` is
  down, Windows takes either key for `Break`. Without `Ctrl` they are keys like
  any other: `Alt+Pause` works.
- `Ctrl+Alt+Delete`, which Windows keeps for itself.

`pause` and `reload` cannot have the same combination. Everything else is
yours to choose, so pick combinations nothing else needs.
While a hotkey is corelane's, no program sees that combination any more, the
one in front included: with `pause = "Ctrl+C"` you could no longer copy.
corelane has its hotkeys while it is running or paused. When it is not
running, they are back with your programs until it is started again.

A combination that another program or Windows itself has registered as a
hotkey of its own is left to it: corelane says so in its log, and the menu
shows the hotkeys it did get next to what they do.

## Cores

`cores` names a core group, and corelane works out which cores that is on the
machine it runs on.

| Group     | Meaning |
| --------- | ------- |
| `all`     | Every logical processor. |
| `cache`   | The cores with the largest L3 cache. On an X3D processor with one stacked-cache complex these are the V-Cache cores. |
| `freq`    | Every core that is not in `cache`. |
| `ccdN`    | The cores sharing L3 domain `N`, counted from zero. On AMD processors an L3 domain is a core complex. |
| `p-cores` | The cores in the highest efficiency class of a hybrid processor. |
| `e-cores` | Every core that is not in `p-cores`. |

Two modifiers can follow a group, in any order:

| Modifier    | Meaning |
| ----------- | ------- |
| `:no-smt`   | One logical processor per physical core. |
| `:no-core0` | Without the first physical core of the machine, where a lot of system work tends to land. It removes only that core: `freq:no-core0` is the same as `freq` on a processor whose first core is a cache core. |

`corelane topology` shows what each group is on your processor:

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

### CPU numbers

In place of a group you can name the CPUs themselves:

```toml
cores = "2-15"         # these fourteen
cores = "0-7,16-23"    # two ranges
cores = "4"            # a single one
```

They need the quotation marks, also in a list, and `:no-smt` and `:no-core0`
can follow them.

- The numbers are those of logical processors, as in Task Manager and in what
  `corelane topology` shows. **The [core map](commands.md#the-icon-and-its-menu)
  counts cores instead**, and most cores have two logical processors: `"2-15"`
  is its cores 1 to 7. `corelane validate` shows both.
- If the processor does not have every one of these CPUs, the entry does not
  exist there, like a group it does not have.
- They are not for a processor with more than one processor group, which has
  more than 64 CPUs.
- The same numbers mean other cores on another processor. For a file you
  share, name a group.

### Groups a processor does not have

A group only exists where it means something: `cache` and `freq` need cores
that differ in L3 size, `p-cores` and `e-cores` need more than one efficiency
class. A list gives alternatives, tried in order:

```toml
cores = ["cache", "p-cores"]
```

If none of the groups exists, the rule changes nothing about the programs it
matches on that processor, their `priority` included. corelane never
substitutes other cores for a group it cannot find. The programs of a
`main = true` rule still count as main programs there.

### What a group means on another processor

Groups describe how a processor is built, not how fast its cores are. Check
what a group means on your machine before relying on a configuration written
for another one:

- `freq` is "the cores with less cache", whatever they are: the full-speed
  second complex of a 9950X3D, but the efficiency cores of a hybrid processor
  whose efficiency cores have a smaller L3 or none.
- `e-cores` is everything below the fastest class on a processor with more
  than two efficiency classes.
- `ccdN` is counted in the order of the logical processors as Windows
  numbers them: `ccd0` is the L3 domain of the first one that has an L3
  cache.

### `all`

`cores = "all"` is no restriction: the cores of the program are left as they
are, and only the rule's `priority` applies, if it has one. It is useful for a
program that must be left alone, because a program with a rule of its own is
not background.

### CPU Sets, not affinity masks

Cores are given as Windows CPU Sets: the scheduler keeps the program on the
chosen cores but may still use others when it has to. What corelane sets is
the default for the whole program. A program that gives a thread of its own
CPU Sets, or an affinity mask, has said where that thread runs, and Windows
goes by that instead.

corelane can take a CPU Set back completely. There is no setting for a hard
affinity mask, because one cannot be undone in full: changing a program's
affinity also resets the affinity of each of its threads, and a program that
had pinned its own threads would not get that back. Some programs also refuse
an affinity change or behave badly under one.

## Checking a file

`corelane validate` reads a configuration without changing anything, and shows
what each rule comes to on the processor it runs on. Without a file it checks
your own configuration, the one `corelane init` creates.

```console
> corelane validate examples/corelane.toml
examples/corelane.toml is valid: 4 rules and a background rule.

On AMD Ryzen 9 9950X3D 16-Core Processor:

  line  program                 cores           runs on                  notes
  13    game.exe                cache           CPUs 0-15 (cores 0-7)    main
  21    **/steamapps/common/**  cache:no-core0  CPUs 2-15 (cores 1-7)    main
  27    encoder.exe             freq            CPUs 16-31 (cores 8-15)  priority below-normal
  34    voicechat.exe           all             CPUs 0-31 (cores 0-15)
  39    everything else         freq            CPUs 16-31 (cores 8-15)  while a main program is running
```

Problems are listed with their position, together rather than one per run (a
file with more than a hundred gets the first hundred and a count of the
rest):

```console
> corelane validate broken.toml
broken.toml: line 3, column 9: unknown core group 'vcache' (expected all, cache, freq, ccdN, p-cores, e-cores or CPU numbers such as 0-15)
broken.toml: line 4, column 12: 'priority' cannot be 'high'; expected below-normal, normal or above-normal
2 problems found; nothing in this file would be applied
```

The exit code is 0 for a valid file and 1 otherwise.

A few problems only show once another one is out of the way:

- A file that is not valid TOML, such as one with a quotation mark that is
  never closed or a key that is set twice, gets that one problem. Until it is
  put right there is no telling what the rest of the file says.
- A value with more than one thing wrong with it gets the first:
  `"Ctrl+Ctrl+Escape"` is told that `Ctrl` is named twice, and only the next
  time that `Escape` is no key corelane knows.
- That `[background]` waits for a main program no rule is for is held back
  while something else may be the reason. A rule with a problem of its own may
  be that one, and so may one in a table whose name corelane does not know; a key
  of `[background]` that it does not know may be `when`.
- What is past a [limit](#strictness-and-limits) is not looked at: the rules
  and the core groups beyond the most there may be, and all of a file that is
  too large.

## Sharing a configuration

A configuration is meant to be passed around. To keep one portable:

- Match games by `name`, or by a `path` that begins with `**/`. A path that
  starts at a drive only works for people who installed to the same place,
  and a path into your user folder also gives away your account name.
- Give alternatives for groups that not every processor has, such as
  `["cache", "p-cores"]`.
- Leave `[hotkeys]` out of a file you pass on, or say that it is there: which
  keys are free is different on every machine.

Run `corelane validate` on a file you received before using it. corelane
treats every configuration as untrusted: nothing in it is executed or
expanded, and it can do nothing but place programs on cores, set the
priorities listed above and claim the key combinations under `[hotkeys]`,
which `corelane validate` lists.

## Strictness and limits

- A key corelane does not know is an error, not something to skip. A typo
  never silently turns a setting off.
- A file with any problem is rejected as a whole.
- `schema = 1` at the top states which version of this format the file is
  written in. It is optional; a file without it is read as schema 1.
- The file must be UTF-8 and at most 1024 KiB, with at most 1024 rules. A
  pattern is at most 1024 characters, and a `cores` list at most 8 groups.
