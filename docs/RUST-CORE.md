# Restoring saves

`crates/savebridge-core` replaces a save without losing the old one. It has no user interface.

A restore checks the incoming archive, copies it beside the save, verifies every file by SHA-256 and only
then renames it into place. A journal records each step, so an interrupted restore is finished or undone
the next time.

| Situation | Result |
|---|---|
| Save changed after an interrupted restore | The newer save is kept |
| Archive with no save files | Rejected when sending and receiving |
| Previous save cannot be put back | Reported as pending and retried by each recovery |
| Two restores at once, also from different processes | Prevented with file locks |

A folder found where the save goes is deleted only if it matches the incoming archive byte for byte.

`.yuzu_save_size`, which some emulators keep beside a save, and JKSV's `.nx_save_meta.bin` belong to
the device. They are not sent, and a restore keeps the receiver's own copies.

## Earlier versions

Replaced saves are kept in `.savebridge/history/<save>`, beside the save.

- `-previous`: the last 5 saves that were replaced.
- `-conflict`: a save the user chose not to use, or one that appeared during an interrupted restore. These
  are never deleted automatically.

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

- Restoring an older version from the history is a manual copy.
- The core does not detect running emulators; its caller must. A save that is open is refused only if the
  emulator's file locks prevent moving it.
- Title IDs can differ between devices for the same game. The caller chooses the destination of each title.
