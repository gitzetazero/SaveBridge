<p align="center"><img src="assets/brand/icon.svg" width="128" height="128" alt="SaveBridge icon"></p>

# SaveBridge

Keeps the latest save on both your Nintendo Switch and your PC emulator, over the local network and
without a cloud.

> **Status: early development. There is no release yet.**
> The Windows app works with a simulated console. The Switch app does not exist yet, so it cannot
> sync with a real one. Keep your own backups.

## How it will work

SaveBridge runs in the background on both devices. When both are on, the one that is behind receives
the latest save. If you played on both since the last time, it asks which save to use and keeps the
other. Transfers are encrypted, and only paired devices are accepted.

## State of each part

| Part | State |
|---|---|
| Restoring a save without losing the old one | Done, with automated tests |
| Pairing, encryption and sync decisions | Done, tested against a simulated console |
| Access to saves on a real console | Tried with a [test program](docs/SWITCH-PROBE.md); not part of the app yet |
| Windows app and Fritchii support | Works in the demo, against a simulated console |
| Switch app and background module | Not started |

## Code

Everything is written in Rust, except the thin C layer of the console test program.

| Folder | Contents |
|---|---|
| [`crates/savebridge-core`](crates/savebridge-core) | Restores saves safely and keeps earlier versions |
| [`crates/savebridge-link`](crates/savebridge-link) | Encryption, messages and the console's side. Runs without an operating system |
| [`crates/savebridge-sync`](crates/savebridge-sync) | The PC's side: finds the console, decides and synchronizes |
| [`crates/savebridge-pc`](crates/savebridge-pc) | The Windows app: window, icon beside the clock and Fritchii support |
| [`switch/probe`](switch/probe) | Test program for a real console |

More detail: [restoring saves](docs/RUST-CORE.md), [sync protocol](docs/SYNC-PROTOCOL.md),
[security](docs/SECURITY.md), [compatibility](docs/COMPATIBILITY.md).

## Try the Windows app

```sh
cargo run -p savebridge-pc -- --demo
```

The demo simulates the Switch and the saves, and touches nothing else on the PC. GitHub Actions also
builds `SaveBridge.exe`: open the latest run of *Tests* and download the `SaveBridge-Windows` artifact.

Building needs Rust with Microsoft's C++ build tools.

## Tests

```sh
cargo test
```

GitHub Actions runs the tests on Windows for every pull request and every push to `main`, along with
clippy, a formatting check and a build of the console code.

## License and credits

MIT, see [LICENSE](LICENSE). SaveBridge started from
[NX-Save-Sync](https://github.com/hobby-lc/NX-Save-Sync), copyright (c) 2025 Xc98.

SaveBridge is not affiliated with Nintendo or any emulator project.
