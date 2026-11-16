# corelane

A lightweight Windows tool that keeps games and background work on separate
CPU cores.

> [!WARNING]
> corelane is in early development. Nothing in this repository is usable yet;
> the sections below describe what is being built, not what exists.

## The problem

On AMD processors with two core complexes where only one carries 3D V-Cache
(for example the Ryzen 9 9950X3D), games run best on the V-Cache cores. The
stock approach is to park the other half of the processor while a game runs.
Everything else on the machine (browser, voice chat, capture, a compile) then
competes with the game for the same cores, while the remaining cores sit idle.

corelane takes the opposite approach: the game gets the cache cores, background
work gets the frequency cores, and both keep running.

## Design goals

In priority order:

1. **Do no harm.** Never leave a game or the system worse off. Every change is
   recorded so it can be undone, and system-critical processes are left alone.
2. **Stay light.** Event driven, no polling, a few megabytes of memory, one
   small native executable with no runtime to install.
3. **Portable configuration.** One readable TOML file that names core groups
   symbolically (`cache`, `freq`, ...) rather than by raw masks, so the same
   file works on a different processor and can be shared.
4. **Work out of the box** on dual-complex X3D processors.
5. **Earn trust.** Open source, reviewed changes, signed releases, no telemetry.

## How it works

corelane assigns [CPU Sets] to processes. A CPU Set is a scheduling preference
rather than a hard limit, which makes it gentler than classic affinity masks
and usable with most games that reject affinity changes. Hard affinity will be
available as an explicit per-rule opt-in.

[CPU Sets]: https://learn.microsoft.com/windows/win32/procthread/cpu-sets

## Building

corelane targets 64-bit Windows 11. The Rust toolchain version is pinned in
`rust-toolchain.toml` and is installed automatically by `rustup`.

```console
cargo build --release
cargo test --workspace
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). To report a vulnerability, follow
[SECURITY.md](SECURITY.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall
be dual licensed as above, without any additional terms or conditions.

corelane is an independent project. It is not affiliated with or endorsed by
AMD, Intel or Microsoft; product names are trademarks of their respective
owners.
