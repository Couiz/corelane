<div align="center">
<img src="assets/icon.svg" width="96" alt="">

# corelane

Room on the processor for the program that matters most, such as a game, a renderer or a video editor, on Windows.

[Get started](#get-started) · [Configuration](docs/configuration.md) · [Undo](#undo) · [Help](#help)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/lanes-dark.svg">
  <img src="assets/readme/lanes-light.svg" width="720" alt="A 16-core Ryzen 9 X3D twice: everything crowded onto the V-Cache cores, then separated by corelane.">
</picture>

<sub>Top: Game Mode with AMD's driver parks the other cores. Bottom: corelane.</sub>

</div>

## What it does

You say which programs matter most: a game, Blender, a video editor, a music program. corelane calls them main programs and moves the others out of their way, by rules that name cores by role.

Games are where it began. Half the cores of a Ryzen 9 X3D have 3D V-Cache. The usual fix parks the others during a game, so the game shares its cores with everything else. corelane separates the two by itself.

- **A main program gets the cores you choose**: the V-Cache cores for a game, every core for a renderer. A rule names a program or a whole game library; what the program starts comes along.
- **Everything without a rule moves aside while a main program runs**, then gets its cores back. Windows itself, services and known anti-cheat, launchers and graphics driver tools stay where they are.
- **Nothing permanent.** CPU Sets tell Windows which cores a program should prefer, without locking it there. No registry, power plan or BIOS change; no driver, service or network. Stop corelane and it puts back what it changed ([Undo](#undo)).

## Is it for you?

- **Yes:** Ryzen 9 X3D with V-Cache on only some cores (7900X3D, 7950X3D, 9900X3D, 9950X3D), 64-bit Windows 11, or Windows 10 (untested), administrator rights.
- **Not much:** X3D with V-Cache on every core (7800X3D, 9800X3D and the like): nothing to separate.
- **Also:** Intel processors with performance and efficiency cores, through [other core groups](docs/configuration.md#cores).

> [!NOTE]
> Early development, tested only on a Ryzen 9 9950X3D.
> What it does for render times, or for sound that drops out, has not been measured.
> No self-update yet: [Updating](docs/releases.md#updating) says how to move to a new release.

## Get started

1. **Download** the zip, `corelane.manifest` and `corelane.manifest.sig` from the [latest release](https://github.com/Couiz/corelane/releases/latest). Unzip into a new folder, add the two small files and nothing else (Windows can make a program load what lies beside it), and open PowerShell there. corelane runs as administrator, so [check the download](docs/releases.md#checking-a-download-without-corelane) first; SmartScreen may still warn.
2. **Configure**, in an ordinary (not administrator) PowerShell:

   ```powershell
   .\corelane init
   notepad "$env:APPDATA\corelane\config.toml"
   ```

   `init` wrote examples, all switched off. Paste this below them and save:

   ```toml
   # Steam games get the V-Cache cores.
   [[rule]]
   path = "**/steamapps/common/**"
   cores = "cache"
   main = true

   # Everything else moves aside while a game runs.
   [background]
   cores = "freq"
   ```

   For one game, replace `path` with `name = "game.exe"`. A Steam program that is not a game gets its own rule above, with `cores = "all"`.

   **Not a game, or not only games?** Any program can have `main = true`, each on cores of its own, and `free` sends the rest to the cores that no running main program has. The first rule that matches counts, so put these above the Steam rule, which would otherwise take a Blender from Steam, or in its place:

   ```toml
   [[rule]]
   name = "Resolve.exe"   # DaVinci Resolve
   cores = "freq"
   main = true

   [[rule]]
   name = "blender.exe"
   cores = "all"
   main = true
   ```

   Then write `cores = ["free", "freq"]` under `[background]`: `freq` counts when nothing is free, as beside Blender here.

   There are longer examples [for games](examples/corelane.toml) and [for rendering, video and music](examples/creative.toml).
3. **Check.** `.\corelane validate` changes nothing. With the first block, for example:

   ```console
   C:\Users\you\AppData\Roaming\corelane\config.toml is valid: 1 rule and a background rule.

   On AMD Ryzen 9 9950X3D 16-Core Processor:

     line  program                 cores  runs on                  notes
     72    **/steamapps/common/**  cache  CPUs 0-15 (cores 0-7)    main
     78    everything else         freq   CPUs 16-31 (cores 8-15)  while a main program is running
   ```

   `.\corelane topology` shows your processor.
4. **Ask the doctor.** `.\corelane doctor` lists what is in corelane's way and how to fix it. Above all, Game Mode with AMD's 3D V-Cache Performance Optimizer can keep the other cores parked: turn Game Mode off under Settings > Gaming.
5. **Try.** No program has been touched yet. In PowerShell as administrator (same folder, your own account):

   ```powershell
   .\corelane run
   ```

   Start a game or another main program. Ctrl+C stops corelane, which puts back what it changed. Nothing is installed.
6. **Keep.** Stop the trial with Ctrl+C, then:

   ```powershell
   .\corelane install
   ```

   This copies corelane, usually to `C:\Program Files\corelane`, and starts it in the notification area at every sign-in. It also asks for a start right away and says whether it saw one. Left-click the icon for the [core map](docs/commands.md#the-icon-and-its-menu) or right-click for Pause, Edit configuration, Reload configuration and [skins](docs/skins.md). Optional [hotkeys](docs/configuration.md#hotkeys) work even in a game.

## Undo

- **Stop it:** Pause or Exit in the menu, or Ctrl+C for `corelane run`. Everything is put back, or corelane says what was not.
- **It crashed, was killed or left something:** start it again, or run `.\corelane reset` (administrator). Either puts back what is on record, unless something else changed it since; what Windows refuses stays there for a retry. Restarting an affected program clears it too.
- **Remove it:** `.\corelane uninstall` (administrator, no `corelane run` going) removes the sign-in task, the programs and corelane's files, but not your configuration and skins. If it has to keep something, it says what, why and what to do.

## Help

`.\corelane status` checks whether corelane is running, its installed files and sign-in task, and your configuration. See [Troubleshooting](docs/troubleshooting.md), [Commands](docs/commands.md) and [How it works](docs/how-it-works.md), or [open an issue](https://github.com/Couiz/corelane/issues) with your `.\corelane topology --dump` (processor name and core layout, nothing else).

## Build and contribute

On Windows, with the MSVC build tools and rustup, which installs the toolchain `rust-toolchain.toml` names, `cargo build --release --locked` puts both programs in `target\release`. To contribute, read [CONTRIBUTING.md](CONTRIBUTING.md). Report security problems privately: [SECURITY.md](SECURITY.md).

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Not affiliated with or endorsed by AMD, Intel or Microsoft, whose names are their trademarks.
