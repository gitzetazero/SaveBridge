# Rust core

`crates/savebridge-core` replaces `transfer_engine.py` and `desktop/transfer_core.py`. It has no
user interface yet, so the Python desktop app does not use it.

## Behaviour that differs from the Python version

| Situation | Python | Rust |
|---|---|---|
| Save changed after an interrupted restore | Recovery discards the newer save | The newer save is kept |
| Title with no save files | Replaces the save with an empty folder | Rejected when sending and receiving |
| Previous save cannot be put back | Needs manual repair | Reported as pending and retried by each recovery |
| Saves made mostly of zeros | Rejected above a 200:1 ratio | Accepted; absolute size limits still apply |
| Empty subfolders | Lost | Preserved |
| Replaced save | Deleted after commit | Last 5 kept in `.savebridge/history/<save>` |
| Two transfers from different processes | Not prevented | Prevented with file locks |
| Sender after a failed receive | Already told to stop | Keeps running, so the receiver can retry |
| Manifest without `titles` | Accepted by the engine | Rejected |

A tree found at a destination is deleted only if it matches the incoming archive byte for byte.
Anything else is moved to the history as a `-conflict` version, which is never pruned.

`.yuzu_save_size`, which some emulators keep beside a save, and JKSV's `.nx_save_meta.bin` belong to
the device. They are not sent, and a restore keeps the receiver's own copies.

Archives are compatible in both directions, except where the table says otherwise. Journals are
not: the Rust core uses schema 2 and leaves Python journals alone.

## Building

Install Rust with [rustup](https://rustup.rs), then:

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

The core uses only libraries that build with the plain `x86_64-pc-windows-gnu` toolchain. Crates
that need Windows bindings through `raw-dylib`, including most user interface libraries, also need
a full MinGW-w64 or the Visual Studio build tools.

## Not covered

- The transport is still unauthenticated and unencrypted.
- Restoring an older version from the history is a manual copy.
- Running emulators are not detected. A save that is open is refused only if the emulator's file
  locks prevent moving it.
- No SaveBridge code has run on a Switch. A Pokopia save exported on a Switch 1 with JKSV was restored
  into Fritchii with this core and loaded in the game. See [compatibility](COMPATIBILITY.md).
- Title IDs can differ between devices for the same game. The caller chooses the destination for
  each incoming title; there is no built-in table of equivalent IDs.
