# Roadmap

This roadmap starts from the audited `hobby-lc/NX-Save-Sync` baseline, commit
`4d08a499ae64f6d9aa4b1c3d3e34d80cdc09a292` (2025-11-29). It deliberately gates automation on
data safety. Status updated 2026-12-20 after the Phase 1 safe-transfer work; checkboxes record
what is actually implemented/tested, not aspirations. Phase 2 has started with the Rust core.

## Phase 0 — Audit and research

- [x] Inspect repository structure, README, license and transfer paths.
- [x] Record existing capabilities, risks and candidate reuse.
- [x] Record compatibility claims as unverified where no tests exist.
- [x] Record pre-change Phase 1 weaknesses (`docs/PHASE1-AUDIT.md`).
- [ ] Inspect referenced project source revisions, detailed licenses and exact Atmosphère
      integration.
- [ ] Verify emulator layouts and Ounce2NX mapping with evidence.

Exit: research gaps are either answered with primary-source evidence or explicitly tracked as
blockers. Remaining Phase 0 items are still open and do not block the manual desktop transfer
safety work below.

## Phase 1 — Preserve and make manual transfers safe

Status: **desktop path implemented and tested; Switch path and hardware validation still
open.** Not a claim of complete PC↔Switch/Switch↔Switch safety.

- [x] Establish baseline fixtures for title/profile enumeration and manual transfer — archive
      layout and validation fixtures were created in `tests/`; real emulator layout validation
      remains open.
- [x] Define protocol v1 archive manifest, limits, timeout/error semantics and SHA-256
      inventory (`docs/PROTOCOL.md`). Pairing/identity/TLS were intentionally deferred to
      Phase 2 and are **not** part of Phase 1.
- [x] Replace unsafe desktop archive extraction with validated paths, manifest validation,
      bounded download and staged, recoverable restore (`transfer_engine.py`,
      `desktop/transfer_core.py`, `desktop/main.py`). All legacy desktop `extractall` and
      pre-validation destination deletion paths were removed from this repository's desktop
      code; the upstream snapshot is untouched.
- [x] Implement durable transaction journals, multi-placement commit/rollback, idempotent
      crash recovery, abandoned-stage cleanup and commit-proof-gated backup deletion; cover
      with fault-injection tests against the engine and the integrated TCP receiver path.
- [x] Desktop sender generates manifest-bearing archives with transfer ID, title/game
      metadata where available, complete sizes and SHA-256 hashes, while keeping the legacy
      `temp/<TID>/...` layout readable by the existing Switch receiver (unverified on
      hardware; source-inspected).
- [x] Preserve existing MIT attribution and audit bundled component notices — attribution
      preserved in source/docs; miniz/font/asset notice audit remains open.
- [ ] Deliver working manual PC↔Switch and Switch↔Switch transfer with interruption recovery:
      requires Switch-side manifest generation/validation and safe restore transaction (not
      implemented; no Switch toolchain/hardware available here), plus hardware validation.
- [ ] Launch desktop UI (`dearpygui`/keyboard deps) on a Windows host and exercise UI flows
      manually; automated tests exercise the non-UI core called by the UI.

Exit for full Phase 1: Switch sender emits and Switch receiver validates/enforces the v1
manifest and safe restore transaction (or equivalent proven C implementation), real
PC↔Switch and Switch↔Switch tests pass on hardware with interruption/recovery cases, and
remaining research/notice items are closed or explicitly accepted as limitations.

## Phase 2 — Windows core and first adapter (in progress)

- Create Rust domain/core, SQLite migrations and revision journal, using the Phase 1 engine
  and tests as reference (transfer core done, see `docs/RUST-CORE.md`; SQLite not started).
- Implement local authenticated service, discovery and pairing; add TLS/authentication and
  structured versioned protocol messages.
- Implement adapter interface and one emulator selected after current maintenance/layout
  research.
- Add process observation and post-exit stable snapshot; never write while emulator is active.
- Add OS file locking, credential storage and private-interface/firewall restrictions.

## Phase 3 — Emulator expansion

- Add adapters independently, with explicit portable/profile detection and test fixtures.
- Add managed pre-launch sync only when an adapter can guarantee safe launch ordering.
- Validate title/profile mapping and interoperability across emulator pairs.

## Phase 4 — Switch automation feasibility and implementation

- Complete exact-version Atmosphère/PGL/sysmodule investigation first.
- Prototype observer and worker separation without save writes.
- Only implement preflight after safe compatibility gating, recovery/uninstall path and
  hardware validation.
- Maintain bounded waits and configurable local-save fallback.

## Phase 5 — Bidirectional automatic workflow and release

- Integrate conflict UI/policy, retention, diagnostics, tray/startup and setup.
- Run unit, integration, interruption and hardware tests; label simulation separately.
- Package installers, firewall setup and recovery documentation.

Each phase reports changed files, checks/builds actually run, known limitations and remaining
work. Phase completion must not imply unsupported emulator or firmware coverage.
