# Main programs: corelane for more than games

The four steps are built. What is left is at the end.

corelane keeps other programs out of the way of a game. The same helps
somebody who renders in Blender, cuts video or makes music. The engine hardly
knows what a game is: to it, a game is a program that the rest makes room for.
What tied corelane to games was the words, one fixed place for the rest, and a
core map that expected the program on the upper group.

## What a configuration can say

```toml
# Games on the V-Cache cores, without the first one.
[[rule]]
path = "**/steamapps/common/**"
cores = "2-15"
main = true

[[rule]]
name = "Resolve.exe"
cores = "freq"
main = true

[[rule]]
name = "blender.exe"
cores = "all"
main = true
priority = "below-normal"

# Everything else goes where no main program is, or else on the last CPUs.
[background]
cores = ["free", "24-31"]
```

### `main`

`main = true` marks a program that the rest makes room for. It covers what the
program starts, as `game = true` does. `game = true` goes on working and means
the same. A rule with both keys is a mistake, and is reported.
`when = "main-running"` is the new word for `when = "game-running"`, which
goes on working too.

### CPU numbers

`cores` takes numbers wherever it takes a group: `"2-15"`, `"0-7,16-23"`,
`"4"`, also in a list and with `:no-smt`.

- The numbers are those of logical processors, as in Task Manager and in what
  `corelane validate` and `corelane topology` print. With two of them in each
  core, `"2-15"` is `cache:no-core0` on a 9950X3D.
- **The core map counts cores, not CPUs.** CPUs 2-15 are its cores 1 to 7. So
  that nobody mixes them up, `validate` prints both: `CPUs 2-15 (cores 1-7)`.
- They need quotation marks. `cores = 0-15` is not TOML, and the message says
  how to write it.
- If the processor lacks one of the CPUs, the entry does not exist there, as
  with any group, and the next one in the list is tried. A part of it is never
  taken instead.
- Numbers mean something else on another processor. The documentation goes on
  recommending groups for files that are shared.
- Only for processors with one processor group, which is up to 64 CPUs.

### `free`

The cores that no running main program has. Only in `[background]`.

- A core counts as taken if a main program has any of its logical processors.
  Otherwise the rest would land on the siblings of a program with `:no-smt`.
- A main program without a restriction, by `cores = "all"` or because its
  groups do not exist here, takes all of them.
- If nothing is left, `free` does not exist, and the next entry in the list
  is tried. If there is none, the rest goes back to where it was at first.
- `free` is taken literally. With a game on `"2-15"`, the first core is free
  as well, and the rest may use it next to the game's cache. Whoever does not
  want that writes `"freq"` or `"free:no-core0"`.

## Two main programs at once

No main program decides about the others. Each says where it runs itself, and
there is one place for the rest, so there is nothing to win or lose.

| Running | Main programs | The rest, with `["free", "24-31"]` |
|---|---|---|
| Game on `cache` | V-Cache | freq |
| Resolve on `freq` | freq | V-Cache |
| Blender on `all` | everywhere | CPUs 24-31 |
| Two games | both on V-Cache | freq |
| Game and Resolve | V-Cache and freq | CPUs 24-31 |
| Game and Blender | V-Cache and everywhere | CPUs 24-31 |
| None | – | where it was |

The rest moves only when the set of taken cores changes: when a main program
starts or the last one on those cores exits. It is one call for each program,
as at the start of a game today. The journal keeps what a program had before
the first change, so however often the rest moves, it gets that back.

## Steps

Each is a pull request of its own, tested and useful by itself.

1. **CPU numbers.** `topology/group.rs`, the messages, `validate`,
   documentation. Nothing changes for files without them.
2. **`main` and `free`.** `config/parse.rs`, `engine.rs`. The place of the
   rest is worked out from the main programs that run, no longer once when the
   file is read. `Setup::wanted` is given the place instead of a yes or no.
   `validate` lists where the rest goes for each main program, and warns if
   that is fewer than 4 cores.
3. **The core map for any program.** It learns which group is home:
   - Home is the upper group: as now.
   - Home is the lower group: the same checks with the groups swapped, so
     Resolve on freq cores is **kept**, and an alert says "Resolve on V-Cache
     cores".
   - Home is both: no check and no alert, because there is nothing to compare.
     The map shows the share of busy time, as with a single group.
   - Built differently in the end: the map shows the threads of the program
     and what it takes of them. The verdict is in the tooltip, and the program
     in front stands in while no main program runs.
   - The words lose the game: the lamp **game** becomes **main**, and alerts
     name the program.
4. **README and examples** for rendering, video and music next to games. Only
   what was measured is claimed.

## To find out

- **Does it help?** Time of a Blender render with other programs busy, with
  and without corelane, and how quickly the desktop answers meanwhile. The
  expected gain is a desktop that stays smooth, more than a shorter render.
- **What must not be moved.** The list of programs `[background]` leaves alone
  was made for games. Drivers of pen tablets are on it now. Drivers of audio
  interfaces mostly run inside the programs that use them. Whether mixers
  such as Voicemeeter suffer on four busy cores is not known.

## Later

- **A window to set it all up.** It lists the running processes. There one
  ticks the CPUs of a program, puts it into a group or marks it as a main
  program, without editing the file. The tray runs with administrator rights
  and does not write the configuration, so a program without them has to, as
  for a new skin. Comments and everything else in the file stay as they are,
  and the result is checked before it replaces the file.

- **Only while it works.** Blender may be open all day. The rest would make
  room only while the program keeps the processor busy.
- **Two equal halves.** A 9950X has neither `cache` nor `freq`. `ccd0`, `ccd1`
  and numbers work there, but the core map shows one group.
