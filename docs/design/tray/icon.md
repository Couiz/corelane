# Tray icon specification (fixed)

## Tray

V-Cache or P cores above, frequency or E below. Each column averages busy time across siblings. Center equal-width columns, alternating slate without gaps. Above eight columns (sixteen at 32 px), combine contiguous balanced bins weighted by logical count. Thus sixteen E cores pair below 32 px. Sort bins busiest first to steady the silhouette. Keep physical order in the flyout.

| Pixels | Width for 8 / 6 | Row height desktop / game | Stripe | Pause pillar | Stop square |
|---|---|---|---|---|---|
| 16 | 2 / 2 | 7 / 6 | 2 | 4×12 | 10 |
| 20 | 2 / 3 | 9 / 8 | 2 | 5×14 | 12 |
| 24 | 3 / 4 | 11 / 10 | 2 | 6×18 | 16 |
| 32 | 4 / 5 | 14 / 12 | 4 | 8×24 | 20 |

Reserve one baseline pixel (two at 32), rounding load across remaining height. With a game, insert a central stripe. Its solid length rounds down the minimum fraction of game CPU time on the top group. Checkerboard leaves the rest unresolved. Totals cannot support individual game stacks. One group gets a tall row with minimum game share of busy time underneath and no alerts.

Active alerts recolor the affected row and break its baseline into equal dashes and spaces (2/2/3/4 px). Earlier trouble compresses that row to reserve detached, stripe-thick dashes at its outer edge until Review alert. Hover explains. Starting uses three lanes, missing game time diagonal ticks. Pause and stop replace everything.

## Contrast

Ratios against matching taskbars, rounded. Transparent raster outside contrast themes.

| Strip | Load | Alert | Game | Pause / stop |
|---|---|---|---|---|
| #1c1c1c | #657589 #8292a7 (3.62/5.37) | #ff9958 #ffcb85 (8.07/11.47) | #fffff0 (16.89) | #e7eaef #ff7c72 (14.13/6.80) |
| #eeeeee | #748195 #576578 (3.40/5.12) | #8a2800 #601a00 (7.59/11.00) | #00090c (17.33) | #3a424e #b51e33 (8.75/5.66) |

Game/load ≥3.14, alert versus either ≥1.47, adjacent loads ≥1.48. Hover and selected minima 3.09/3.08 (#292929/#e3e3e3). Forced colors use CanvasText/Canvas, stippled alternates, checkered alerts, solid game and hatched other work in results.

