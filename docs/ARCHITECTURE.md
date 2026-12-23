# Architecture audit and target design

Status: baseline Phase 0 audit updated 2026-12-20 with Phase 1 implementation status. Source inspected: `upstream-NX-Save-Sync`, commit `4d08a499ae64f6d9aa4b1c3d3e34d80cdc09a292` (2025-11-29). The "Existing implementation", "Current transfer flow and risks" and "Target architecture" sections describe the audited baseline and future target; the "Phase 1 implementation status" section describes what was actually implemented and tested, and what remains unverified.

## Existing implementation

The repository has two independently built applications:

- `switch/` is a libnx C NRO, version 2.3.0. `main.c` provides the foreground UI, profile selection/configuration, and navigation; `push.c` and `pull.c` enumerate/export/import saves and implement network transfer; `util.c` contains shared filesystem/configuration helpers. It is an interactive applet, not a resident sysmodule. It uses port 8080 and transfers a ZIP archive.
- `desktop/` is a Python Dear PyGui application. `main.py` contains UI, JSON configuration, socket HTTP handling, ZIP staging and filesystem copies. It is not a Windows background agent and has no emulator process monitoring.

Existing features worth preserving as product behavior: user selection, title inventory, multi-title/manual transfers, Switch-to-PC, PC-to-Switch and Switch-to-Switch workflows, progress UI, theme setting, and configured title-to-directory mappings. Preserve the MIT notice and Xc98 copyright. `switch/include/third_party/miniz` has a vendored component whose exact upstream license/provenance needs separate verification before redistribution changes.

## Current transfer flow and risks

The sender stages a tree under `temp`, writes `temp.zip`, then serves it using a minimal HTTP-like TCP handler. Desktop and Switch use raw sockets on port 8080. There is no protocol version, pairing, peer authentication, transport encryption, revision identity, or SHA-256 manifest. The desktop's download parser reads the content length and stores the archive, then `zipfile.extractall` extracts it. The receive path resolves a mapped target directory, removes its contents, then copies incoming files. The README explicitly warns that directory contents will be deleted. This creates data loss and archive traversal risks and provides no transactional rollback.

Transfer implementation should be replaced behind compatibility tests, not carried forward as a security boundary. Initially retain the manual UI and inventory behavior while moving operations behind a versioned protocol and safe staging/commit API.

## Phase 1 implementation status (2026-12-20)

The upstream snapshot under `upstream-NX-Save-Sync/` remains unmodified as reference. The
Phase 1 working code lives outside it:

- `transfer_engine.py` — protocol v1 manifest validation/generation, ZIP structure and path
  validation, limits, bounded streaming extraction with SHA-256 verification, multi-placement
  transaction execution with durable atomic journals and same-volume stage/backup trees under
  `<destination_parent>/.savebridge`, fault-injection points, rollback and idempotent
  `recover_transactions()`.
- `desktop/transfer_core.py` — non-UI transfer core called by the real desktop app: bounded
  HTTP-like TCP download (`GET /` → `temp.zip` with required HTTP 200 + Content-Length,
  size cap, timeouts, `.partial` cleanup), manifest inspection and destination mapping,
  engine invocation, recovery entry point, and outgoing manifest archive builder.
- `desktop/main.py` — copy of the upstream desktop UI with its `pull()` path rewritten to call
  `receive_from_host()` (no `extractall`, no pre-validation deletion, no legacy extracted-temp
  copy/cleanup), `downloadZip()` routed through the bounded core downloader, `push()` building
  and self-validating a manifest-bearing `temp.zip` with `temp/<TID>/...` layout, safe UI
  recovery on pull, and guarded temp cleanup in sender server shutdown/`cleanUp`/`checkForTemp`.
- `tests/` — stdlib `unittest` suites against the engine and the integrated receiver core over
  a real loopback TCP server (28 tests passing on Windows development host, including large
  save, rejection/preservation, staging/commit failure rollback, interruption recovery and
  repeated recovery).

Implemented receive flow:

```text
UI pull(device)
  → recover_desktop_transactions(configDir/transactions)   # idempotent
  → receive_from_host(host, 8080)
      → download_archive() to temp .partial → incoming.zip → SHUTDOWN
      → inspect_archive() + manifest validation (before touching destinations)
      → resolve per-title destinations (UI prompt/config)
      → receive_titles() transaction
          planned → receiving (stream+hash to <dest_parent>/.savebridge/<tx>.<i>.stage)
          → staged → verified → preimage_saved (dest → .backup)
          → committing → committed (stage → dest, hash-verify dest, fsync journal)
          → proof-gated backup cleanup
```

The sender keeps the legacy byte layout (`temp/<TID>/...`) and adds root-level
`savebridge-manifest.json`; the v1 transport remains unauthenticated plain TCP 8080. See
`docs/PROTOCOL.md` for wire/manifest details and `docs/SECURITY.md` for limitations.

Still unimplemented/unverified at the architecture level:

- Switch C sender has no manifest generation and the Switch receiver still uses unsafe
  `unzip` + `cleanDir`/`moveSave` without manifest/path/hash validation or transaction
  recovery; required changes are documented, but no Switch build/hardware test was possible.
- Desktop UI runtime (Dear PyGui/keyboard) and real emulator save layouts were not exercised;
  tests cover the non-UI receiver core invoked by `pull()`.
- No pairing, TLS, device identity, SQLite revision history, background service, emulator
  process observation or Windows adapter exists yet; those remain Phase 2+ target design
  below.
- Destination locks are per-process only, and directory fsync is best-effort on Windows.

## Target architecture

```text
Windows UI/tray (Tauri shell; Rust UI-independent core)
  ├─ SQLite repository + migrations
  ├─ sync coordinator / revision and conflict policy
  ├─ emulator adapter registry (per install/profile/title)
  ├─ process lifecycle + filesystem observation
  └─ local authenticated TLS service + mDNS discovery
          ⇅ versioned manifest/chunk protocol, SHA-256
Switch NRO (setup, manual inventory/backup/restore/diagnostics)
          ⇅ shared protocol
Switch resident observer / preflight worker (separate feasibility gate)
```

Keep the synchronization domain independent of the UI and transport. Model a save identity using title ID, source platform/runtime, user/profile identity and an explicit mapping. A revision is immutable metadata plus a content manifest; do not infer a winner from wall-clock timestamps alone. Use SQLite for device pairing, mappings, revision graph, operation journal and recovery state. Store content in immutable staged snapshots. For restore: validate identity, sizes, paths and hashes; stage beside the target; create a recoverable pre-image; atomically swap/rename where the filesystem permits; record completion only after verification.

Use a bounded, versioned request/response protocol over TLS with device credentials provisioned during pairing. mDNS is discovery only, never authentication. Limit connections, message sizes and operation duration. LAN service should bind only to selected private interfaces and provide a user-visible firewall rule scoped to private networks.

For Windows, a Tauri shell around a Rust library/core is the preferred initial direction because the core can later serve Linux and UI code remains separate. This is a proposal, not a benchmarked decision; compare packaging, tray behavior and accessibility in a small prototype before committing. Rust modules should separate `domain`, `database`, `protocol`, `transport`, `adapters`, `watcher` and `service`.

## Lifecycle automation boundary

Windows automation can be developed independently: detect known emulator processes, wait for exit, verify the process is gone and files are stable, then snapshot without writing into a running emulator's save tree. Pre-launch import needs an adapter-specific managed launch mechanism and must be disabled when safety cannot be established.

Switch automation is a separate high-risk integration. The audited baseline has no sysmodule or launch hook. Do not infer that a foreground NRO can gate game launch. First study NXSync's exact current source and upstream Atmosphère integration, identify supported APIs/patches and pin firmware/Atmosphère hashes. Keep launch integration disabled unless the exact build is verified; always provide bounded timeout and offline-local-save fallback. No patch should be installed silently.

## Migration sequence

1. Establish baseline tests/fixtures for current title listing and manual transfer behavior; inventory licenses and build prerequisites.
2. Introduce safe snapshot/restore and protocol boundaries, preserving the NRO and desktop UI while removing destructive unverified extraction.
3. Implement Rust domain, SQLite migrations, local protocol and manual two-way transfer.
4. Add Windows adapters and post-exit snapshots, one emulator at a time.
5. Evaluate Switch lifecycle observer/preflight as a separate exact-version project; do not block phases 1–4 on speculative hook support.
6. Add UI polish and release packaging after integration and hardware validation.
