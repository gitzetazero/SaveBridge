# Rust migration evaluation (Phase 1)

Status: historical evaluation, 2026-12-20. The implemented core is described in
`docs/RUST-CORE.md`. Phase 1 does **not** rewrite the application in Rust and
does not start Phase 2. The working implementation remains Python:
`transfer_engine.py` (engine) and `desktop/transfer_core.py` + `desktop/main.py` (desktop).
This document assesses how Phase 2's Rust core should be shaped so the safety invariants
proven by Phase 1 tests survive the migration.

## 1. Goals and non-goals

Goals for a future Rust core:

- Keep synchronization/transfer domain logic independent from UI and transport.
- Preserve the v1 manifest semantics, path/limit validation, staging, journal states, rollback
  and commit-proof-gated backup cleanup, or strengthen them.
- Use one implementation on Windows for manual transfers, later background service and
  emulator adapters, with testable pure modules and explicit Windows integration boundaries.
- Remain honest about platform differences: Windows rename/locking semantics and Switch
  FAT/exFAT filesystems are not POSIX assumptions.

Non-goals for migration: replacing the Dear PyGui UI immediately, replacing the libnx NRO
with Rust, implementing Switch automation/sysmodules, or inventing security guarantees that
Phase 1 did not provide (pairing/TLS remain Phase 2 protocol work).

## 2. Filesystem safety

Phase 1 invariants to carry over:

- Validate every archive and manifest path before any destination mutation: relative,
  forward-slash, depth/length/component limits, reject control/illegal chars, Windows
  reserved device names, trailing dot/space, leading space, `.`/`..`/empty components, NFC +
  case-folded duplicates and file/directory prefix conflicts.
- Treat all target paths as untrusted; reject symlinks and Windows reparse points at both the
  destination and staging boundaries; never follow links when deleting or renaming.
- Keep stage and backup on the same volume/parent as the destination so replacement is a
  rename, not a cross-device copy.
- Create files with exclusive create (`O_EXCL`/`create_new`) in private staging before writing;
  never use a library "extract all" helper against a final destination.

Rust specifics to evaluate in Phase 2:

- **Path handling:** Rust's `Path`/`PathBuf` do not sanitize untrusted names. Reuse the same
  component validator and normalization policy. Use `std::path::Component` only as an
  additional check, not as the sole Windows legality check. Normalize Unicode with
  `unicode-normalization` (NFC) and case-fold with a deliberate policy (Rust `to_lowercase`
  is not full case folding; evaluate `unicode-casefold`/`caseless` and Windows
  case-insensitive expectations). Reject reserved names even on non-Windows receivers if the
  protocol contract remains cross-platform.
- **Opening and file identity:** On Windows use `std::fs::symlink_metadata` plus
  `std::os::windows::fs::MetadataExt::file_attributes()` for
  `FILE_ATTRIBUTE_REPARSE_POINT`, and consider opening directory/file handles with
  `FILE_FLAG_OPEN_REPARSE_POINT` via the `windows`/`windows-sys` crates to close TOCTOU
  gaps. `cap-std` provides capability-relative directory operations that can reduce path
  race risk; evaluate portability and Windows behavior rather than assuming POSIX semantics.
- **Rename semantics:** `std::fs::rename` on Windows uses replace/MoveFileEx semantics that
  can fail or replace differently for directories than Unix `rename(2)`. Renaming a
  directory over an existing directory is not a portable atomic replace primitive. The safe
  pattern remains: rename destination to a unique backup name in the same parent, then
  rename stage to the now-absent destination. Ensure handles are closed before rename and
  handle antivirus/indexer sharing violations with bounded retry/rollback, not busy loops.
- **Durability:** Call `File::sync_all` on staged files and journal temp files before replace,
  and fsync parent directories where supported (directory fsync on Windows is limited; use
  `FlushFileBuffers` on handles where possible and treat unsupported directory fsync as a
  documented limitation, with journal ordering still conservative). Keep atomic
  write-temp → fsync → replace → parent-sync for journals.
- **Locks:** Python's per-process destination locks do not protect across processes. The Rust
  service should take OS file locks (e.g. `fs2`/`fd-lock` or named locks) keyed by
  normalized destination path, with stale-lock recovery. Never hold a lock across UI dialogs
  or network waits longer than necessary; re-check destination state while locked.
- **Fault model:** Retain explicit state-machine transitions and a test-only crash/fault
  injection hook (panic/explicit failpoints) covering before/after preimage, swap, commit
  record and cleanup, matching Phase 1 tests.

Disposition: adopt the same or stricter path rules and transaction protocol; use
`std::fs` with careful Windows handling or `cap-std` after spike; do not rely on a generic
recursive extractor or bare `rename` over existing directories.

## 3. ZIP handling

Phase 1 uses Python `zipfile` only through a checked layer: verify central directory first
(entry count, names, duplicates, encryption flag, compression method allowlist, Unix mode
bits, sizes/ratios), require `savebridge-manifest.json` at archive root, match manifest
inventory exactly, then stream each entry with count + SHA-256 and CRC checks into staging.

Rust options to evaluate:

- `zip` crate: mature synchronous reader/writer with `ZipArchive`, stored/deflated support.
  Avoid `ZipArchive::extract`/`extract_all` for untrusted input. Inspect entries manually,
  use `by_index`/`by_name` only after validation, and enforce read limits while streaming.
  Verify how the version in use reports encrypted entries, symlink modes, duplicate names,
  ZIP64 sizes and compression methods; do not assume it rejects all of them.
- `rawzip` or a thin central-directory parser can give tighter control over pre-extraction
  metadata, but adds implementation work for decompression/CRC. Evaluate only if `zip`'s
  API cannot expose needed metadata reliably.
- `flate2` (with a fixed backend) underlies deflate handling; cap decompressed bytes and
  validate declared vs actual sizes as in Phase 1. Never trust central-directory sizes alone
  for memory allocation or limit decisions; stream with bounded buffers.
- Writers: build entries in deterministic order, compute SHA-256 while writing or before
  writing, emit manifest at root, write to temp file and self-validate by reopening through
  the receiver validator before serving. Avoid buffering whole large files in memory (upstream
  Switch sender currently does; Python streams).

Disposition: keep manual validation + streaming around a maintained ZIP reader; create a
shared validator crate/tests rather than accepting defaults of any extraction API.

## 4. Transactions and recovery

Phase 1's durable journal is a JSON file per transaction with schema version, state,
placements and file inventory; production Phase 2 may move journals into SQLite. Regardless
of storage, preserve these semantic requirements:

- One transaction can cover multiple placements (titles); all share commit/rollback scope.
- Ordered states: `planned → receiving → staged → verified → preimage_saved → committing →
  committed`; failures to `rolled_back`/`failed`/`rollback_failed`.
- Journal is written durably before each state-changing filesystem action.
- Recovery is idempotent: validate destination hashes before declaring a `committed` /
  `committing` / `preimage_saved` transaction complete; never delete a backup unless all
  committed placement trees verify against the manifest inventory; preserve backups and
  journals for manual action otherwise; roll back incomplete states; clean abandoned stages
  and temp files; report orphan backups without deleting them.
- Rollback must handle partial multi-placement commit, pre-existing vs new destinations, and
  failures during rollback.

Rust shape:

- `domain` crate with pure types (`Manifest`, `FileEntry`, `TitleInfo`, `Placement`,
  `Journal`, `State`, `Limits`, validated newtypes) and validation code, no OS I/O.
- `transaction` module with a storage abstraction/trait (`StateStore`, filesystem ops) so
  recovery logic can be property-tested with an in-memory/injected failing filesystem.
  Keep error taxonomy (`ManifestError`, `ArchiveError`, `TransactionError`,
  `RecoveryError`) distinct and map to a stable internal error enum.
- `serde` + `serde_json` for v1 JSON compatibility. Enforce `deny_unknown_fields` only where
  the protocol requires it; v1 receivers deliberately ignore unknown fields, but security
  validation must still reject booleans/negative/overflow sizes (use `u64`/checked parsing
  and exact integer type checks; `serde_json` distinguishes bool from number).
- SQLite (e.g. `rusqlite` with bundled/migrated schema or `sqlx`) for Phase 2 revision graph,
  mappings and journal index. Use transactions and migrations; do not store save content in
  SQLite. Either keep file journals as source of truth for in-flight filesystem recovery or
  synchronously mirror journal state into SQLite and reconcile on startup. Test crash points
  between DB commit and filesystem rename; do not report current revision until both agree.
- Failure atomicity on Windows should be validated with real NTFS tests and a fault-injection
  suite mirroring `tests/test_transfer_engine.py` and `tests/test_desktop_integration.py`.

Disposition: port the state machine and recovery invariants as an isolated, well-tested
module before adding sync features. Keep JSON v1 compatibility and journal schema tests.

## 5. Hashing

- Use `sha2` (`Sha256`) with streaming updates for file hashing; hex encoding via `hex` or
  `faster-hex` with lowercase fixed output. Never load whole saves into memory to hash.
- Verify declared size while streaming; compare lowercase hex exactly, reject uppercase or
  malformed hashes at manifest validation (v1 schema requires 64 lowercase hex chars).
- Keep CRC check (ZIP entry CRC) as corruption detection, not as a security hash; SHA-256 from
  the manifest is authoritative for content integrity.
- Phase 2 may add a whole-snapshot hash/Merkle tree; it is not in v1. If added, version it
  and keep per-file SHA-256 compatible.
- Benchmark hashing/compression overhead only with representative save sizes; large transfers
  are dominated by I/O and should remain streaming.

Disposition: straightforward `sha2` port; avoid `unsafe` or hand-rolled hash code.

## 6. TCP and protocol transport

- v1 wire compatibility is a minimal HTTP-like GET + whole ZIP + separate `SHUTDOWN` on TCP
  8080. A Rust sender/receiver should preserve it only where interoperability with existing
  NRO/desktop deployments is required, and should read exactly `Content-Length` with bounded
  header/body limits, idle timeouts, max archive cap and partial-file cleanup.
- Do not use a full HTTP server/client stack that enables redirects, proxies, chunked
  auto-decoding or unbounded buffering for this legacy endpoint; a small bounded parser is
  easier to audit. Set connect/read/write timeouts and cap header bytes, concurrent
  connections and body length. Treat `SHUTDOWN` as legacy unauthenticated behavior until a
  versioned authenticated protocol replaces it; consider disabling remote shutdown by default
  once the Switch side supports a different flow.
- For Phase 2's new protocol, use a framed, versioned request/response design over TLS 1.3
  (`rustls` + `tokio-rustls` or blocking `rustls` if the service stays simple), with pinned
  device certificates, explicit message types for handshake/manifest/chunks/commit/ack,
  request IDs, replay protection, and structured errors. Keep protocol codec independent of
  TLS transport so parser tests run without sockets.
- Async runtime choice: manual transfers are simple and bounded; `std::net` + threads is
  sufficient for the legacy listener and reduces binary/runtime complexity. A background
  service with multiple adapters/local IPC may justify `tokio`. Decide with a small spike,
  not by assumption; measure binary size and Windows service behavior.
- Timeouts must cover connect, header, body idle and total transfer; v1 currently lacks a
  total wall-clock deadline for large transfers. Add a ratio/activity-based policy without
  breaking legitimate large saves.

Disposition: port legacy v1 client/server only as a compatibility module with strict limits;
design authenticated transport separately and ensure protocol version rejection is explicit.

## 7. Windows integration

Phase 2 will need behavior beyond the current Dear PyGui desktop app:

- **Config and state:** keep per-user config under `%LOCALAPPDATA%` (current desktop already
  uses `LOCALAPPDATA/NX-Save-Sync/config.json`); store transaction journals under a
  configurable state root (current desktop uses `<configDir>/transactions`). Use atomic writes
  for config/journals; do not log save paths/content by default.
- **Credential storage:** pairing keys/certificates belong in Windows Credential Manager or
  DPAPI (via `windows` crate / `keyring`), not plaintext JSON. Evaluate per-user vs service
  account access and DPAPI scope; never log secrets.
- **Service/agent:** a future background service should run per-user or with explicit
  least-privilege design, use named pipes/ALPC or a localhost socket for UI IPC, and never
  expose the legacy 8080 listener on all interfaces by default. Tauri shell is the current
  preferred UI direction (docs/ARCHITECTURE.md) but is not committed; benchmark packaging,
  tray behavior and accessibility before adopting.
- **Firewall/network binding:** bind configured private interfaces; create/remove an explicit
  firewall rule scoped to private networks with user consent. Never configure port
  forwarding. Discovery (mDNS) is only discovery; pairing authenticates.
- **Emulator process safety:** before writing saves, detect known emulator processes via
  process/toolhelp APIs and require process exit and stable snapshot; this is adapter work,
  not part of Phase 1 and not implemented in Rust or Python. Design the core API so adapters
  can provide "is target active?" and "stable snapshot" checks that the transaction layer
  enforces before commit.
- **Path/volume edge cases:** mapped network drives, OneDrive/placeholder files,
  case-insensitive but case-preserving directories, junctions, long paths and antivirus file
  locks need explicit tests on Windows 10/11. Avoid assuming POSIX permissions or atomic
  directory overwrite.

## 8. libnx / Switch boundary

- The Switch baseline is a libnx C NRO using newlib, miniz, jansson and SD/FAT filesystems.
  It has no Rust runtime, cargo toolchain or devkitPro setup in this environment; Phase 1
  made no Switch changes and performed no Switch build/hardware test.
- Do not assume the Rust core can run on Switch. Treat the Switch app as a separate client
  that must implement the same manifest validation and, for safe restores, an equivalent
  journal/backup/stage state machine in C using libnx filesystem APIs. Share test vectors
  (manifest JSON, archive fixtures, expected path decisions, journal cases) rather than
  binaries or untested assumptions.
- Switch-specific constraints for future work: FAT/exFAT rename and fsync semantics on SD,
  limited memory (stream hashing/decompression, avoid upstream `malloc(file_size)` pattern),
  miniz APIs for ZIP creation/extraction, and fsdev save mount/commit semantics (the current
  `cleanDir` + `moveSave` path is destructive and must be replaced). Switch has no TLS/pairing
  in baseline; Phase 2 pairing/TLS feasibility on Switch (certificate storage, entropy,
  memory, mbedtls/libnx support) must be investigated before claims.
- If a shared Rust protocol/manifest crate is built, keep it free of Windows-specific
  dependencies and provide fixture compatibility tests; compiling it for Switch is not a
  Phase 1 requirement and should only be attempted if a supported Rust-on-Switch target and
  review process are chosen later.

## 9. Recommended migration sequence (Phase 2+)

1. **Freeze v1 contract with tests:** port `transfer_engine` manifest/path validation, limits
   and recovery tests to Rust as fixture-based integration tests; run them against the same
   ZIP fixtures generated by `tests/helpers.py`. Keep Python implementation as reference
   until parity is demonstrated.
2. **Rust domain + transaction crate:** pure validation, manifest model, journal/state machine
   with injectable filesystem/state store and crash-point tests. No UI/network changes yet.
3. **Windows filesystem harness:** real NTFS tests for rename/backup/rollback, reparse points,
   case collisions, long paths and lock contention; verify directory fsync limitations and
   document them.
4. **Legacy transport compatibility module:** bounded TCP download/serve of v1 archives on a
   configurable bind address; test against existing Switch/desktop byte layouts using
   `tests/helpers.ArchiveHTTPServer`-style servers and real loopback sockets.
5. **Desktop integration:** replace or wrap the Python receiver behind the same transactional
   behavior; only then consider a new UI shell/Tauri. Keep old Dear PyGui path functional or
   explicitly version the switchover.
6. **Phase 2 authenticated service:** pairing, device identity, TLS, SQLite revision graph,
   service IPC, adapter interface and one emulator adapter. Do not enable unattended sync
   until process-active checks, stable snapshot, recovery and hardware/fixture tests exist.
7. **Switch client updates:** in parallel, implement manifest generation/validation and safe
   restore transaction in C; test on hardware with disposable saves and interruption cases.
   Treat Switch lifecycle automation as a separate high-risk phase.

## 10. Open questions and risks before migration

- Cross-process locking and crash consistency on Windows (sharing violations, antivirus,
  directory fsync, ReFS/network drives) need measured tests, not assumptions.
- `zip` crate metadata coverage (encrypted entries, symlinks, duplicate names, ZIP64 limits)
  must be verified at the pinned version or supplemented with manual central-directory
  checks.
- Unicode case folding/normalization behavior may differ between Python, Rust and Windows
  filesystem; fixtures must pin the policy, and conservative rejection is safer than guessing.
- Migrating journals from JSON to SQLite introduces two-phase consistency between database
  and filesystem states; keep filesystem recovery authoritative for in-flight commits or prove
  equivalence with crash tests.
- Switch TLS/pairing feasibility, memory limits and miniz SHA-256/size safety are unverified;
  do not schedule hardware automation before those are resolved and tested.
- No Rust code has been written or benchmarked in Phase 1; this document is a design
  evaluation, not evidence of Rust readiness or performance.
