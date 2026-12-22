312 px, drawn as a stack of classic Winamp windows. Nothing is copied from a skin: metal, bevels, gold stripes, lettering (5×6 pixels) and seven-segment digits are drawn in code. One look for light and dark taskbars; contrast themes keep system colors.

| Window | Contents |
|---|---|
| CORELANE | State sign and time since the oldest game started (mm:ss, h:mm from an hour), game or state as the song title, floored minimum share, lamps KEPT/ALERT/UNCLEAR, GAME, APPS, reason if any |
| One per bank | Mean load in digits, bars, Assigned and Extra marks |
| ALERTS | Repair as a silver button, live alert, earlier alerts as a list |

Match the tray: the same bars at the same moment ([motion](icon.md#tray)), on a black display with #182129 dots, 48 px high in rows of 3. “Game cores” above “Other cores” (“P cores”/“E cores” on hybrids). GetSystemCpuSetInformation maps siblings. Bars show “Total load”, exact mean sibling busy fraction from NtQuerySystemInformation(SystemProcessorPerformanceInformation) deltas: 100 ms while the flyout is open, falling as [the icon specification](icon.md#tray) says. Verdicts always use one-second deltas. Pause marks replace idle bars where every sibling reports Parked. “Other cores parked” explains the lower alert.

The controller identifies “Hades” including children. Overlapping windows identify “Managed apps” only. “Assigned” blocks show each group’s exact union of GetProcessDefaultCpuSets at readback, one block per physical core with any selected sibling. “Extra” stripes flag unexpected defaults. These indicate permission, never execution. Hide affected rows and withhold checks for “App assignments unknown” or “Game unrestricted”.

Align GetProcessTimes game G and app X with upper/lower busy totals A/B. Widen bounds for skew. KEPT requires matching assignments (cache/freq or p-cores/e-cores), G>0 and G−B≥90% G. ALERT and the dashed bank flag G−A≥10% G (spill), A−G≥20% A (contention), or parking. “Placement unclear” covers inconclusive, missing, inconsistent or zero-game samples. The tray floors max(0,G−B)/G to pixels.

“Move Render to other cores” or “Keep Hades on game cores” reapplies unambiguous managed targets via SetProcessDefaultCpuSets after identity and rule checks. Verify readback and resample. Demo simulates success.

Keep latest resolved alert per bank through exit. GetLocalTime HH:mm and “Game on other cores” or “{Render|Other work} on game cores” distinguish past from live “Now”. Repair takes priority. Otherwise expanding clears detached dashes and shows floored minima alongside live cores. “At least N% of game CPU time ran on other cores.” uses (G−A)/G. “{source} used at least N% of busy time on game cores.” uses (X−B)/A for proven Render, otherwise (A−G)/A.

Tray states supply “No game”, “Paused”, “Stopped” with reason. Single group gets “All cores”, “No split needed”.

Click/Select above Shell_NotifyIconGetRect, work-area clamped. Tab, Enter/Space, Escape/outside dismissal. Keep native right-click. Cut timelines and diagnostic sheets.

Text, digits and marks on a display reach ≥6:1, game against apps ≥1.7:1, lettering on the metal ≥4.5:1, switched-off lettering ≥3:1, button text ≥7:1. Load, cap and alert against the display ≥3.9:1. Forced colors use CanvasText/Canvas, checkers and hatching.

Eight days including tests.
