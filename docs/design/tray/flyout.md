312 px, or 352 with larger letters, drawn as a stack of classic Winamp windows. Everything is drawn in code, from the colors and switches of a [skin](skins.md). Two are built in:

- **corelane**, the default: flat slate windows with thin lines, cyan bars in split rows, white caps, no dots, no glow, the letters of Visitor TT2 BRK. The measure is how well it reads and how little it costs to draw.
- **Classic**: metal, bevels, gold stripes, glowing words. Nothing is copied from a skin of Winamp. The measure is the 2.91 base skin, never general taste: a change has to bring a proportion, weight or color closer to it.

All skins have the same windows, contents and keys in the same order. One look for light and dark taskbars; contrast themes keep system colors.

| Window | Contents |
|---|---|
| CORELANE | State sign and load of the whole processor, main program, program in front or state as the song title, what it takes of its threads and their numbers, glowing words main program or in focus, all bars once more under the digits, keys, reason if any |
| One per bank | Mean load in digits, bars with a gold scale, numbers of the cores with whose they are, Extra marks |
| ALERT | Only with a repair, or while one has failed: what is wrong, the repair as a silver button with a green lamp, and why it failed |
| LOGS | Only while its key is on: time and text of what went wrong and of when the configuration was read, newest first, at most ten lines |

The parts of Classic. The corelane skin has the same measures, without what its switches turn off. With larger letters, displays, keys, rows and what is free around words grow too:

| Part | Measure in pixels of the skin |
|---|---|
| Window | Dark edge, light inside it, and a line engraved around the contents 5 px in. Metal is lit from the middle both ways, with a 4×4 ordered grain |
| Title bar | Smooth capitals 6 high with 1.85 stems, stripes 7 high with dark edges and rounded ends, a processor of 9×9 in the corner as the sign of the program, dull gold cross on a dark plate |
| Lettering | 4×6 with single strokes, capitals only on displays and keys, small letters on the metal. Text with other letters and wrapped notices use Arial 11 |
| Clock | Digits 9×13, one-pixel strokes, 12 apart, no unlit segments, from an hour on a small “H” for the colon, level with the bottom of the digits |
| Small bars | Three pixels and a gap, 16 rows of one, a bar's room between banks, narrower for more than 17 cores |
| Keys | 23×18 with outlined signs, switches 14 high with a lamp. Held down: darker, sunk, sign one pixel lower. Grey lettering when they do nothing |
| Core numbers | Physical cores from 0 over the whole processor, because a bar is a core and not a thread. Assigned ones glow (a box in contrast themes). Blocks where they do not fit |
| Load | The same digits twice as large, a one only as wide as it looks |
| Display | Dots every 2 px, blue dotted scale left of and under the bars, bars three quarters of their pitch |
| Long title | Cut off with dots. It does not move as in Winamp: a moving title cannot be read at a glance |

What differs in the letters of the corelane skin: 7×7 in lines of 13 or 5×5 in lines of 10, as chosen in the menu, and capitals only. A window that would be higher than the screen with the larger ones takes the small ones. They also write wrapped notices. Under many cores, the numbers take the small figures, and then the narrower classic ones. Dashed lines behind the bars mark 50% and 100%, one pixel high, where a bar of that load ends.

A flat key does not sink, so the sign on one held down stays level with the others. The sign of the program is in front of the name. Both stand in the middle together, level with the pin and the cross.

Match the tray: the same bars at the same moment ([motion](icon.md#tray)), on the display of the skin, 48 px high in rows of 3. “V-Cache cores” above “Freq cores” (“P cores”/“E cores” on hybrids): the names of the groups in the configuration, because the processor makes them and not what runs there. Every text on the map uses the same names. GetSystemCpuSetInformation maps siblings. Bars show “Total load”, exact mean sibling busy fraction from NtQuerySystemInformation(SystemProcessorPerformanceInformation) deltas: 100 ms while the flyout is open, falling as [the icon specification](icon.md#tray) says. Verdicts always use one-second deltas. Pause marks replace idle bars where every sibling reports Parked. “Freq cores parked” explains the lower alert.

What follows says game for any main program. Its home is the group that holds the targets of all running games. Everything below is said of a game at home on the upper group; on the lower one the groups swap places in every check, name and mark. Targets in both groups, or none, give no home: no verdict.

The controller identifies “Hades” including children. Lit numbers are one per physical core with any selected sibling, and the caption says whose they are, in the words of the configuration and of the lamps: MAIN, IN FOCUS or BACKGROUND, and CORE where nobody is held to them. “Assigned” told nobody what was assigned to what. For the program of the title, main or in front, they are the cores its usage is counted on, in both groups, if those are not all: what counts is where it may run, not what its rule asks for. For managed apps they are the exact union of GetProcessDefaultCpuSets at readback. In a contrast theme the first have a whole box and the second a dashed one. “Extra” stripes flag unexpected defaults, and are what the repair is about; other cores the program may use there stay lit under MAIN. These indicate permission, never execution. Hide affected rows and withhold checks for “App assignments unknown” or “Not held to its cores”.

Align GetProcessTimes game G and app X with upper/lower busy totals A/B. Widen bounds for skew. KEPT requires matching assignments (cache/freq or p-cores/e-cores), G>0 and G−B≥90% G. ALERT and the dashed bank flag G−A≥10% G (spill), A−G≥20% A (contention), or parking. When the configuration has other programs on the game’s group too, contention needs an offender that may use none of it. Another oldest game, or another home, starts over: no alert, count or interval carries on. An alert says what the newest sample shows. Parking needs no game time to begin, and ends after three samples without it, whatever else they say. After ten samples without game time nothing is left of any other alert. “Placement unclear” covers inconclusive, missing, inconsistent or zero-game samples. The tray floors max(0,G−B)/G to pixels.

“Move Render to freq cores” or “Keep Hades on V-Cache cores” reapplies unambiguous managed targets via SetProcessDefaultCpuSets after identity and rule checks. Verify readback and resample. Demo simulates success.

Nothing is kept of an alert that is over: there is nothing left to do about it. The window ALERT is there only for one that corelane can repair, because a window that says “No alerts” all day helps nobody. It says “Hades on freq cores”, or “{Render} may use V-Cache cores” for the programs of its button, from the same reading, so the two cannot name different ones. Whether that program did the work is not said, even where its time shows it (X>B): the proof is about one second, and the button about now. If the repair failed, “Not confirmed” and the reason follow, with the name of the program once its button is gone, and nothing beside a button for others. Other live alerts, “{Other work} on V-Cache cores” and “Freq cores parked”, are the orange bars and the tooltip.

The usage is the program’s time over the time of the threads its default CPU Sets and its hard affinity allow, all if there are neither. Where the two have none in common, the affinity counts, as in Windows. The affinity is read with the CPU Sets of the same handle and never set. If Windows does not tell both for each process, there is neither a list nor a share: a rule only says what was asked for. Nor is there a share for an interval in which the list changed. Windows counts no time per program and thread; that would take a trace of every context switch, which costs too much beside a game. So no thread gets a number of its own.

The title is a program’s `FileDescription` in the language of Windows, the file of its process, or both, with the file beside the name in the same ink, half switched off. A click goes from one to the next, and its menu has all three with their texts in full. In both, a long name makes room for the file. It is read from the version resource once for each program in front, by a thread of its own and only from a fixed drive: a disk that has to start, or a server, would hold up the meter. If letters are missing in the skin, Windows writes the title, and of both the file comes first, because the end is cut off. A main program has only its file: corelane leaves games and what protects them alone, and does not open their files for a nicer name either.

The program in front stands in while no main program runs. It is the owner of the foreground window, or of the uppermost window that is neither topmost, a tool window nor cloaked, because the click on the icon has put the taskbar in front. The desktop, taskbar and start menu leave the last one. Processes with the same image count together. One look a second, only while the map is open: a list of ids. The owner of the window is asked every time what it is, a new process at once, and every other one once in 32 looks, because an id can pass to another program. One that does not answer is still what it was. A process that started since the last look counts in full. What one took after the last look before it ended is lost.

Three more displays turn over when they are clicked, as the clock of Winamp goes from elapsed to remaining time: digits (load, or time since the oldest main program started: mm:ss, h:mm from an hour), small chart (bars now, or the mean load of each group in the last 76 seconds, one pixel each) and words (what the title is, or the busiest program in the background). Each keeps its state in the file `displays` of the data folder. The other mouse button, or the menu key on the one with the keyboard, opens a menu of what a display can show, with a mark at what it shows now, for all four alike. There is no wall clock, which the taskbar has. A display is offered only while there is something behind it, does not look like a key, and comes after the keys in tab order. Pressing it also takes hold of the window: moved by more than 4 px (at 100 %), it is a pull and no click.

The busiest program comes from one call that lists every process with its times, so no process is opened for it. It costs some milliseconds a second, because Windows lists every thread too, and is made only while the map shows it. The mean of three seconds keeps a program that works in bursts from coming and going.

The verdict is not on the map, where it helped nobody: KEPT, the reasons for none and alerts are in the tooltip. Only “Not held to its cores” is shown, because something can be done about it.

Tray states supply “No main program”, “Paused”, “Stopped” with reason. “Paused” keeps the bars, without game, share, marks or verdict: nothing is placed, so nothing is judged. The icon keeps its pause pillars. Single group gets “All cores”.

Keys do only what the menu does in the same state: ▶ Resume or Start, ⏸ Pause or Resume, ⏏ Edit. Reload is only in the menu and on a hotkey: a saved configuration is read by itself, and beside moving bars it looks as if it refreshed them. CORES hides the banks until the tray ends. LOGS shows its window until then. Its lamp has the color of an alert while something went wrong that was not seen, so a problem in the configuration does not take room on the map by itself. Settings that could not be put back are told without the name of the program, which the log has. Programs that could not be placed are not told there: Windows refuses some of them every time they start, and they would push out everything else. The log has them.

A thread asks every two seconds when the configuration was written and how large it is. It reads nothing, and works for a folder on a server too. That is compared with the version that was read last, whoever had it read. A change counts once the file stays the same for a fifth of a second, and again after it was read. A file that is still being written, has no rule, or cannot be opened because an editor or a scanner has it, is tried five times a second apart; only the last time is one taken that has no rule, or that somebody still has open to write it. Another version by then has five tries of its own. The pin beside the cross is always on top, which Winamp has as the A beside its clock. It hides nothing and starts nothing, so it is with the cross, which is about the window too. It has the colour of a lit lamp while pinned. No seek bar, volume, stop, previous or next: they would do nothing.

Pinned: stays on deactivation, kept in place until the tray ends, pulled by anything that is no key, drawn to screen and work-area edges within 10 px, clamped to the monitor, growing away from the nearer edge. Never takes the keyboard. While a process of a running game is in front it is raised four times a second, lets clicks through (WS_EX_TRANSPARENT) and leaves the icon at one change a second. Nothing is injected into the game or read from it.

Click/Select above Shell_NotifyIconGetRect, work-area clamped. Tab, Enter/Space, Escape/outside dismissal. Keep native right-click. Cut timelines and diagnostic sheets.

Text, digits and marks on a display reach ≥6:1, game against apps ≥1.7:1, lettering on the window ≥4.5:1 (on its own glow too), switched-off lettering ≥3:1, button text ≥7:1. Load, cap and alert against the display ≥3.9:1. Both built-in skins are held to this by a test. Forced colors use CanvasText/Canvas, checkers and hatching.

Eight days including tests.
