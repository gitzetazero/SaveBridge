# SaveBridge

Safe save-data transfer between a Nintendo Switch and PC emulators over the local network.

> **Status: early development. Do not use it with saves you care about yet.**
> Keep your own backups.

SaveBridge builds on [NX-Save-Sync](https://github.com/hobby-lc/NX-Save-Sync). It replaces the
destructive "delete, then copy" restore with one that validates, stages, backs up and verifies
the save before committing it.

## What works today

| Part | State |
|---|---|
| Desktop receiver core (Python) | Implemented, automated tests pass |
| Desktop sender archive with SHA-256 manifest | Implemented, automated tests pass |
| Rust transfer core | Implemented, automated tests pass; not connected to a UI yet |
| Desktop UI | Not yet exercised manually |
| Switch to PC | Not working: the Switch app does not produce a manifest yet |
| PC to Switch | Unsafe: the existing Switch app deletes the save before copying |
| Emulator adapters | Not started |

The transport is unauthenticated, unencrypted TCP on port 8080. Use it only on a trusted
network.

## Known data-safety issues

These affect the Python desktop app. The [Rust core](docs/RUST-CORE.md) fixes them.

- If the app is interrupted during a commit and the game is played before recovery runs,
  recovery can discard the newer progress.
- A title with no files is accepted and replaces the destination with an empty folder.
- A failed rollback is not retried automatically. The save stays in the `.savebridge` backup
  folder next to the destination.
- Valid saves made mostly of zeros can be rejected by the compression-ratio limit.
- Empty subfolders are not preserved.

## Direction

SaveBridge is moving to Rust, and the Rust core will replace the Python code. See the
[Rust core](docs/RUST-CORE.md), [roadmap](docs/ROADMAP.md), [protocol](docs/PROTOCOL.md), [security notes](docs/SECURITY.md)
and [Rust migration notes](docs/RUST-MIGRATION.md).

## Tests

```sh
cargo test
python -m unittest discover -s tests -t .
```

GitHub Actions runs both on Windows for every pull request and every push to `main`, along with
clippy and a formatting check.

## License and credits

MIT, see [LICENSE](LICENSE). `desktop/main.py` is derived from NX-Save-Sync,
copyright (c) 2025 Xc98.

SaveBridge is not affiliated with Nintendo or any emulator project.
