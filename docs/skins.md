# Skins

A skin says what corelane's icon and its [core map](commands.md#the-icon-and-its-menu) look like. Two come with corelane, and you can add your own: each is a small text file with colours and a few switches.

| corelane | Classic |
| -------- | ------- |
| <img src="../assets/skins/corelane.png" width="352" alt="The core map in the corelane skin: flat and dark, with cyan bars"> | <img src="../assets/skins/classic.png" width="312" alt="The core map in the Classic skin: metal windows with green and red bars"> |

To change the skin, right-click the icon and choose one under **Skin**.

## Make your own

1. Choose the skin you want to start from, then **Skin**, **New skin**. This makes a copy, puts it on and opens it in your editor. A copy of corelane or Classic has every setting explained.
2. Left-click the icon and press the pin beside the cross, so that the core map stays open while you edit.
3. Change a colour and save. The map shows it within a second. If something is wrong, the map says what and in which line, and keeps the last look that was fine.

The name of the file is the name of the skin. Rename the file to rename the skin, then choose it again.

## Share and add skins

**Skin**, **Open skins folder** opens `%APPDATA%\corelane\skins`. Copy a `.toml` file from there to give it to somebody, or put one in to add it. It is in the menu the next time you open it. The menu shows the first 40 of your skins in alphabetical order, and always the one in use. In a folder with more than 1000 files it does not look at all of them.

A skin cannot do anything but change colours and the settings below: it has no pictures, no fonts and no code.

## What a skin can say

Everything is optional. What a file leaves out comes from its `base`, so a skin can be as short as this:

```toml
base = "corelane"

[colors]
window = "#241916"
edge = "#553a30"
screen = "#140d0b"
text = "#ffb066"
main = "#ffd9a8"
lamp = "#ffb066"
key = "#362620"

[bars]
colors = ["#b8431f", "#ffd07a"]
```

A colour is written as on the web: `"#ffb066"`, or `"#fb6"` for short.

| Key | Value | Meaning |
| --- | ----- | ------- |
| `base` | `"corelane"` or `"classic"` | Where everything comes from that the file leaves out. Default `"corelane"`. |

### `[colors]`

| Key | Colours | Meaning |
| --- | ------- | ------- |
| `window` | 1 or 2 | The windows. Two look like metal: at the edges, and in the middle. |
| `edge` | 1 or 2 | The edge of a window. Two are its side in the light and its side in the shade. |
| `title`, `muted` | 1 | Words on a window, and words that are switched off. |
| `stripes` | 1 to 5 | The stripes of a title bar, from the top. |
| `close` | 1 or 2 | The cross that closes the map and the pin beside it, and the plates under them. While the map is pinned, the pin has the colour of a lit `lamp`. |
| `screen` | 1 | The displays. |
| `dots` | 1 or `"none"` | The dots on a display. |
| `text` | 1 | Words and digits on a display. |
| `selected` | 1 | The cross and the pin under the pointer, and the line around them, or around the key of an alert in new letters, when the keyboard is on it. |
| `main`, `apps` | 1 | Marks of the main program, and of managed apps. |
| `alert`, `stopped` | 1 | Alerts, and the stop sign. |
| `scale`, `axis`, `number` | 1, `axis` up to 2 | The figures beside the bars, the dotted lines beside and under them, and the numbers of cores that are not assigned. |
| `key` | 1 or 2 | A key, and a key under the pointer. |
| `key-edge` | 1 to 4 | The edges of a key, from the light to the shade. |
| `key-text` | 1 | The words on a key. |
| `lamp` | 1 or 2 | The lamp on a key when it is on, and when it is off. |

A second colour that you leave out is worked out from the first.

### `[bars]`

| Key | Value | Meaning |
| --- | ----- | ------- |
| `colors` | 1 to 16 colours | The bars from the bottom to the top. Fewer than 16 are blended from the lowest row to that of a core at full load, which is the 15th. A 16th belongs to the row above, which only a cap gets to. |
| `cap` | A colour or `"none"` | What a falling bar leaves behind for a moment. |
| `rows` | `"solid"` or `"split"` | Whether there is a gap between the rows. |
| `lines` | A colour or `"none"` | The dashed lines behind the bars at 50% and 100%. |

### `[style]`

| Key | Value | Meaning |
| --- | ----- | ------- |
| `edges` | `"flat"` or `"raised"` | How windows, displays and keys are drawn. |
| `title` | `"plain"` or `"stripes"` | How title bars are drawn. |
| `glow` | `true` or `false` | Whether lit words glow. |
| `letters` | `"visitor"` or `"classic"` | Which of the two built-in sets of letters is used. |

### `[light-taskbar]`

The icon has darker colours on a light taskbar. They are worked out from the others. To choose them yourself, set `bars` (1 to 16 colours), `cap`, `alert` or `stopped` here.

## Size of the letters

Right-click the icon and choose **Skin**, **Large letters** to change between the larger and the smaller letters. The map gets larger with them. They are what you get at first. The choice is yours and not that of a skin: it stays when you change skins, and holds for every skin with `letters = "visitor"`. The classic letters have one size.

At some scales of the screen, such as 150%, the letters are as large as there is room for either way. Numbers of cores are smaller where many cores are in one row.

## Check a skin

```powershell
.\corelane skin check
```

This names every mistake in your skins, and warns about words that are hard to read against what is behind them. Such a skin can still be used. [Commands](commands.md#skins) has the rest.

## Good to know

- While the map is closed, a skin costs nothing: its file is read when corelane starts, when you choose it and when you reload. Only while the map is open does corelane look once a second whether the file changed.
- If the file is gone or broken when corelane starts, corelane's own skin is used. Your choice is kept, so your skin is back as soon as the file is.
- While Windows uses a contrast theme, its colours take the place of those of any skin.

The letters of the corelane skin are those of Visitor TT2 BRK by Brian Kent: see [NOTICE.txt](../NOTICE.txt).
