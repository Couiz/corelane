# Tray icon specification (fixed)

## Tray

V-Cache or P cores above, frequency or E below. Each column averages busy time across siblings. Center equal-width columns, the last pixel of each a gap. Above eight columns (sixteen at 32 px), combine contiguous balanced bins. Thus sixteen E cores pair below 32 px. Icon and flyout show the same bars: same physical order, both banks growing up, same rows, from the same motion.

The bars move like Winamp's classic spectrum analyser. Sixteen rows, one color each, from the [skin](skins.md): cyan by default, viscolor.txt of the base skin in Classic. A bar jumps up at once, stops at row 15 and falls 12/16 row per 33 ms frame. Its cap sits one row above, starts to fall at 3/256 row per frame and speeds up by 10% per frame. The lowest row is always lit. An icon pixel shows every row it covers.

Bars move only while the flyout is open: loads every 100 ms, frames every 33 ms, the icon with every third frame, because each change has Explorer draw the notification area again. While a running game fills the main screen the icon is left alone. They are a live meter, not a transition, so they also move when Windows animations are off. Otherwise the icon shows the one-second sample at rest, without caps, so nothing animates behind a game.

| Pixels | Width for 8 / 6 | Row height desktop / game | Stripe | Pause pillar | Stop square |
|---|---|---|---|---|---|
| 16 | 2 / 2 | 7 / 6 | 2 | 4×12 | 10 |
| 20 | 2 / 3 | 9 / 8 | 2 | 5×14 | 12 |
| 24 | 3 / 4 | 11 / 10 | 2 | 6×18 | 16 |
| 32 | 4 / 5 | 14 / 12 | 4 | 8×24 | 20 |

Keep one baseline pixel (two at 32). With a main program, insert a central stripe. Its solid length rounds down the minimum fraction of a main program's CPU time on its own group. Checkerboard leaves the rest unresolved. Totals cannot support individual game stacks. One group gets a tall row with the minimum share of busy time underneath and no alerts. A main program on both groups gets the same share between the two rows.

Active alerts recolor the affected row on both surfaces and break its baseline into equal dashes and spaces (2/2/3/4 px). Earlier trouble compresses that row to reserve detached, stripe-thick dashes at its outer edge until Review alert. Hover explains. Starting uses three lanes, missing game time diagonal ticks. Pause and stop replace everything.

## Contrast

Ratios against matching taskbars, rounded. Transparent raster outside contrast themes.

| Strip | Load | Cap | Alert | Game | Pause / stop |
|---|---|---|---|---|---|
| #1c1c1c | corelane rows (≥3.68) | #f0f6fc (15.66) | #ff9958 (8.07) | #fffff0 (16.89) | #e7eaef #ff7c72 (14.13/6.80) |
| #eeeeee | corelane rows, darkened (≥3.59) | #5c636d (5.23) | #7a2300 (8.75) | #00090c (17.33) | #3a424e #b51e33 (8.75/5.66) |
| #1c1c1c | classic rows (≥3.20) | #969696 (5.76) | #ff9958 (8.07) | #fffff0 (16.89) | #e7eaef #ff7c72 (14.13/6.80) |
| #eeeeee | classic rows, darkened (≥3.50) | #606060 (5.42) | #8a2800 (7.59) | #00090c (17.33) | #3a424e #b51e33 (8.75/5.66) |

Game/load ≥1.5, alert versus game or the lowest row ≥1.8. Hover and selected minimum 2.7 (#292929/#e3e3e3). Forced colors use CanvasText/Canvas, checkered alerts, solid game and hatched other work in results.

