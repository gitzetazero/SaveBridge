# Phase 0 research notes

Research date: 2026-12-20. Repository audit is pinned to commit `4d08a499ae64f6d9aa4b1c3d3e34d80cdc09a292` in `upstream-NX-Save-Sync`.

## NX Save Sync baseline

The public fork `hobby-lc/NX-Save-Sync` identifies itself as forked from `DjibriilN/NX-Save-Sync`; its README still gives the historical `Xc987/NX-Save-Sync` clone URL. The checked-out fork contains 91 commits and last inspected commit is `4d08a499ae64f6d9aa4b1c3d3e34d80cdc09a292` dated 2025-11-29. It consists of a libnx C NRO and Python Dear PyGui desktop utility. Build instructions require devkitPro/libnx plus jansson for Switch; desktop dependencies include cx_Freeze, Dear PyGui, keyboard, requests (the source also imports other standard/platform packages). Build success was not tested.

Protocol is an ad hoc HTTP/1.1-like exchange over plain TCP port 8080, with a staged ZIP file and a textual `SHUTDOWN` sentinel. It is not a documented stable wire protocol. Desktop config maps title IDs to user-entered paths; Switch config stores host values under `sdmc:/switch/NX-Save-Sync/config.json`. Transfer is user initiated. There is no background lifecycle automation, cloud revision model, authenticated pairing, encryption, or content hash validation visible in the reviewed paths.

Main reuse candidates: title/profile UI and the high-level manual workflow, subject to regression fixtures. Replace transfer and extraction code before enabling unattended writes. README warns that receiving may delete all destination contents; inspected desktop receive code recursively deletes target entries before copying extracted content. Treat current behavior as destructive and unsuitable for automatic use.

## References

- [NX-Save-Sync fork](https://github.com/hobby-lc/NX-Save-Sync): repository metadata and README identify desktop and Switch components and manual LAN workflow.
- [NXSync](https://github.com/Daedalus9/NXSync): useful reference for resident observer / transient worker separation and exact Atmosphère build compatibility. Its published architecture depends on Nextcloud, which does not meet the local-only product constraint. The code and exact patch hashes still require independent checkout/review before any compatibility conclusion or reuse.
- [SESS](https://github.com/Junohea/SESS): Python desktop save-copy tool whose README describes Ryujinx and Citron layouts and manual mappings. Useful as an adapter research lead, not evidence that other emulator paths or metadata formats match.
- [Ounce2NX](https://github.com/traumzip/Ounce2NX): must be treated as a title/runtime compatibility mapping question. No reviewed evidence here establishes that a Switch 2 title's save is structurally compatible with a Switch 1 native execution path or emulator save layout.

## Research still required

1. Fetch and inspect exact source revisions/licenses for NXSync, SESS, Ounce2NX, Atmosphère and libnx APIs before coding against them.
2. Identify current PGL/application lifecycle notification APIs and whether they can delay launch without binary patching. Determine whether dmnt content override can provide the required behavior in a supportable, exact-version manner.
3. For each emulator, inspect current maintained Windows release, portable/user-data behavior, profile layout, save ownership metadata and safe process/launch integration. Do not mark any adapter supported until tested with disposable fixtures and a real application build.
4. Inspect Switch save export/import interfaces and required permissions; determine whether the existing app handles uninstalled titles and empty saves safely.
5. Verify miniz and all transitive/vendored licenses and notices, including any code/assets inherited from upstream.
6. Prototype local TLS/pairing on Windows and Switch and quantify RAM, transfer, timeout and certificate storage constraints.

No hardware tests or builds were performed in this phase.
