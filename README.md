<p align="center"><img src="assets/brand/icon.svg" width="128" height="128" alt="SaveBridge icon"></p>

# SaveBridge

Keeps the latest save on both your Nintendo Switch and your PC emulator, over the local network and
without a cloud.

> **Status: first test version.** It works between the real programs and a simulated console, but has
> barely been used on real ones. Keep your own backups.

**[Download](https://github.com/gitzetazero/SaveBridge/releases)** ·
[How to install](docs/INSTALL.md) · [Cómo instalarlo](docs/INSTALAR.md)

## How it works

SaveBridge runs in the background on both devices. When both are on and in the same network, the one
that is behind receives the latest save. If you played on both since the last time, the PC asks which
save to use and keeps the other. Transfers are encrypted, and only linked devices are accepted.

- A save is never replaced while its game is open.
- The save that is replaced is kept on the PC. The last 5 versions can be restored.
- A console that sleeps has no network, so both have to be awake for some seconds.

## What it needs

- A Nintendo Switch with [Atmosphère](https://github.com/Atmosphere-NX/Atmosphere).
- A PC with Windows 10 or 11 and the Fritchii emulator.
- Pokémon Pokopia. It is the only game for now, because each one has to be checked on both sides.

See [what was tested](docs/COMPATIBILITY.md).

## Code

Everything is written in Rust, except the thin C layer that talks to the console.

| Folder | Contents |
|---|---|
| [`crates/savebridge-core`](crates/savebridge-core) | Restores saves safely and keeps earlier versions |
| [`crates/savebridge-link`](crates/savebridge-link) | Encryption, messages and the console's side. Runs without an operating system |
| [`crates/savebridge-sync`](crates/savebridge-sync) | The PC's side: finds the console, decides and synchronizes |
| [`crates/savebridge-pc`](crates/savebridge-pc) | The Windows app: window, icon beside the clock and Fritchii support |
| [`crates/savebridge-console`](crates/savebridge-console) | Reads and replaces saves on the console, and keeps its settings |
| [`crates/savebridge-screens`](crates/savebridge-screens) | The screens of the console app |
| [`switch`](switch) | The console app, the background agent and what both share |

More detail: [restoring saves](docs/RUST-CORE.md), [sync protocol](docs/SYNC-PROTOCOL.md),
[security](docs/SECURITY.md), [compatibility](docs/COMPATIBILITY.md).

## Build and test

```sh
cargo test
cargo run -p savebridge-pc -- --demo
```

The demo simulates the Switch and the saves, and touches nothing else on the PC. Building needs Rust
with Microsoft's C++ build tools.

GitHub Actions runs the tests and builds both programs for every change. The console ones need
devkitPro, so [the workflow](.github/workflows/build.yml) is the way to build them. A tag such as
`v0.1.0` publishes a release.

## License and credits

MIT, see [LICENSE](LICENSE). SaveBridge started from
[NX-Save-Sync](https://github.com/hobby-lc/NX-Save-Sync), copyright (c) 2025 Xc98.

SaveBridge is not affiliated with Nintendo or any emulator project.
