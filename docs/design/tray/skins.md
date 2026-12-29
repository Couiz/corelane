# Skins for the core map

The core map gets a look of corelane's own as the default, the classic player as the second skin, and skins anyone can add as a small text file. This comes before the tray stack (#41 to #44, #46, #47) is merged, and is built on top of it.

## What a skin is

One TOML file with colours and a few switches. Everything in it is optional: what it leaves out comes from the skin it names as its base.

```toml
base = "corelane"

[colors]
window = "#241916"
edge   = "#553a30"
screen = "#140d0b"
title  = "#fff1e6"
text   = "#ffb066"
main   = "#ffd9a8"
lamp   = "#ffb066"
key    = "#362620"

[bars]
colors = ["#b8431f", "#ffd07a"]
```

A skin has no pictures, no fonts, no layout and no code. Every skin has the same windows and keys in the same order, and picks one of the two built-in sets of letters.

- **It stays simple.** A skin is written in any text editor and shared as a few lines of text.
- **It stays cheap.** A skin is a small table of numbers in memory. There is nothing to decode, scale or cache.
- **It stays safe.** The tray runs with administrator rights. A text file with a size limit goes through the reader the configuration already uses. A picture would need a decoder in that process.

Winamp's own `.wsz` files are therefore not read.

The file name is the name of the skin, and nothing in the file repeats it. [The guide](../../skins.md) lists every key. A colour that is left out where there can be several is worked out from the first. Contrast themes of Windows override every skin, as now.

## The two built-in skins

Both are files of this same format, compiled into the program. So the format is proven to be enough for both, and each is an example to copy.

| | `corelane` (default) | `classic` |
|---|---|---|
| Look | Flat slate windows, thin lines, bars in the cyan of the corelane logo with split rows, white caps | The player of today |
| Style | `flat`, `plain`, no glow, no dots, `split` | `raised`, `stripes`, glow, dots, `solid` |
| Letters | Visitor TT2 BRK, 7×7 or 5×5 pixels | The letters of today, mostly 4×6 pixels |
| Measure for changes | Legible, quiet, the cheapest to draw | The 2.91 base skin only, as [`flyout.md`](flyout.md) says |

Five things in Classic are not as they were. The sign of the program is a processor, as in the corelane skin. The cores are counted from 0. RELOAD is gone from the keys, in both skins. PIN is no key either, but a sign beside the cross. And in a contrast theme of Windows the cross that closes the map no longer vanishes under the pointer.

The menu calls the second one "Classic", and the documentation says that it is in the manner of Winamp. The name Winamp belongs to someone else.

## Letters of the corelane skin

Visitor TT2 BRK by Brian Kent (Ænigma Fonts). Its letters lie on a grid of 5×5 pixels, so they become patterns in the code like the letters of today. No font file is shipped or installed, and drawing costs the same.

- **Licence.** The readme allows any use, and asks for permission before a font is altered or sold. In the [copyright file of Debian's `fonts-aenigma`](https://sources.debian.org/src/fonts-aenigma/), the author agreed in 2008 that anyone may distribute his fonts, change them and base new ones on them, if changes are noted and he is credited. The letters go into a file of their own with his name, the source, the terms and a list of what was changed. The notice also comes with every release.
- **Added by us.** `≥`, which the font lacks, and the Polish letters Ą Ć Ę Ł Ń Ś Ź Ż. Ó and `™` are redrawn. The font has capitals only. A title in any other script is still written in Arial.
- **Two sizes.** 7×7 is what people get, and 5×5 is what the font has. The larger letters are those of the font with longer strokes, still one pixel thick, and with slanted strokes drawn anew: Windows makes them uneven or blurred at any size between 13 and 26 pixels. The size is chosen in the menu, for all skins, because it depends on eyes and screen and not on a skin. The file `small-letters` in the data directory is there while the small ones are wanted. Where a pixel of the skin is rounded up, as at 150%, only the small ones have room, and are used.
- **Many cores in one bank.** Where the numbers do not fit under the bars, they take the smaller size and then the narrower classic figures, before they turn into blocks. At 100%, cores 0 to 15 in one row have room for the larger size, and cores 8 to 23 only for the classic figures.
- **At 150%.** A pixel of a letter becomes two, while the window grows by half, so words take more of the room there. All scales are tested for overlap.

## How a person uses it

Right-click the icon, **Skin**:

- **corelane**, **Classic** and every file in the skins folder, with a mark at the one in use. Choosing one changes the icon and an open map at once.
- **New skin** makes a copy of the skin in use and opens it in the editor. A copy of a built-in skin explains every setting.
- **Large letters** changes the size of the letters. It is grey in a skin whose letters have one size.
- **Open skins folder**.

While the map is open, saving the file shows the change within a second. A mistake keeps the last good look and says on the map which line is wrong.

Files are in `%APPDATA%\corelane\skins\`. The file name is what the choice is remembered by. A file that is chosen from the menu and has a mistake is not put on, and a message says why. Of several choices the last one holds, however long a file takes to be read.

For the terminal: `corelane skin new [NAME] [--from SKIN]`, `corelane skin check [SKIN]` and `corelane skin folder`. `check` also warns about text that is hard to read against its background. Such a skin still loads.

## How it is built

| Part | Where | What it does |
|---|---|---|
| Format | `corelane-core/src/skin/` | Parses a file into a `Look`, with the line of every problem. Pure, tested on Linux |
| Built-in skins | `corelane-core/src/skin/*.toml` | `include_str!`, parsed by the same code |
| Colours | `corelane-tray/src/palette.rs` | `Palette` and `IconPalette` come from a `Look`, the taskbar and the contrast theme |
| Drawing | `corelane-tray/src/flyout/layout.rs` | Five places ask for the style: title bar, window frame, display, key, lamp. The four colours still written in this file move into the skin |
| Menu | `model.rs`, `app/mod.rs` | The submenu |
| Files | `corelane-core/src/skin/files.rs`, `app/skins.rs` | Names, lists and copies skins; reads them away from the window's thread |

- **Reading.** As for the configuration (`config::read_own`): an ordinary file, one the account could read without administrator rights, at most 64 KiB.
- **Writing in the person's folders.** Never from the tray. **New skin** starts `corelane skin new` without administrator rights, under the desktop shell as **Edit configuration** does. **Open skins folder** has `corelane skin folder` make it if it is missing. Where the desktop itself has administrator rights, both are refused and name the command.
- **The list.** The folder is listed when the menu is opened, on a thread the menu waits for no longer than 200 ms. The menu shows 40 skins and the one in use. `corelane skin check` goes through all of them.
- **A folder that does not answer.** Where it is, is asked on the threads too, never on the window's. At most four of them are away at a time. **New skin** and **Open skins folder** do not hold up starting, reloading or editing the configuration. What could not be read is tried again once a second while the map is open.
- **The choice.** One name in the data directory, which only administrators can write to. The tray never writes to `config.toml`.
- **At the start.** A chosen file that is missing or broken gives the default skin and a line in the log. The choice is kept, so the skin is back when the file is.

## What it may cost

Skins add no thread, timer or file access while the map is closed. A file is read at the start, when it is chosen, and on **Reload configuration**. Only while the map is open with a skin from a file does a thread look at the file's time once a second. It ends with the map, and while the map lies over a game.

The stack was measured before this plan, and a prototype of the flat skin and of partial repainting was timed against it:

| State | Now | Goal |
|---|---|---|
| Map closed | 0.10% of one core on average over 1.5 hours, 3.5 MB private memory | No more than that with any skin |
| Map open, drawing for one second at 100% / 150% | 6.2 ms / 13.9 ms | Classic 4.7 / 9.7 ms, corelane 3.2 / 6.9 ms, as in the prototype |
| Map open, changes of the icon | Up to 30 a second | At most 10 a second |

The first row was read from a running tray on Windows. It may include some time with the map open. The second is computation only, with 16 cores and simulated load, timed on Linux. It leaves out text drawn by GDI and the work of Windows.

Three changes get there:

1. **Repaint only what changed.** When the clock or a percentage changes, the whole window is painted into a new bitmap, which happens every second. Digits always keep seven segments, and what is left out leaves an empty shape behind, so the pictures can be compared shape by shape and only the difference is painted. Of a bar that is the rows that changed. In the prototype the result was the same pixel for pixel.
2. **Move the icon at most ten times a second** while the map is open. Every change has Explorer draw the taskbar again. That corelane has stopped shows at once. In Windows Sandbox that cost up to 18% of one core with the map pinned, against about 1% for the tray itself. The loads are only read ten times a second anyway.
3. **Leave the icon alone while a full-screen game covers its taskbar.** Nobody sees it there. Only a change of status is still handed over, because nothing may follow it. Measuring for alerts goes on.

## Steps

One pull request each, on top of #47:

1. `perf(tray): repaint only what changed and move the icon less often`. The three changes above, measured in Windows Sandbox before and after.
2. `refactor(tray): describe the look of the core map in a skin`. The format, the parser and `classic`. The picture must stay the same: checksums of every state at 100, 125, 150 and 200%, taken before the change.
3. `feat(tray): give corelane a skin of its own`. `corelane` as the default with its letters and their notice, the submenu, the remembered choice.
4. `feat(tray): load skins from a folder`. Files, live preview, `corelane skin new` and `check`, and `docs/skins.md` with a short guide.

The whole stack is merged only after the owner has tried it and agreed.

## Checks

- On Linux: the parser with broken and hostile files, both built-in skins in every state and scale, readable contrast of both, the same keys and targets with every skin, a partial repaint against a full one.
- On Windows: `fmt`, `clippy`, `test`, `doc` and a release build. In Windows Sandbox: choosing, editing and breaking a skin with the map open, a missing file at the start, processor time of the tray and of Explorer with the map closed and open, and handles after changing skins a hundred times.
- By the owner: a real game with the map closed and pinned.

## Left out

Pictures, `.wsz` files, fonts from files, other layouts, sounds, and a skin editor. A tool that takes the colours of a `.wsz` file and writes a skin could come later without changing the format.
