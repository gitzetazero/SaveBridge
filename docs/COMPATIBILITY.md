# Compatibility status

Last reviewed: 2026-12-20 (updated after Phase 1 desktop work). “Unverified” means no end-to-end testing is claimed on that platform or link.

| Target | Current evidence | Status / gate |
|---|---|---|
| Existing Switch NRO | libnx C app, Makefile version 2.3.0; manual UI and LAN ZIP workflow in source; snapshot untouched | Source inspected; no Switch build or hardware behavior verified |
| SaveBridge desktop receiver (`desktop/main.py` + `desktop/transfer_core.py`) | Manifest v1 validation, bounded download, staged transaction/recovery engine; 28 stdlib unittest tests pass on Windows development host including real loopback TCP receiver path and 10 MiB transfer | Implemented and automated-tested at non-UI core level; Dear PyGui UI launch and real emulator layouts unverified |
| SaveBridge desktop sender | `push()` stages `temp/<TID>/...` and writes self-validating `temp.zip` with root `savebridge-manifest.json` (protocol v1, SHA-256 inventory, available title/game metadata, no invented profile) | Manifest generation tested against engine; full UI flow not launched |
| Manual desktop→Switch (existing NRO receiver) | v1 desktop archive keeps legacy `temp/<TID>/...` layout; root manifest is an extra inert file under existing `unzip` behavior, but NRO receiver remains destructive/unsafe | Layout source-inspected only; not hardware-tested; requires Switch receiver hardening for safe restore |
| Manual Switch→desktop | Existing Switch `push.c` emits no manifest, so Phase 1 desktop receiver rejects it | Incompatible until Switch sender generates manifest v1 (required changes in `docs/PROTOCOL.md`); unverified |
| Current manual Switch↔Switch | Port 8080 TCP and staged ZIP, user-configured IP/path | Baseline source inspected; no compatibility or safety guarantee; Switch sender/receiver unchanged on both ends |
| Switch resident automation | No sysmodule in baseline repository | Not implemented; Atmosphère feasibility unverified |
| Atmosphère pre-launch gate | No hook/patch in baseline | Unsupported by baseline; investigate exact versions/hashes before any claim |
| Ryujinx / Ryubing | No adapters in baseline; SESS is a research lead only | Unverified |
| Yuzu / Suyu / Sudachi / Citron / Eden | No adapters in baseline | Unverified individually; do not assume common paths |
| Fritchii | One portable Windows install of v6.5 inspected on 2026-12-23. Saves are plain files in `user/nand/user/save/0000000000000000/<profile id>/<title id>/`, with an emulator file `.yuzu_save_size` | Layout seen on one install; no adapter |
| Lichii | No adapters or verified save metadata in baseline | Unverified |
| Ounce2NX runtime saves | Its README and usage, GUI and FAQ pages do not say which title ID a converted game uses or whether its saves match other platforms (read 2026-12-23). The tested console used `0100289584648000` for Pokopia, and Fritchii `0400A3A01EE4C000` | Unverified; validate title IDs, owner/profile and save compatibility on hardware |
| Windows 11 startup/tray/service | No agent implementation | Not implemented |
| Linux | README includes a packaging recipe, but source includes platform-specific behavior | Build/runtime unverified; future core portability is a design goal only |

## Tested save transfers

| Game | From | To | Result |
|---|---|---|---|
| Pokémon Pokopia | Switch 1 running the game through Ounce2NX, exported with JKSV | Fritchii v6.5 on Windows | Loaded with the console's progress on 2026-12-23, reported by the tester. Saving afterwards was not tested. Game versions were not recorded |
| Pokémon Pokopia | Fritchii v6.5 on Windows, packed as a plain ZIP | The same Switch 1, restored with JKSV | Loaded on 2026-12-23, reported by the tester. The SaveBridge Switch app and network transfer were not involved |

## Support policy

Compatibility is earned per exact emulator version, install mode, profile, title identity and save layout. An adapter must detect active use, refuse unsafe writes, preserve a pre-image, validate identity and hashes, and pass fixture plus real-app tests. For Switch patches, record exact upstream Atmosphère commit/hash, firmware range, installation and uninstall procedure; reject unknown builds. A successful compile alone does not establish hardware support.
