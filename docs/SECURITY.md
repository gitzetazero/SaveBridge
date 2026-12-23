# Security

SaveBridge is in early development and there is nothing to install yet. This describes the code in
this repository.

## Rules

- **No save is lost.** A save that is replaced is kept first. A save that is missing or empty never
  replaces another. See [restoring saves](RUST-CORE.md).
- **Only paired devices.** Every transfer is encrypted and both sides prove who they are. See the
  [sync protocol](SYNC-PROTOCOL.md), which also lists what it does not protect against.
- **The other side is not trusted.** Paths, sizes and counts are checked before anything is written.
  Paths that leave the save folder, names reserved by Windows and links are rejected.
- **No cloud.** Devices talk only over the local network. Do not forward the ports to the Internet.

## Not done yet

- The PC app must protect its key with the Windows account. For now, the library leaves storing keys to
  its caller.
- Nobody outside the project has reviewed the security. The encryption comes from the
  [`snow`](https://github.com/mcginty/snow) library, which has not had a formal audit either.
- Interrupted restores are tested by stopping them at each step, not by cutting the power of a PC.
- None of the synchronization code has run on a real console.

## Reporting a problem

Open an issue without private details, and ask for a way to send them. Never attach saves or keys.
