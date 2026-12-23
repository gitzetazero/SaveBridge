# Security

SaveBridge is in early development. This describes the code in this repository.

## Rules

- **No save is lost.** A save that is replaced is kept first. A save that is missing or empty never
  replaces another. See [restoring saves](RUST-CORE.md).
- **Only paired devices.** Every transfer is encrypted and both sides prove who they are. See the
  [sync protocol](SYNC-PROTOCOL.md), which also lists what it does not protect against.
- **The other side is not trusted.** Paths, sizes and counts are checked before anything is written.
  Paths that leave the save folder, names reserved by Windows and links are rejected.
- **The PC's key is encrypted by Windows** for the user's account. Programs that run as that user can
  still ask Windows for it.
- **The console's key is not encrypted.** It is on the SD card, in `config/SaveBridge`. Whoever copies it
  can pretend to be that console. If you lose the card, unlink the Switch on the PC.
- **The paired PC sees every user save of the console**, with the names of its users and games. It copies
  only the games that were turned on. A game turned off on the console is never read or replaced.
- **No cloud.** Devices talk only over the local network. Do not forward the ports to the Internet.

## Not done yet

- Nobody outside the project has reviewed the security. The encryption comes from the
  [`snow`](https://github.com/mcginty/snow) library, which has not had a formal audit either.
- Interrupted restores are tested by stopping them at each step, not by cutting the power of a PC.
- The console programs have only run on one real console.

## Reporting a problem

Open an issue without private details, and ask for a way to send them. Never attach saves or keys.
