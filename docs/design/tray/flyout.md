312 px, or 352 with larger letters, drawn as a stack of classic Winamp windows. Everything is drawn in code, from the colors and switches of a [skin](skins.md). Two are built in:

- **corelane**, the default: flat slate windows with thin lines, cyan bars in split rows, white caps, no dots, no glow, the letters of Visitor TT2 BRK. The measure is how well it reads and how little it costs to draw.
- **Classic**: metal, bevels, gold stripes, glowing words. Nothing is copied from a skin of Winamp. The measure is the 2.91 base skin, never general taste: a change has to bring a proportion, weight or color closer to it.

All skins have the same windows, contents and keys in the same order. One look for light and dark taskbars; contrast themes keep system colors.

| Window | Contents |
|---|---|
| CORELANE | State sign and time since the oldest main program started (mm:ss, h:mm from an hour), main program, program in front or state as the song title, what it takes of its threads and their numbers, glowing words main program or in focus, and apps, all bars once more under the clock, keys, reason if any |
| One per bank | Mean load in digits, bars with a gold scale, numbers of the cores, Assigned and Extra marks |
| ALERTS | “No alerts”, or repair as a silver button with a green lamp, live alert, earlier alerts as a list with the time on the right |

The parts of Classic. The corelane skin has the same measures, without what its switches turn off. With larger letters, displays, keys, rows and what is free around words grow too:

| Part | Measure in pixels of the skin |
|---|---|
| Window | Dark edge, light inside it, and a line engraved around the contents 5 px in. Metal is lit from the middle both ways, with a 4×4 ordered grain |
| Title bar | Smooth capitals 6 high with 1.85 stems, stripes 7 high with dark edges and rounded ends, a processor of 9×9 in the corner as the sign of the program, dull gold cross on a dark plate |
| Lettering | 4×6 with single strokes, capitals only on displays and keys, small letters on the metal. Text with other letters, wrapped notices and the list use Arial 11 |
| Clock | Digits 9×13, one-pixel strokes, 12 apart, no unlit segments, from an hour on a small “H” for the colon, level with the bottom of the digits |
| Small bars | Three pixels and a gap, 16 rows of one, a bar's room between banks, narrower for more than 17 cores |
| Keys | 23×18 with outlined signs, switches 14 high with a lamp. Held down: darker, sunk, sign one pixel lower. Grey lettering when they do nothing |
| Core numbers | Physical cores from 0 over the whole processor, because a bar is a core and not a thread. Assigned ones glow (a box in contrast themes). Blocks where they do not fit |
| Load | The same digits twice as large, a one only as wide as it looks |
| Display | Dots every 2 px, blue dotted scale left of and under the bars, bars three quarters of their pitch |
| Long title | Moves on by a letter every 200 ms while the flyout is open, “***” before it starts again |

What differs in the letters of the corelane skin: 7×7 in lines of 13 or 5×5 in lines of 10, as chosen in the menu, and capitals only. A window that would be higher than the screen with the larger ones takes the small ones. They also write wrapped notices and the list. Under many cores, the numbers take the small figures, and then the narrower classic ones. Dashed lines behind the bars mark 50% and 100%, one pixel high, where a bar of that load ends.

A flat key does not sink, so the sign on one held down stays level with the others. The sign of the program is in front of the name. Both stand in the middle together, level with the pin and the cross.

Match the tray: the same bars at the same moment ([motion](icon.md#tray)), on the display of the skin, 48 px high in rows of 3. “V-Cache cores” above “Freq cores” (“P cores”/“E cores” on hybrids): the names of the groups in the configuration, because the processor makes them and not what runs there. Every text on the map uses the same names. GetSystemCpuSetInformation maps siblings. Bars show “Total load”, exact mean sibling busy fraction from NtQuerySystemInformation(SystemProcessorPerformanceInformation) deltas: 100 ms while the flyout is open, falling as [the icon specification](icon.md#tray) says. Verdicts always use one-second deltas. Pause marks replace idle bars where every sibling reports Parked. “Freq cores parked” explains the lower alert.

What follows says game for any main program. Its home is the group that holds the targets of all running games. Everything below is said of a game at home on the upper group; on the lower one the groups swap places in every check, name and mark. Targets in both groups, or none, give no home: no verdict, and only the marks of managed apps.

The controller identifies “Hades” including children. Overlapping windows identify “Managed apps” only. “Assigned” numbers show each group’s exact union of GetProcessDefaultCpuSets at readback, one per physical core with any selected sibling. A program without a bank of its own, or the one in front, has the cores its usage is counted on, if those are not all. That includes a hard affinity, which is read with the CPU Sets of the same handle and never set. “Extra” stripes flag unexpected defaults. These indicate permission, never execution. Hide affected rows and withhold checks for “App assignments unknown” or “Not held to its cores”.

Align GetProcessTimes game G and app X with upper/lower busy totals A/B. Widen bounds for skew. KEPT requires matching assignments (cache/freq or p-cores/e-cores), G>0 and G−B≥90% G. ALERT and the dashed bank flag G−A≥10% G (spill), A−G≥20% A (contention), or parking. When the configuration has other programs on the game’s group too, contention needs an offender that may use none of it. Another oldest game, or another home, starts over: no alert, count or interval carries on. “Placement unclear” covers inconclusive, missing, inconsistent or zero-game samples. The tray floors max(0,G−B)/G to pixels.

“Move Render to freq cores” or “Keep Hades on V-Cache cores” reapplies unambiguous managed targets via SetProcessDefaultCpuSets after identity and rule checks. Verify readback and resample. Demo simulates success.

Keep latest resolved alert per bank through exit. GetLocalTime HH:mm and “Hades on freq cores” or “{Render|Other work} on V-Cache cores” distinguish past from live “Now”. Repair takes priority. Otherwise expanding clears detached dashes and shows floored minima alongside live cores. “At least N% of its CPU time ran on freq cores.” uses (G−A)/G. “{source} used at least N% of busy time on V-Cache cores.” uses (X−B)/A for proven Render, otherwise (A−G)/A.

The usage is the program’s time over the time of the threads its default CPU Sets and its hard affinity allow, all if there are neither. Where the two have none in common, the affinity counts, as in Windows. Windows counts no time per program and thread; that would take a trace of every context switch, which costs too much beside a game. So no thread gets a number of its own.

The program in front stands in while no main program runs. It is the owner of the foreground window, or of the uppermost window that is neither topmost, a tool window nor cloaked, because the click on the icon has put the taskbar in front. The desktop, taskbar and start menu leave the last one. Processes with the same image count together. One look a second, only while the map is open: a list of ids, and each new process is asked once what it is.

The verdict is not on the map, where it helped nobody: KEPT and the reasons for none are in the tooltip, alerts in ALERTS. Only “Not held to its cores” is shown, because something can be done about it.

Tray states supply “No main program”, “Paused”, “Stopped” with reason. “Paused” keeps the bars and the history, without game, share, marks or verdict: nothing is placed, so nothing is judged. The icon keeps its pause pillars. Single group gets “All cores”.

Keys do only what the menu does in the same state: ▶ Resume or Start, ⏸ Pause or Resume, ⏏ Edit. Reload is only in the menu and on a hotkey: it is needed after an edit alone, and beside moving bars it looks as if it refreshed them. CORES and ALERTS hide windows until the tray ends. The pin beside the cross is always on top, which Winamp has as the A beside its clock. It hides nothing and starts nothing, so it is with the cross, which is about the window too. It has the colour of a lit lamp while pinned. No seek bar, volume, stop, previous or next: they would do nothing.

Pinned: stays on deactivation, kept in place until the tray ends, pulled by anything that is no key, drawn to screen and work-area edges within 10 px, clamped to the monitor, growing away from the nearer edge. Never takes the keyboard. While a process of a running game is in front it is raised four times a second, lets clicks through (WS_EX_TRANSPARENT) and leaves the icon at one change a second. Nothing is injected into the game or read from it.

Click/Select above Shell_NotifyIconGetRect, work-area clamped. Tab, Enter/Space, Escape/outside dismissal. Keep native right-click. Cut timelines and diagnostic sheets.

Text, digits and marks on a display reach ≥6:1, game against apps ≥1.7:1, lettering on the window ≥4.5:1 (on its own glow too), switched-off lettering ≥3:1, button text ≥7:1. Load, cap and alert against the display ≥3.9:1. Both built-in skins are held to this by a test. Forced colors use CanvasText/Canvas, checkers and hatching.

Eight days including tests.
