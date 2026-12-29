# Tray icon and flyout: implementation plan

Implements [`icon.md`](icon.md) and [`flyout.md`](flyout.md), with [`flyout-mockup.html`](flyout-mockup.html) as the visual reference. Where this plan and the mockup disagree, this plan wins; where this plan and the two specifications disagree, the specifications win and the plan has a defect.

Five pull requests, about eight working days:

| PR | Title | Days |
| -- | ----- | ---- |
| 0 | `docs(design): add the tray icon and flyout design` (this branch as it is, plus this file) | 0 |
| 1 | `feat(engine): tell who is a game and who is managed, and place again on request` | 1 |
| 2 | `feat(meter): measure core load and where a game's processor time went` | 2 |
| 3 | `feat(tray): draw core load, the game stripe and alerts in the icon` | 2 |
| 4 | `feat(tray): open a core map from the icon` | 2.5 |
| 5 | `feat(tray): put a program back on its cores from the core map` | 1 |

Each PR is based on `main` after the one before it merged (squash merges only, see `CONTRIBUTING.md`).

## 0. Ground rules for every step

- **No panics in new code.** The release profile has `panic = "abort"`, and the process that panics is the one that holds other programs changed. No slice indexing (`get`), no `unwrap`/`expect` outside tests, `checked_*`/`saturating_*` arithmetic on everything read from Windows, every division guarded against zero.
- **Pure first.** Everything that does not call Windows is platform independent, lives outside `cfg(windows)` modules and has unit tests that run on Linux. Windows calls live in `windows.rs` files or under `crates/corelane-tray/src/app/`.
- **Repo lints are errors in CI**: every `pub` item documented, every `unsafe` block has a `// SAFETY:` comment and one unsafe operation, no new dependencies (only more `windows-sys` features).
- **No private data** in tests and fixtures: process names in tests are invented (`game.exe`, `render.exe`).
- Comments and doc comments in the plain style the code base uses.

### How to verify from the WSL2 host

corelane is a Windows program. On the Linux host the pinned toolchain has the `x86_64-pc-windows-gnu` target but no MinGW linker, so Windows code can be type-checked and linted, not linked or run.

| What | Command | Notes |
| ---- | ------- | ----- |
| Format | `cargo fmt --all --check` | |
| Lint all Windows code and tests | `cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings` | Passes on `main` today. Linux-native clippy fails on dead code and is not used. |
| Docs | `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked --target x86_64-pc-windows-gnu` | |
| Pure tray tests | `cargo test -p corelane-tray --locked` | All pass on Linux today. |
| Pure core tests | `cargo test -p corelane-core --lib --locked -- engine:: meter:: topology::` | Always pass a filter: unfiltered, four `install::tests` fail on Linux today, and six tests of `corelane-cli` do. They are not this work's to fix. |
| Everything, for real | CI on the pull request (`windows-latest`): fmt, clippy, `cargo test --workspace`, doc, `cargo deny`, release build | Authoritative. Not elevated, no taskbar, not an X3D or hybrid processor. |
| Optional: the Windows host | `cargo.exe` through WSL interop, from the checkout | The host has rustup with the MSVC tools. Running cargo there installs the pinned toolchain on the host and builds over the `\\wsl.localhost` path, so ask the owner first. Never start `corelane-tray.exe` from an agent: it asks for elevation and changes running programs. The manual script is for a person. |

"Verify" in a step below means the first five rows; a PR is ready when CI is green and its manual checks (section 6) are listed in the PR description under "How it was checked".

## 1. Architecture

### 1.1 Modules and types

| Crate | File | Platform | Holds |
| ----- | ---- | -------- | ----- |
| core | `engine.rs` | pure | `Roster`, `Member`, `Engine::roster`, `Engine::reassert`, `Reasserted` |
| core | `apply.rs` | pure | `Applier::current` (read-through for the readback) |
| core | `run.rs` | Windows | `Report::Roster`, `Report::Reasserted`, `Input::Reassert`, `Remote::reassert`, roster throttle in `pump` |
| core | `meter/mod.rs` | pure | module docs, re-exports |
| core | `meter/map.rs` | pure | `CoreMap`, `Bank`, `Core`, `Split`: which physical cores form the upper and lower bank |
| core | `meter/times.rs` | pure | `CpuTimes`, `Load`, `Bounds`: counter deltas and bank totals |
| core | `meter/sample.rs` | pure | `Sampler`, `Tick`, `Reading`, `GameReading`, `Assignment`: one second of measurements from raw inputs |
| core | `meter/judge.rs` | pure | `judge`, `Finding`, `Alert`, `Why`, `Share`: thresholds and evidence |
| core | `meter/track.rs` | pure | `Monitor`, `Past`, `Clock`: debounce, live alert, latest resolved alert per bank |
| core | `meter/windows.rs` | Windows | `processor_times()` |
| core | `process/windows.rs` | Windows | `System::measure`, `Measured` |
| tray | `palette.rs` | pure | colours of both specs, `Appearance`, WCAG contrast (tests only use it) |
| tray | `scene.rs` | pure | `Scene`: everything the icon, the tooltip and the flyout show; all user-visible strings |
| tray | `icon.rs` | pure | `Picture`, rasteriser for bars, stripe, dashes, pause, stop, lanes |
| tray | `flyout/layout.rs` | pure | `layout(&Scene, …) -> Display`: rectangles, texts, hit targets in device pixels |
| tray | `flyout/draw.rs` | pure | `paint(&Display) -> Vec<[u8; 4]>`: shapes and patterns, anti-aliased |
| tray | `flyout/glyph.rs` | pure | the nine line icons of the mockup as stroke primitives |
| tray | `flyout/place.rs` | pure | `place`: where the window goes; `Toggle`: the click that closes |
| tray | `app/meter.rs` | Windows | the sampling thread, appearance probe, local time |
| tray | `app/flyout.rs` | Windows | the flyout window: class, DIB, text, input, anchoring |
| tray | `app/mod.rs` | Windows | wiring: icon redraw, left click, shared state |

`corelane-core` gets `pub mod meter;` in `lib.rs`. The tray's `lib.rs` gets `pub mod palette; pub mod scene; pub mod flyout;`.

New `windows-sys` features: core `Wdk_System_SystemInformation`, `Win32_System_WindowsProgramming`; tray `Win32_System_Registry`, `Win32_UI_Accessibility`, `Win32_UI_HiDpi`, `Win32_Graphics_Dwm`.

### 1.2 Data flow

```text
serving thread (corelane-core::run::pump)
  Engine ──roster()──▶ Report::Roster ──▶ tray report closure ──▶ Bench.roster
  Engine ◀─reassert()── Input::Reassert ◀── Remote::reassert ◀── flyout "fix" button
         ──▶ Report::Reasserted ──▶ Bench.fix, Monitor::fixed

meter thread (tray app/meter.rs), once a second while Running
  processor_times() ─┐
  System::measure()  ├─▶ meter::Sampler::tick ─▶ Reading ─▶ judge ─▶ Monitor::take
  topology::parked() ┘                                         │
  appearance probe ────────────────────────────────────────────┤
                                                               ▼
                                              Bench (Mutex) + Shared::wake()

window thread (tray app/mod.rs), on NEWS
  scene::compose(status, &Bench) ─▶ Scene ─┬▶ icon::picture ─▶ pixels ─▶ HICON ─▶ NIM_MODIFY
                                           ├▶ scene::tooltip ─▶ szTip
                                           └▶ flyout::layout ─▶ draw::paint ─▶ DIB ─▶ BitBlt
```

`Scene` is composed on the window thread whenever it needs one. Nothing but plain data crosses threads.

### 1.3 Threads and locking

Existing threads stay as they are. One thread is added: `corelane-meter`, started in `run()` after the window exists, stopped and joined in `App::shut_down` (it never waits on anything but its own condition variable, so the join is immediate).

New shared state, in `Shared`:

```rust
struct Bench {
    roster: Roster,               // last Report::Roster
    reading: Option<Reading>,     // last tick, with the Instant it was taken
    monitor: Monitor,
    appearance: Appearance,
    fix: Fix,                     // Idle | Asked { since: Instant } | Failed(String)
    poke: bool,                   // sample now
    stop: bool,
}
bench: Mutex<Bench>, bench_wake: Condvar
```

Rules: the lock is held only to copy in or out, never across a Windows call. The report closure of the serving thread ("must not wait for anything") only stores the roster or the reassert result, sets `poke`, notifies, and calls `Shared::wake`. The meter thread clones the roster under the lock, measures without it, stores the result under it.

Meter loop:

1. Wait on `bench_wake` until the deadline (1 s after the last tick while the status is `Running`, 5 s otherwise), or `poke`, or `stop`. A poke is honoured at most once per 250 ms.
2. Probe the appearance (section 1.5, "Themes"). If it changed, store it and wake the window.
3. If the status is not `Running`, or there is no `CoreMap`: drop the sampler's baseline, clear `reading`, go to 1.
4. `before = processor_times()`; measure roster members (section 2.3); `after = processor_times()`; `parked = topology::parked()`.
5. `reading = sampler.tick(...)`; under the lock: store it, `monitor.take(&reading, clock)`, expire `Fix::Asked` older than 5 s to `Failed("corelane did not answer")`.
6. `Shared::wake()`.

Any Windows error in step 4 makes that tick produce no reading (`reading = None`), says so once in the log (not every second: remember the last error said), and the loop goes on. `scene::compose` treats a reading older than 3 s as absent.

If the thread cannot be started, corelane says so in the log and keeps the static icon.

### 1.4 Redraw policy

- The icon is redrawn on the window thread, in `App::show`, at most once per `NEWS`, and only when what it would show differs from what it shows: `shown` becomes `Option<Shown>` with `Shown { status, pixels: Vec<[u8; 4]>, tip: String }`. If neither pixels nor tip changed, no `Shell_NotifyIconW` call is made.
- One `HICON` is alive at a time (`Icons` with three prebuilt icons goes away). A new one is made with the existing `CreateIconFromResourceEx` path, handed over with `NIM_MODIFY`, and the old one destroyed after the call returned, whether it succeeded or not.
- Icon size: `GetSystemMetrics(SM_CXSMICON)` as today, read again whenever the icon is put in place (`NIM_ADD`), so a taskbar remade after a scale change gets the new size.
- One frame per sample while the flyout is closed. While it is open the bars move (decision D12).
- The flyout repaints on the same `NEWS` when it is visible: layout again, resize if the height changed (bottom edge stays where it is), `InvalidateRect`. `WM_ERASEBKGND` returns 1; `WM_PAINT` blits the back buffer.

### 1.5 The flyout window

**API choice: one software-rendered back buffer, GDI for text only.** The pure painter fills a top-down 32-bit BGRA buffer (bars, tracks, stipple, hatching, dashes, anti-aliased rounded rectangles and line icons). `app/flyout.rs` copies it into a `CreateDIBSection` bitmap selected into a memory DC, draws the texts on top with `DrawTextW`, and `BitBlt`s to the window. Reasons: `windows-sys` has no COM bindings, so Direct2D/DirectWrite would mean hand-written vtables; plain GDI shapes are not anti-aliased and its pattern brushes do not scale with DPI; and a pure painter is testable on Linux like `icon.rs` is today.

- **Class and styles**: class `corelane-flyout` with `CS_DROPSHADOW`; `WS_POPUP`; `WS_EX_TOOLWINDOW | WS_EX_TOPMOST`. Not `WS_EX_NOACTIVATE`: it takes the keyboard. Created on first open, hidden with `ShowWindow(SW_HIDE)` and reused, destroyed in `shut_down`. `GWLP_USERDATA` holds the same `App` pointer the main window has. The back buffer is freed when it hides.
- **Corners**: `DwmSetWindowAttribute(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND)` and `DWMWA_BORDER_COLOR = DWMWA_COLOR_NONE`. Where the first call fails (Windows 10) the window is square and the 1 px edge is drawn square; where it succeeds the edge is drawn with an 8 DIP radius. The mockup's 10 px radius is not reproduced (decision D13).
- **DPI**: the manifest is already per-monitor v2. On open, the window is first moved (hidden) to the anchor, then `GetDpiForWindow` gives the scale `dpi / 96`; every metric of section 3.3 is in DIPs and converted once, in `layout`, with `round(v * dpi / 96)`. `WM_DPICHANGED` and `WM_DISPLAYCHANGE` hide the flyout.
- **Fonts**: `CreateFontW`, face `Segoe UI`, height `-round(px * dpi / 96)`, `FW_SEMIBOLD` for the mockup's 600 and `FW_NORMAL` for its 400 and 500, `CLEARTYPE_QUALITY`. Made on open for the DPI at hand, deleted on hide. `layout` measures through a `Measure` trait (`fn size(&self, text: &str, style: Style, wrap_at: Option<i32>) -> (i32, i32)`); the Windows implementation is `DrawTextW(DT_CALCRECT)`, the test implementation is a fixed width per character.
- **Themes**: `Appearance { light: bool, contrast: Option<Contrast> }`, probed by the meter thread every tick: `RegGetValueW(HKEY_CURRENT_USER, "Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "SystemUsesLightTheme", RRF_RT_REG_DWORD)` (missing or unreadable means dark), and `SystemParametersInfoW(SPI_GETHIGHCONTRAST)` with `HCF_HIGHCONTRASTON`. One value drives both the icon and the flyout (decision D9). No window message is acted on for this: any program can send them (the module comment of `app/mod.rs` says why that matters), and polling costs one registry read a second.
- **High contrast**: `Contrast { canvas, text, highlight }` from `GetSysColor(COLOR_WINDOW, COLOR_WINDOWTEXT, COLOR_HIGHLIGHT)`. Section 3.2 and 3.3 say what changes.
- **Anchoring**: `Shell_NotifyIconGetRect(&NOTIFYICONIDENTIFIER { cbSize, hWnd: main window, uID: ICON, guidItem: zero })`. If it fails, a zero-size rectangle at the x and y the `NIN_SELECT` callback carries in `wparam`. `MonitorFromRect(MONITOR_DEFAULTTONEAREST)` and `GetMonitorInfoW` give the work area. `place(anchor, work, size, gap = 12 DIP, margin = 12 DIP)`: centred on the anchor horizontally, bottom edge `gap` above the anchor's top, then the whole rectangle clamped into the work area shrunk by `margin`. Clamping alone handles a taskbar at the top or the sides and the overflow panel.
- **Opening**: `SetWindowPos(HWND_TOPMOST, …, SWP_SHOWWINDOW)`, `SetForegroundWindow`, `SetFocus`. Opened by keyboard (`NINF_KEY` set) the first focusable row shows its focus ring at once; opened by mouse the ring appears with the first Tab.
- **Dismissal**: `WM_ACTIVATE` with `WA_INACTIVE` (this is the outside click, Alt+Tab, and the menu or a message taking over), `VK_ESCAPE`, a second click on the icon, a status that is `over`. The second click needs care: the mouse-down on the icon deactivates and hides the flyout before `NIN_SELECT` arrives on mouse-up, which would open it again. `Toggle` (pure): on deactivation, if `GetCursorPos` is inside the icon's rectangle, remember `Instant::now()`; a `NIN_SELECT` without `NINF_KEY` within 1 s of that is swallowed once.
- **Keyboard**: `WM_KEYDOWN` on the flyout: Tab and Shift+Tab move through the focusable rows (the fix row, then the review row) and wrap; Enter and Space activate the focused row; Escape hides. Nothing else. The message loop in `run()` is unchanged (no `TranslateMessage`, no `IsDialogMessageW`).
- **Mouse**: `WM_MOUSEMOVE` with `TrackMouseEvent(TME_LEAVE)` for the hover background (`WM_MOUSELEAVE` is `0x02A3`; define the constant locally instead of pulling in `Win32_UI_Controls`), `WM_LBUTTONUP` activates the row under the pointer, `WM_SETCURSOR` shows `IDC_HAND` over a row that can be activated.
- **What it trusts**: the flyout allows no message through the UIPI filter (`ChangeWindowMessageFilterEx` is not called for it). What its two rows can do is bounded: "review" changes what corelane shows, "fix" re-applies cores the configuration already asks for.
- **Narrator**: the window text is `Scene::summary()` (title · verdict), set on every change. There is no UI Automation provider (decision D14).

### 1.6 Coexistence with the menu and the hotkeys

- `CALLBACK`: `WM_CONTEXTMENU` opens the native menu exactly as today. `NIN_SELECT` and `NIN_SELECT | NINF_KEY` now toggle the flyout instead of opening the menu.
- `busy` (a menu or a message is open) keeps the flyout from opening. Opening the menu or a message while the flyout is open hides the flyout by deactivation; nothing else is needed.
- Hotkeys go to the main window (`WM_HOTKEY`) and are untouched. A pause by hotkey while the flyout is open changes the status, the next `NEWS` composes a `Paused` scene, and the flyout repaints as "Paused". The cores stay on it and the meter goes on, without a game.
- The flyout never opens a message box: a failed fix is said in the flyout and in the log.
- `Action`, `menu()`, `Board`, notifications: unchanged.

## 2. Measurement

All CPU time is in Windows' 100 ns units and counts **logical** processor time: one logical processor busy for one second is 10 000 000. Process times and per-processor times are in the same unit, so they compare directly; a physical core with two siblings can be busy for up to 20 000 000 per second. Only what is drawn is per physical core.

### 2.1 The core map (`meter/map.rs`, pure)

```rust
pub struct Core { pub processors: Vec<u8>, pub ids: Vec<CpuSetId> }   // siblings: group-relative index and CPU Set id
pub struct Bank { pub cores: Vec<Core> }                              // physical order: by (group, core)
pub enum Split { Cache, Hybrid }
pub enum CoreMap { Two { split: Split, upper: Bank, lower: Bank }, One(Bank) }
impl CoreMap { pub fn of(topology: &Topology) -> Option<Self> }
```

- `None` when `topology.is_multi_group()` (decision D5).
- `p-cores` resolves: `Two { Hybrid, upper: p-cores, lower: e-cores }`. Otherwise `cache` resolves: `Two { Cache, upper: cache, lower: freq }`. Otherwise `One(all)`. Hybrid first, so that a hybrid processor always reads "P cores" and "E cores" (decision D1).
- Siblings are grouped by `LogicalProcessor::core`, which `GetSystemCpuSetInformation` reported as `CoreIndex`. Group expressions are resolved without modifiers.

Tests (Linux): 9950X3D is 8 over 8 with two siblings each; 9900X3D is 6 over 6; `intel_8p_16e` is `Hybrid`, 8 cores of two over 16 cores of one; `hybrid_ecores_without_l3` is `Hybrid`; 9800X3D and both `dual_ccd` with equal sizes are `One` with 8 and 16 cores; `two_groups` is `None`; every processor of the topology is in exactly one core; cores are in ascending order. To use `topology::testing` from `meter` tests it is already `pub(crate)`.

### 2.2 Processor time (`meter/times.rs` pure, `meter/windows.rs`)

`processor_times() -> Result<Vec<CpuTimes>, MeterError>` calls `NtQuerySystemInformation(SystemProcessorPerformanceInformation, buffer, len, &mut returned)` with room for `topology.processors().len()` records of `SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION` (48 bytes each), fails on a negative `NTSTATUS`, and returns `returned / 48` entries. Entry `i` is the logical processor with group-relative index `i`. The call only reports the calling thread's processor group, which is why multi-group machines have no map.

```rust
pub struct CpuTimes { pub idle: u64, pub kernel: u64, pub user: u64 }   // kernel includes idle
pub struct Load { pub busy: u64, pub total: u64 }                       // a fraction, kept exact
```

Between two snapshots `a` (earlier) and `b` of one processor: `total = Δkernel + Δuser`, `busy = total − Δidle`, all with `checked_sub`; a counter that went backwards, or `Δidle > total`, makes the pair unusable (`None`), and the tick has no reading. Windows now and then takes idle time back, from `idle` and `kernel` alike and by up to a few hundred milliseconds. So snapshots of one pass, and the bounds below, only compare the busy time, `kernel + user − idle`, which that leaves as it was. A tick without a reading leaves the last one on the screen until it is three seconds old.

- **Load of a physical core** (what a bar shows, "Total load"): `Load { busy: Σ busy, total: Σ total }` over its siblings, between `before` of the previous tick and `before` of this one. This is the mean of the siblings' busy fractions (their `total`s agree to within a clock tick).
- **Load of an icon bin**: the same sum over every logical processor in the bin, which is the mean weighted by logical count the icon specification asks for.
- Shown percent: `round(100 · busy / total)`; pixels: `(2 · busy · H + total) / (2 · total)`; `total == 0` is zero load.

### 2.3 Process time and readback (`process/windows.rs`)

```rust
pub struct Measured { pub cpu_time: u64, pub cpu_sets: CpuSetIds }
impl System { pub fn measure(self, process: ProcessKey) -> Result<Measured, ProcessError> }
```

`Handle::of(process)` (identity by creation time, and still running), then `GetProcessTimes` (kernel + user, both as `u64` from the two `FILETIME` halves) and the existing `Handle::cpu_sets` (`GetProcessDefaultCpuSets`). The handle is closed before the call returns: nothing is held open between ticks (decision D7).

Who is measured, each tick, only while the roster has a game:

- every game member: always;
- every managed app: on the first tick after the roster changed, on every fifth tick, and on the tick a poke asked for;
- managed apps that were offenders (section 2.5) at their last readback: every tick, so that their time has a baseline.

A process that answers `Denied` is remembered by key and not asked again while it stays in the roster. `Gone` drops the member for this tick.

Tests (Windows, CI): a child from `testing::Target` measures with empty `cpu_sets`; after `write`ing `some_cpu_sets()` it measures those; `cpu_time` never decreases between two calls; a finished process is `Gone`.

### 2.4 One tick, and the bounds (`meter/sample.rs`, pure)

```rust
pub struct Tick<'a> {
    pub before: &'a [CpuTimes], pub after: &'a [CpuTimes],
    pub parked: &'a [CpuSetId],
    pub roster: &'a Roster,
    pub measured: &'a BTreeMap<ProcessKey, Result<Measured, ProcessError>>,
}
impl Sampler { pub fn new(map: CoreMap) -> Self; pub fn tick(&mut self, tick: Tick<'_>) -> Option<Reading>; pub fn forget(&mut self) }
```

The sampler keeps the previous tick's `before`, `after` and per-process `cpu_time`. The first tick after `new` or `forget` returns `None`.

Processes are read between `before` and `after` of their tick. So the interval any process delta covers lies inside `[before₍ₖ₋₁₎, afterₖ]` (outer) and contains `[after₍ₖ₋₁₎, beforeₖ]` (inner). The busy time only grows, so for the busy time of a bank:

```text
A_min = Σ busy(after₍ₖ₋₁₎ → beforeₖ) over the upper bank's logical processors
A_max = Σ busy(before₍ₖ₋₁₎ → afterₖ) over the same
B_min, B_max likewise for the lower bank
```

This bracketing is "widen bounds for skew": whatever is subtracted from a process time uses the outer value, whatever a process time is subtracted from uses the inner one. No further allowance is added (risk R2).

```text
G = Σ Δcpu_time over game members measured in both ticks
X = Σ Δcpu_time over offending managed apps measured in both ticks   (None when there are none)
```

`G` is `None` ("missing game time") when any game member has no reading or no baseline this tick, when the set of game members differs from the previous tick's, or when a delta is negative. The reading is `inconsistent` when `G > A_max + B_max`.

`Reading` carries: `taken: Instant`, per bank and physical core the `Load` and whether it is parked (every sibling's id is in `parked`), and `game: Option<GameReading>` (`None` when the roster has no game) with `name`, `more` (how many other games), `g`, `x`, `a: Bounds`, `b: Bounds`, `inconsistent`, `game_sets: Assignment`, `app_sets: Assignment`.

The game's name: the root image (`Member::root`) of the game member with the lowest `sequence` (ties and `None`: lowest creation time); the file name without a trailing `.exe` (any case) for `Image::Path`, the name itself for `Image::Name`; through `text::plain`; cut to 40 characters with `…`. `more` is the number of other distinct roots; the title shows `Hades +1`.

### 2.5 Assignments (`meter/sample.rs`, pure)

"Managed apps" are the roster's `apps` whose target lies entirely in the lower bank. An app a rule deliberately puts on upper-bank cores is not one: its time is "other work" (decision D3).

For a class (game members, or managed apps), from each member's target and readback:

| `Assignment` | When | Flyout |
| ------------ | ---- | ------ |
| `Absent` | no members | no rows for the class |
| `Unrestricted` | games only: a member has no target, or reads back an empty set | "Game unrestricted", game rows hidden |
| `Elsewhere` | games only: a member's target is not within the upper bank | "Placement unclear", game rows hidden |
| `Unknown` | a member's readback failed with anything but `Gone` | apps: "App assignments unknown"; games: "Placement unclear"; rows hidden |
| `Known { assigned, extra, offenders }` | otherwise | rows shown |

`assigned`: per core of the class's own bank, whether any sibling is in the union of the readbacks. `extra`: per core of the **other** bank, whether any sibling is in some member's readback and not in that member's target. `offenders`: the members that contribute to `extra`. For apps the readbacks used are the latest ones (up to five ticks old); a fix asks for fresh ones.

Apps whose readback has not been taken yet (first tick) make the class `Unknown` for that tick only.

### 2.6 The verdict (`meter/judge.rs`, pure)

`judge(&Reading) -> Finding`, for a reading with a game and two banks. In order:

1. `game_sets` is `Unrestricted`: `Unclear(Why::GameUnrestricted)`. No alert is raised for a game nothing restricts.
2. `game_sets` is `Elsewhere` or `Unknown`, or the reading is `inconsistent`, or `G` is missing or zero: `Unclear(Why::Inconclusive)`. Exception: parking (step 3) is still reported, since it does not depend on `G`.
3. Any lower-bank core parked: `Alert::Parked { cores }`.
4. `spilled = G.saturating_sub(A_max)`; `10 · spilled ≥ G`: `Alert::Spill { percent: floor(100 · spilled / G) }`. (G − A ≥ 10 % G.)
5. `crowd = A_min.saturating_sub(G)`; `A_min > 0` and `5 · crowd ≥ A_min`: `Alert::Contention { .. }`. (A − G ≥ 20 % A.) With offenders and `render = X.saturating_sub(B_max) > 0`: `source = Some(name)`, `percent = floor(100 · render / A_max)`; otherwise `source = None`, `percent = floor(100 · crowd / A_min)`. `name` is the offender's name as in 2.4, or `"{n} apps"` for several.
6. `app_sets` is `Unknown`: `Unclear(Why::AppsUnknown)`.
7. `kept = G.saturating_sub(B_max)`; `10 · kept ≥ 9 · G`, and `game_sets` is `Known` with no `extra`, and `app_sets` is `Absent` or `Known` with no `extra`: `Finding::Kept`. (The controller check: G − B ≥ 90 % G.)
8. Otherwise `Unclear(Why::Inconclusive)`.

Spill and contention cannot both hold. Parking wins over both because it explains them. Use `u128` for the products.

The stripe of the icon: `Share { on: kept, of: G }` for a `Two` map, `Share { on: min(G, A_max), of: A_max }` for a `One` map (the minimum share of busy time that was the game's); `Stripe::Missing` when `G` is missing; no stripe without a game. The icon floors `span · on / of` to pixels; `of == 0` is zero.

A `One` map never alerts and never checks: its finding is always `Finding::None`.

Tests (Linux): the mockup's data sets as vectors, in hundredths of a second scaled by 100 000, with `min == max`: `good` is `Kept` (900 − 84 = 816 ≥ 810); `spill` is `Spill { 24 }`; `shared` with `x = 400` is `Contention { Some, 21 }`; `unknown` (no `x`) is `Contention { None, 32 }`; `parked` is `Parked { 4 }`; `uncertain` is `Unclear(Inconclusive)`. Edge cases: `G = 0`; `G` missing; exactly on each threshold (10 %, 20 %, 90 %) passes and one unit below does not; `min ≠ max` flips a verdict that the mean would pass; `A_min = 0`; values near `u64::MAX` do not overflow.

### 2.7 Debounce and history (`meter/track.rs`, pure)

```rust
pub struct Clock { pub hour: u8, pub minute: u8 }                       // GetLocalTime, shown as HH:mm
pub struct Past { pub alert: Alert, pub game: String, pub at: Clock }   // alert carries its peak percent
impl Monitor {
    pub fn take(&mut self, reading: &Reading, now: Clock);            // judges the reading itself
    pub fn shown(&self) -> &Finding;            // what the flyout and the tooltip say
    pub fn past(&self, bank: usize) -> Option<&Past>;
    pub fn unreviewed(&self, bank: usize) -> bool;   // detached dashes in the icon
    pub fn fixed(&mut self, now: Clock);        // a verified fix: the live alert becomes history
    pub fn review(&mut self);                   // the review row was expanded
    pub fn dismiss(&mut self);                  // the flyout closed
}
```

- A raw finding of another kind than the one shown takes its place after **3 consecutive** readings of that kind (kind: `Kept`, `Parked`, `Spill`, `Contention`, each `Why`). A reading of the shown kind resets the count and refreshes the payload; while an alert is shown its `percent` (and for parking its `cores`) only grows: the peak is kept.
- A reading with missing `G` neither counts nor resets, unless it carries a parking alert.
- When the roster has no game, the shown finding is dropped at once.
- Whenever a shown alert ends (replaced, game gone, or `fixed`), it becomes `past[bank]` with `at = now`, replacing what was there, and `reviewed` becomes false. Bank: `Contention` is 0 (upper), `Spill` and `Parked` are 1 (lower).
- `past` survives the game's exit ("through exit"). It is cleared by `dismiss()` after a `review()`, and lost when corelane exits: it is not written anywhere.
- `review()` makes `unreviewed` false for both banks at once.

Tests (Linux): two alerting readings do not raise, three do; an alert survives two clean readings and ends on the third; the peak is kept; the ended alert is in `past` with the clock of its end; a newer one replaces it per bank and leaves the other bank's; review then dismiss clears; dismiss without review keeps; the game's exit ends the alert and keeps the history; `fixed` moves and resets.

### 2.8 The roster and the remedy (`engine.rs`, pure)

```rust
pub struct Member {
    pub process: ProcessKey,
    pub image: Option<Image>,
    pub sequence: Option<u64>,
    pub root: Option<Image>,            // games: the image of the game it belongs to
    pub target: Option<CpuSetIds>,      // the CPU Sets the configuration in force asks for, if any
}
pub struct Roster { pub games: Vec<Member>, pub apps: Vec<Member> }      // Default, Clone, PartialEq, Eq, Debug
impl<P: Processes> Engine<P> { pub fn roster(&self) -> Roster }
```

From `known`, skipping `unaccounted` records: a process with `setup.game_rule(role)` is a game (`root` is its own image for `Role::Rule`, `lineage[process]` for `Role::GameChild`; `target` is `setup.wanted(role, CpuSets, background_on)`); any other process for which `wanted(.., CpuSets, ..)` is `Some` is an app. Everything else is in neither list.

`pump` publishes `Report::Roster(roster)` at the top of a loop iteration when a flag says the engine was touched since the last look, at least 200 ms have passed since the last one published, and the roster differs from that one. While the flag is set the `recv_timeout` wait is capped at what is left of the 200 ms. The flag is set by every iteration that handled an input or went over the processes. A pause therefore publishes an empty roster.

The remedy:

```rust
pub enum Reassertion { Verified, NoTarget, Failed(ApplyError), Differs }
pub struct Reasserted { pub process: ProcessKey, pub outcome: Reassertion }
impl<P: Processes> Engine<P> {
    pub fn reassert(&mut self, processes: &[ProcessKey]) -> Result<(Vec<Notice>, Vec<Reasserted>), JournalError>
}
```

For each key: **identity check**: it is in `known` and not `unaccounted`; **rule check**: `setup.wanted(role, CpuSets, background_on)` is `Some((value, source))` under the configuration in force. Failing either: `NoTarget`, untouched. The rest go through `Applier::apply` in one call. That keeps the journal's promises: a value someone else set is written down as what to go back to before the target replaces it. Each gets a `Notice::Placed` (so the log says it), `asked` is updated as `ask` does, `Gone` forgets the process. Then **readback**: `Applier::current(process, CpuSets)` (new, reads through `processes`) equals the target: `Verified`; anything else: `Differs`.

`Input::Reassert(Vec<ProcessKey>)`, `Remote::reassert(&self, processes: Vec<ProcessKey>) -> bool` (through `ask`), handled in `pump` when not paused: tell the notices, then `report(Report::Reasserted(results))`. While paused it reports `Reasserted(vec![])`. `text::report` returns `None` for both new reports; `model::after` returns `None` for both.

This is the one place corelane sets a value twice. `docs/how-it-works.md` says "It asks for each setting once… corelane does not fight over it"; PR 5 adds that the core map's button asks again, once, because a person asked.

## 3. Rendering reference

### 3.1 Icon geometry (`icon.rs`, pure)

```rust
pub enum Picture { Lanes, Pause, Stop, Bars(Bars) }
pub struct Bars { pub rows: Rows, pub stripe: Option<Stripe> }
pub enum Rows { Two { upper: Row, lower: Row }, One(Row) }
pub struct Row { pub cores: Vec<(Load, u8)>, pub alert: bool, pub past: bool }   // physical order; load and logical count
pub enum Stripe { Share { on: u64, of: u64 }, Missing }
pub fn pixels(picture: &Picture, size: u32, palette: &IconPalette) -> Vec<[u8; 4]>
pub fn image(picture: &Picture, size: u32, palette: &IconPalette) -> Vec<u8>
```

**Raster size.** The specification defines 16, 20, 24 and 32 px. For a requested `size`, choose the layout size `L` among those and an integer `k ≥ 1` that maximise `L · k ≤ size`, preferring the larger `L` on a tie (28 → 24×1, 36 → 32×1, 40 → 20×2, 48 → 24×2, 64 → 32×2). Draw at `L`, repeat every pixel `k × k`, centre in `size` with the remainder transparent. `Lanes` is the exception: it keeps the existing soft-edge code and fills the whole `size`. A size below 16 does not occur (`SM_CXSMICON` is at least 16); should one be asked for, draw `Lanes`.

| L | unit `u` | stripe `s` | row, desktop | row, game | row, one group | dash `d` | pause pillar | stop square | most columns |
| -- | -- | -- | -- | -- | -- | -- | -- | -- | -- |
| 16 | 1 | 2 | 7 | 6 | 13 | 2 | 4×12 | 10 | 8 |
| 20 | 1 | 2 | 9 | 8 | 17 | 2 | 5×14 | 12 | 8 |
| 24 | 1 | 2 | 11 | 10 | 21 | 3 | 6×18 | 16 | 8 |
| 32 | 2 | 4 | 14 | 12 | 26 | 4 | 8×24 | 20 | 16 |

(One-group row = `L − s − u`.)

**Columns of a row.** `n` cores, `m` = most columns. If `n ≤ m`, one bin per core. Otherwise `per = ceil(n / m)`, `bins = ceil(n / per)`, contiguous in physical order, the first `n mod bins` bins one core longer when `n` does not divide. A bin's load is the sum of its cores' `Load`s (2.2). Sort bins by load, busiest first (stable; compare `busy_a · total_b` with `busy_b · total_a` in `u128`). Column width `w = floor(L / bins)`, first column at `x0 = floor((L − bins · w) / 2)`. This reproduces the table of the specification (8 columns: 2/2/3/4; 6 columns: 2/3/4/5; 16 E cores pair below 32 px).

**Rows.** `h` is the row height: "game" when there is a stripe, "desktop" otherwise; the one-group height in both cases for `Rows::One`.

- Upper row and the one-group row: rows `0 .. h`. Baseline: the bottom `u` rows of it. Bars grow up from the baseline.
- Lower row: rows `L − h .. L`. Baseline: its top `u` rows. Bars grow down.
- Bar height of column `i`: `round(load · (h − u − reserve))`, `reserve = s + u` when `past`, else 0. Colour: `load[i % 2]`, or `alert[i % 2]` when `alert`.
- Baseline, no alert: every column in its own colour, solid. With `alert`: `alert[0]`, dashes of `d` on and `d` off from `x0` across the row's columns. The dash is `d` from the table, not the column width.
- `past` (an unreviewed resolved alert on this bank): dashes as above, `s` thick, colour `alert[0]`, at the outer edge (rows `0 .. s` for the upper row, `L − s .. L` for the lower).
- `Rows::One` ignores `alert` and `past`.

**Stripe.** Rows `(L − s) / 2 .. (L + s) / 2` for `Two`, `L − s .. L` for `One`. It spans **only the core columns**: from the smaller `x0` of the rows to the larger right edge (the mockup draws the full 16 px in the 6 + 6 case; that is the known defect). `Share`: the first `floor(span · on / of)` pixels solid in the game colour; the rest a checkerboard: lit where `(x / u + (y − y0) / u)` is even. `Missing`: diagonal ticks across the whole span: lit where `(x / u + (y − y0) / u) mod 4 == 0`.

**Pause**: two pillars `w × h` from the table, vertically centred, the first at `x = floor((L − 3w) / 2)`, the second mirrored (`L − x − w`). **Stop**: the square, centred. **Lanes**: the existing three bars and soft-edge code, in the pause colour. Used for `Starting`, and for `Running` without a fresh reading.

**High contrast** (`IconPalette::Contrast`): every pixel of the raster is first filled opaque with `canvas`; all ink is `text`; odd columns are stippled (lit where `(x / u + y / u)` is even), every column of an alert row is stippled ("checkered alerts"); baselines, dashes and the stripe as above.

Tests (Linux): at 16 px with eight equal loads the columns are 2 wide and alternate colours; 6 columns at 16 start at x = 2 and the stripe covers x 2..14 only; 16 cores at 16/20/24 make 8 bins and at 32 make 16; bins are sorted busiest first and a tie keeps physical order; bar heights for 0, 50 and 100 % at every size and row kind; `past` shortens bars by `s + u` and draws the edge dashes; alert dashes are 2/2/3/4 long; the stripe's solid length floors (15.9 of 16 is 15); `Missing` has no solid run; pause and stop match the table at each size; 40 px is the 20 px picture doubled; high contrast has no transparent pixel; the image layout test stays.

### 3.2 Colours (`palette.rs`, pure)

Icon, against the taskbar (`light` from the appearance):

| | load | alert | game | pause | stop |
| -- | -- | -- | -- | -- | -- |
| dark (`#1c1c1c`) | `#657589` `#8292a7` | `#ff9958` `#ffcb85` | `#fffff0` | `#e7eaef` | `#ff7c72` |
| light (`#eeeeee`) | `#748195` `#576578` | `#8a2800` `#601a00` | `#00090c` | `#3a424e` | `#b51e33` |

Flyout:

| | panel | fg | dim | ok | warn | stop | slate | load | track | hover | edge |
| -- | -- | -- | -- | -- | -- | -- | -- | -- | -- | -- | -- |
| dark | `#1c1c1c` | `#fafafa` | `#b5c3d6` | `#70e6bc` | `#ffb277` | `#ff7c72` | `#8295b4` | `#94a9c2` | `#34383d` | `#292929` | `#3e3e3e` |
| light | `#eeeeee` | `#171717` | `#455367` | `#004331` | `#8a3300` | `#b51e33` | `#576a8b` | `#50647c` | `#d2d7dd` | `#e3e3e3` | `#cecece` |

(`edge` is the mockup's translucent edge blended onto the panel.) In high contrast: panel, track and hover are `canvas`; every other colour is `text`; focus and hover outlines are `highlight`.

Tests (Linux): a WCAG contrast function reproduces every ratio the specifications state, to two decimals: icon dark 3.62/5.37, 8.07/11.47, 16.89, 14.13/6.80; icon light 3.40/5.12, 7.59/11.00, 17.33, 8.75/5.66; game against load ≥ 3.14; adjacent loads ≥ 1.48; alert against load or game ≥ 1.47; loads on the hover strips (`#292929`, `#e3e3e3`) ≥ 3.09 and 3.08; flyout game, apps, alert ≥ 4.7 on the panel; game against apps ≥ 1.98; load on track ≥ 4.1. (All of these were checked while writing this plan and hold.)

### 3.3 Flyout layout (`flyout/layout.rs`, pure; DIPs)

Width 312. The mockup's container queries are responses of the gallery, not of the flyout: use its base styles.

- **Hero**: padding 11 top and bottom (19 for the solo panels), 15 at the sides. Glyph 28 (controller; pause or stop for those states; none for "Starting"), gap 8, title 18 semibold (line 22, one line, ellipsis), then the badge 19, 6 after the title. Right-aligned at 297: glyph 18 (windows), gap 5, "Managed apps" 12 in slate; shown when there is a game, a `Two` map and at least one managed app. A subtitle sits 3 below the title: 13 regular in dim, line 18, at most three lines, ellipsis.
- **Notice** (only for an `Unclear` finding): 13 regular in dim at x 15, line 18, 11 below it.
- **Bank**: 1 px line in `edge`, padding 10 and 15. Name at x 15, 13 semibold, centred on the 39-high load row; the cells from x 115, 182 wide: gap 4 (2 when more than eight cells), cell `i` of `n` from `floor(i · (W + gap) / n)` to `floor((i + 1) · (W + gap) / n) − gap` in device pixels. A cell: track with radius 3, filled from the bottom with the load. A parked core: no track, a 1 px dashed outline (3 on, 3 off) in warn, the pause glyph 14 centred, clipped to the cell.
- **A bank with the live alert**: name in warn; 8 extra below the load row; in it, from 2 to 4 below the cells, a line of dashes 4 on, 4 off in warn across the cells.
- **Mark rows**, 4 below what is above, 19 high: label 12 regular at x 15, glyph 19 ending at x 105, cells as above but 8 high, radius 2, centred. A lit cell is filled; an unlit one is not drawn. "Assigned" with the controller in ok (game) or the windows glyph in slate (apps); "Extra" in warn: lit cells are diagonal stripes (2 on, 3 off, 130°) with a 1 px outline.
  - Upper bank: Assigned (game), then Extra (apps) when the live alert is `Contention` and apps have `extra`.
  - Lower bank: Assigned (apps), then Extra (game) when the live alert is `Spill` and the game has `extra`.
  - No mark rows without a game, for a `One` map, or for a class whose `Assignment` is not `Known`.
- **Rows below the banks**, each with a 1 px line in `edge` above, 42 high, padding 15, gap 8:
  - *fix* (focusable): glyph 18 (windows or controller), text 13 semibold in warn, arrow 15 at the right. Shown when the status is `Running` and the live alert has offenders to move: `Contention` with offenders among the managed apps ("Move … to other cores", windows glyph), or `Spill` with offenders among the game's processes ("Keep … on game cores", controller glyph). Never for parking. While `Fix::Asked` it is drawn in dim and does nothing.
  - *note* (not focusable), in place of the fix row for a live alert without one: glyph (pause for parking, else the triangle), text 13 semibold in warn.
  - *failed* (not focusable), below the fix row after a fix that was not verified: triangle, text 13 regular in warn.
  - *review*: back glyph 18 in warn, the time 12 regular in fg, the issue 12 regular in dim, chevron 15 at the right (turned upside down when expanded). Focusable and expandable unless a fix row is shown ("repair takes priority": then it is plain text without the chevron). It shows the newer of the two past alerts.
  - *proof*, when expanded: padding 16 and 13 below; per past alert (upper bank first) one line 13 semibold `HH:mm · game`, then the sentence 13 regular wrapped, line 19; 7 between two.
- Hover: the row's rectangle in `hover`. Focus ring: 2 px, inset 3, in the row's text colour.
- High contrast: 1 px `text` frame around the window; a 1 px dotted `text` outline on every track; every second cell's fill stippled in 2 px squares; the apps' lit marks hatched horizontally (2 on, 2 off), the game's solid; hover and focus outlined 2 px in `highlight`.

`Display { width, height, shapes: Vec<Shape>, texts: Vec<Text>, targets: Vec<Target> }` in device pixels. `Shape` covers: rectangle, rounded rectangle, bottom-filled cell, dashed line, dashed and dotted outline, stipple, hatch, diagonal stripes, glyph. `draw::paint` anti-aliases with coverage, as `icon::overlap` does for rectangles and by distance to the segment for strokes (round caps, width 1.8 on the glyph's 24 grid).

Glyphs (`glyph.rs`), from the paths in the mockup, as lines, flattened quadratic curves and arcs: controller, windows, alert triangle, ok (filled disc with a tick in the panel colour), unclear (ring with a question mark), pause, stop, back, chevron, arrow.

Tests (Linux, fixed-width `Measure`): height of the main states at 96 dpi; every metric doubles at 192 dpi; eight cells of 182 px are 19 or 20 wide and end exactly at the right edge; sixteen use gap 2; a load of 50 % fills half the cell; a parked core has no fill; the alert bank has its dashes and the other has none; Extra rows only under the conditions above; targets: fix then review in order, none in solo states; review is not a target while a fix row shows; a long game name is cut and never overlaps the tag; painter: a filled cell's pixel colours, an unlit mark leaves the panel colour, a rounded corner pixel is blended, a glyph stays inside its box.

### 3.4 What is shown when (`scene.rs`, pure)

`compose(status: &Status, bench: &BenchView, now: Instant) -> Scene`.

| State | Icon | Title · subtitle | Badge | Banks |
| ----- | ---- | ---------------- | ----- | ----- |
| `Starting` | lanes | Starting | none | none (solo) |
| `Paused` | pause | Paused | none | loads only, no marks |
| `Stopped(why)` | stop | Stopped · first line of `why` | none | none (solo) |
| `Running`, no fresh reading | lanes | Running | none | none (solo) |
| running, no game | bars, desktop rows | No game | none | loads only |
| game, one group | tall row and stripe | name · No split needed | none | "All cores", loads only |
| game, `Kept` | bars, stripe | name | ok, in ok | loads and marks |
| game, alert | bars, stripe, alert row | name | triangle, in warn | loads, marks, alert bank |
| game, `Unclear` | bars, stripe | name, notice below | unclear, in dim | loads; marks unless hidden (2.5) |

Hero glyph colour: ok when there is a game and a `Two` map; otherwise warn for a live alert, stop for `Stopped`, dim.

Bank names: `Cache`: "Game cores", "Other cores"; `Hybrid`: "P cores", "E cores"; `One`: "All cores".

Strings, exactly:

- Check: `At least 90% of game CPU time on {upper bank name}` (tooltip and window text only; decision D15).
- Issues: `Other cores parked`, `Game on other cores`, `{source} on game cores` with source the app's name when proven, else `Other work`. These say "game cores" and "other cores" on hybrids too.
- Notices: `Game unrestricted`, `App assignments unknown`, `Placement unclear`.
- Fix: `Move {app} to other cores`, `Keep {game} on game cores`. Note: `{issue}`, or `Now · {issue}` when there is a past alert.
- Review row: `{HH:mm} {issue}`. Proof: `{HH:mm} · {game}`, then `At least {N}% of game CPU time ran on other cores.`, or `{source} used at least {N}% of busy time on game cores.`, or `{n} other cores were parked.` (`1 other core was parked.`).
- Failed fix: `Not confirmed: {why}`, with `why` the `Display` of the `ApplyError`, or `the cores read back differ`, or `nothing to change`, or `corelane did not answer`, or `corelane could not take that just now`.
- Marks: `Assigned`, `Extra`. Tag: `Managed apps`.
- Tooltip: `corelane: {word}` as today for `Starting`, `Paused`, `Stopped`; while running `corelane: {title}`, then ` · {check or issue or notice}` when there is one, then ` · {HH:mm} · {issue}` for each unreviewed past alert. `field::<128>` cuts it safely.

`icon::picture(&Scene)`: rows from the reading; `alert` on the live alert's bank; `past` where `Monitor::unreviewed`; stripe when there is a game.

## 4. Steps

### PR 0: `docs(design)`

Open a pull request from this branch with the design commit and this file. Nothing to build.

### PR 1: `feat(engine): tell who is a game and who is managed, and place again on request`

**1.1 Roster.** `engine.rs`: `Member`, `Roster`, `Engine::roster` (2.8). Tests in `engine/tests.rs` with the existing `Fake` and `CONFIG`: a game and its child are games with `root` the game's image and the `cache` target; with the game running an ordinary program is an app with the `freq` target and `steam.exe`, a Windows-directory program and the engine's own process are in neither; without a game nobody is an app (`when` defaults to `game-running`); `encoder.exe` (non-game rule with cores) is an app with and without a game; `voice.exe` (`all`) is in neither; a game whose rule is inactive on a 9800X3D is a game with `target: None`; after `release()` the roster is empty; an `unaccounted` process is left out.

**1.2 Reassert.** `apply.rs`: `Applier::current`. `engine.rs`: `Reassertion`, `Reasserted`, `Engine::reassert`. Tests: a background program whose cores someone changed (`Fake::set`) is put back on `freq`, is `Verified`, gets a `Placed` notice, and on `stop()` returns to the value the someone gave it, not to the original; a process that already has its target is `Verified` and unchanged; a key the engine does not know, and `voice.exe`, are `NoTarget`; a refusing process is `Failed(Process(Denied))`; a process whose write "succeeds" but reads back differently (add a `Fake` switch that ignores writes) is `Differs`; an exited process is forgotten.

**1.3 Reports and requests.** `run.rs`: `Report::Roster`, `Report::Reasserted`, `Input::Reassert`, `Remote::reassert`, the throttle in `pump` (add `roster_apart: Duration` to `Pace`; production 200 ms). `text.rs`: `None` for both. `crates/corelane-tray/src/model.rs`: `after` returns `None` for both. Tests in `run/tests.rs` (Windows, CI), with the existing `World`: a roster with the game arrives after `Ready`; an exit publishes a roster without it; a burst of starts publishes fewer rosters than starts; `Remote::reassert` yields `Reasserted` with one result per key; while paused it yields an empty one.

Verify, then CI. No behaviour changes for a user: nothing consumes the new reports yet. Risk in the PR description: "none; the engine is only asked more".

### PR 2: `feat(meter): measure core load and where a game's processor time went`

**2.1** `meter/map.rs` with the tests of 2.1. Add an ignored `hardware_ryzen_9950x3d_the_core_map_is_eight_over_eight` (`#[cfg(windows)]`, uses `topology::detect`).

**2.2** `meter/times.rs` with tests: a delta of two snapshots; idle included in kernel; a counter going backwards is `None`; core load sums siblings; percent and pixel rounding (half rounds up); `total == 0`.

**2.3** `meter/windows.rs`: `processor_times`, `MeterError { Os(i32) , Malformed }` with `Display`. `Cargo.toml` features. Tests (Windows, CI): as many entries as `topology::detect()` has processors on a single-group machine; two calls 50 ms apart: the busy time of no processor decreases; **calibration**: spin one thread for 300 ms between two calls; this process's `GetProcessTimes` delta (through `System::measure` of `System.key(std::process::id())`) is at most the machine's total busy delta over the bracketing snapshots plus one clock tick (156 250) per logical processor, and at least 200 ms. The tolerance is for the test only.

**2.4** `process/windows.rs`: `Measured`, `System::measure`, with the tests of 2.3.

**2.5** `meter/sample.rs`: `Sampler`, `Tick`, `Reading`, `Assignment` (2.4, 2.5). Tests with hand-made snapshots, rosters and measurements: first tick is `None`; inner and outer bounds differ exactly by what happened between `before` and `after`; a new game member makes `G` missing for one tick; a member that vanished makes it missing; parked needs every sibling; each `Assignment` variant; `extra` only counts ids outside the member's own target; an app with an upper-bank target is not a managed app; offenders; `X` only over offenders; the name rules (path, bare name, `.EXE`, 40 characters, `+1`).

**2.6** `meter/judge.rs` with the tests of 2.6.

**2.7** `meter/track.rs` with the tests of 2.7.

Verify, then CI. Nothing uses the module yet; a user sees no change.

### PR 3: `feat(tray): draw core load, the game stripe and alerts in the icon`

**3.1** `palette.rs` with the tests of 3.2.

**3.2** `icon.rs`: `Picture`, `IconPalette`, the rasteriser of 3.1; `model::Glyph` stays for the three static looks and `Picture::of_glyph` maps it. Existing tests adapted (lanes keep their geometry; pause and stop get the table's), new tests of 3.1.

**3.3** `scene.rs`: `Scene`, `compose`, `tooltip`, `summary`, the strings of 3.4; `icon::picture`. `model::tooltip(status)` stays and `scene::tooltip(&Scene)` uses it for the three static states; the app calls `scene::tooltip`. Tests: one per row of the table in 3.4; every string; the tooltip with zero, one and two past alerts and its cut at 127 units; a stale reading falls back to lanes.

**3.4** `app/meter.rs`: the thread of 1.3, `Appearance::probe`, `clock()` (`GetLocalTime`). `app/mod.rs`: `Bench` in `Shared`; the report closure in `serve` stores `Report::Roster`; `run()` starts the thread, `shut_down` stops it; `App::show` and `notice` use `Shown` and one `HICON` (1.4); `Icons` is removed. Tray `Cargo.toml` features `Win32_System_Registry`, `Win32_UI_Accessibility`. Tests (Windows, CI): `Appearance::probe` returns; `clock()` is a valid time.

**3.5** Docs: the icon table in `docs/commands.md` ("The icon and its menu") describes bars, stripe, dashes, pause, stop; one paragraph in `docs/how-it-works.md` under "How it notices programs": while running it reads the processors' busy time once a second, and while a game runs the processor time and cores of the game and of the programs it moved, and keeps none of it.

Verify, CI, then manual script M1 to M4 (section 6). Left click still opens the menu in this PR. Risk: "the icon is redrawn up to once a second; a fault in the meter thread would end the program, after which the next start puts everything back".

### PR 4: `feat(tray): open a core map from the icon`

**4.1** `flyout/glyph.rs`, `flyout/draw.rs` with painter tests.

**4.2** `flyout/layout.rs` with the tests of 3.3. No fix row yet: a live alert always gets the note row.

**4.3** `flyout/place.rs`: `place` and `Toggle`. Tests: bottom taskbar (above the icon, centred); icon near the right edge (clamped); taskbar at the top (clamped below it); at the left; an anchor in the overflow panel; a panel taller than the work area keeps its top on screen; toggle swallows one select within a second and none after; a keyboard select is never swallowed.

**4.4** `app/flyout.rs` and wiring in `app/mod.rs` (1.5, 1.6): `NIN_SELECT` toggles the flyout; the review row calls `Monitor::review` and repaints; hiding calls `Monitor::dismiss`; both then call `App::show` so the icon follows. Tray `Cargo.toml` features `Win32_UI_HiDpi`, `Win32_Graphics_Dwm`. Tests (Windows, CI): text measurement and drawing into a DIB at 96 and 192 dpi leave non-panel pixels inside the text's rectangle and none outside; the window class registers and a hidden window is created and destroyed.

**4.5** Docs: `docs/commands.md`: the left button opens the core map, the right button the menu, with a short description of the map and what its marks mean ("permission, never execution"); `README.md` step 6 mentions it in one clause; `docs/troubleshooting.md` gains "The core map says…" entries for `Other cores parked` (link to Game Mode), `Game on other cores`, `… on game cores`, `Game unrestricted`, `Placement unclear`.

Verify, CI, then M5 to M10.

### PR 5: `feat(tray): put a program back on its cores from the core map`

**5.1** `scene.rs` and `flyout/layout.rs`: the fix row, the failed row, "repair takes priority" for the review row; `Fix` state in the scene. Tests: the fix row appears only with offenders and a live alert of the matching kind; its label for one app, several apps, the game; it is inert while `Asked`; the failed row's texts; the review row loses its chevron and target.

**5.2** `app/mod.rs` and `app/flyout.rs`: activating the fix row sends `Remote::reassert(offenders)` and sets `Fix::Asked`; not taken: `Fix::Failed`. The report closure handles `Report::Reasserted`: every outcome `Verified` (and at least one): `monitor.fixed(clock())`, `Fix::Idle`, poke the meter, which reads every managed app back on that tick ("verify readback and resample"); otherwise `Fix::Failed(reason of the first that was not)` and a line in the log. The mockup's instant success is the "demo simulates success" of the specification, not behaviour to copy.

**5.3** Docs: `docs/how-it-works.md` ("It asks for each setting once…") and `docs/commands.md` say what the button does and that it is undone like every other change.

Verify, CI, then M11 and M12.

## 5. Decisions, cuts and deferrals

Decisions where the specifications are silent or the code pulls another way:

- **D1. Which split.** From the processor alone, hybrid first, then cache (2.1). The configuration does not choose the banks; it is compared against them.
- **D2. "Matching assignments"** means within the bank, not equal to it: `cache:no-smt` and `cache:no-core0` match. A game whose rule points outside the upper bank is "Placement unclear".
- **D3. Managed apps** are processes the engine currently wants CPU Sets for, that are not games, with a target inside the lower bank. Programs `[background]` leaves alone are "other work".
- **D4. Debounce.** Three consecutive readings to change what is shown (2.7). The specification gives thresholds per sample; without this the badge and the alert row would flicker every second. The stripe and the bars are not debounced.
- **D5. More than 64 logical processors**: no map, static lanes icon, flyout says "Running". `NtQuerySystemInformation` reports one processor group, and corelane's processors have at most 32.
- **D6. The roster comes from the engine**, as a report. Rebuilding it in the tray from `Placed` and `Released` notices would miss exits, games with inactive rules and values that were already set.
- **D7. No handle is kept open** between ticks, not even to the game. `docs/how-it-works.md` promises the narrowest rights for as short as it takes, and anti-cheat software looks at who holds handles to a game. The price is about six system calls per measured process per tick; managed apps are read back every fifth tick to keep that small.
- **D8. The remedy goes through the engine and the journal**, not straight to `SetProcessDefaultCpuSets`: otherwise it would be the one change corelane cannot undo. It is offered only for processes whose readback has cores outside their own target in the other bank.
- **D9. Theme** follows `SystemUsesLightTheme` for the icon and the flyout alike, polled.
- **D10. Time of a past alert** is when it ended (the mockup stamps the moment of the fix), from `GetLocalTime`.
- **D11. Parked cores** show the pause mark whenever every sibling is parked, whatever load they report; the alert needs a game and at least one parked lower-bank core.
- **D12. Animation (superseded).** First there was none. Now the bars move as [`icon.md`](icon.md) says while the flyout is open, also when Windows animations are off: they are a live meter. The icon geometry, sorting and load colours described in this plan are superseded with it.
- **D13. Corner radius** is Windows' (8 DIP on Windows 11, square on Windows 10), not the mockup's 10 px.
- **D15. The check's sentence** is in the tooltip and the window text, as in the mockup, not in the panel.
- **D16. Left click** no longer opens the menu. `docs/commands.md` said either button did.
- **D17. Sizes between the four specified** are drawn at the largest that fits, scaled by whole numbers (3.1).
- **D18. Proof text**: the bold `HH:mm · game` is a line of its own; GDI cannot wrap text of two weights in one paragraph.

Mockup defects not to copy:

1. The game stripe spans all 16 px in the 6 + 6 case. It must span only the core columns (3.1).
2. The fix buttons switch to "good" at once. They must wait for the engine's readback and a new sample (PR 5).
3. Alert dashes are as long as a column is wide. The specification fixes them per icon size.
4. The fix label is chosen by whether app time is known, which mislabels a contention alert without it. Here the alert's kind chooses.

Cut or deferred, with reasons:

- **D14. UI Automation provider** for the flyout: needs hand-written COM. Mitigated by the window text, the tooltip and the unchanged native menu. Worth its own issue.
- **Hover titles inside the flyout** ("Total load", "Parked", per-mark descriptions): would need a tooltip control; the captions say the same.
- **Timelines and diagnostic sheets**: cut by the specification.
- **Skipping icon redraws under a full-screen game**: possible with `SHQueryUserNotificationState`; not needed for correctness.
- **Persisting past alerts** across restarts: the specification keeps them "through exit" only.
- **Icon size per monitor**: stays `SM_CXSMICON` of the primary monitor, as today.

## 6. Risks and testing on Windows

- **R1. A panic ends the program** that holds processes changed. Rule 0, review for it in every PR, and the journal recovers on the next start.
- **R2. The bounds assume** Windows accounts a thread's time and its processor's busy time consistently. The calibration test (step 2.3) checks it on CI; M3 checks it on the target processor. If a pinned, saturating game ever shows a spill on M3, add an allowance to `A_max` and `B_max` in `judge` and say so in the PR.
- **R3. Contention is relative** (20 % of busy time on the game cores). A light game next to ordinary system work can alert for long stretches. The specification fixes the threshold; M9 records how it behaves, and the result goes into the PR description.
- **R4. Another administrator's account.** Started with someone else's credentials, `HKEY_CURRENT_USER` is theirs and the theme may be wrong. Cosmetic.
- **R5. Shell behaviour** that hosted CI cannot show: `Shell_NotifyIconGetRect`, foreground activation from the icon, the second click, the overflow panel, DPI changes. Covered by M5 to M8.
- **R6. Protected games** may refuse `OpenProcess`. Then game time is missing: diagonal ticks and "Placement unclear". By design.

**Manual script** (Windows 11 on a Ryzen 9 X3D with two complexes; run the release build from an elevated terminal; use a configuration with a game rule on `cache` and `[background]` on `freq`; a CPU load tool stands in for a game where that is easier):

- **M1** Start: lanes, then two rows of bars within two seconds. Load one core: one column grows in place, and the same one on the core map. With the map open both fall together and leave a cap behind, also with animation effects off in Windows. Compare a bar with Task Manager's logical processors.
- **M2** Taskbar light and dark (Settings > Personalisation > Colours), a contrast theme, 100/125/150/200 % scale (sign out between): the icon is sharp, the right palette, opaque only in the contrast theme.
- **M3** Start the game: rows shorten, the stripe appears and is mostly solid; pin the load tool to the game's cores at full load for five minutes: no alert appears.
- **M4** Pause, resume, stop by a broken configuration, exit: pause pillars, bars again, square, icon gone. Restart Explorer: the icon returns live.
- **M5** Left click: the map opens above the icon within the work area; right click: the menu, as before. Click outside, Escape, a second click on the icon: it closes and stays closed. Repeat with the icon in the overflow panel, the taskbar on a second monitor with another scale, and Windows 10 with the taskbar at the top if a machine is at hand.
- **M6** Win+B, arrow to the icon, Enter: opens with a focus ring; Tab and Shift+Tab cycle; Enter activates; Escape closes. Narrator reads the title and verdict on open.
- **M7** The map against the mockup, dark and light, and a contrast theme: every state reachable (no game, game kept, unclear, one group by a configuration without groups, paused, stopped).
- **M8** Hotkey pause while the map is open: it becomes "Paused" without closing. Open the menu while it is open: it closes.
- **M9** Alerts: move the game with Task Manager's affinity off its cores (spill); run the load tool unmanaged on the game's cores (contention, "Other work"); turn Game Mode on with AMD's optimizer (parking). Each: icon row recoloured with a dashed baseline, alert row in the map; after it ends: dashes at the row's edge, the time in the review row; expanding it clears the dashes; closing clears the row. Note how often a light game alone raises contention (R3).
- **M10** Quit the game with an alert in history: "No game" with the review row still there.
- **M11** Give a background program the game's cores with another tool: "Extra" row, "Move … to other cores". Press: the log has the placement, the row and the Extra marks go within two seconds, the alert is history. Exit corelane: the program has what the other tool gave it.
- **M12** Press the fix for a program that exits or refuses meanwhile: "Not confirmed: …", the button is back, nothing else changed.
