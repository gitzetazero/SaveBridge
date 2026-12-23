# Security and data integrity

Status date: 2026-12-20. This document distinguishes **implemented and tested Phase 1
controls** from planned Phase 2 controls and unverified areas. Baseline details are preserved
in `docs/PHASE1-AUDIT.md`.

## Baseline findings (pre-Phase 1 audit)

The audited baseline transfers a ZIP over raw TCP port 8080 without pairing, authentication or
encryption. The server binds to all IPv4 interfaces. The upstream desktop extracts an incoming
archive with `extractall` and then deletes entries in the mapped destination before copying.
The UI/README warns about deletion, but there is no verified snapshot or rollback mechanism.
There is no SHA-256 validation or protocol version. The upstream Switch receiver also extracts
without path checks and deletes `save:/` contents before copying. These properties make the
baseline workflow unsuitable for unattended use on untrusted networks or automatic save
restoration.

## Implemented Phase 1 controls (desktop path)

The real desktop receiver (`desktop/main.py` → `desktop/transfer_core.py` →
`transfer_engine.py`) now uses the safe pipeline. All legacy `extractall`,
pre-validation destination deletion, and relative-path `rmtree` paths were removed from the
desktop code in this repository. The upstream snapshot remains untouched as historical
reference.

- **Untrusted input validation:** archive entries and manifest paths are validated for
  traversal/absolute paths, backslashes, drive letters, Windows reserved device names, illegal
  characters, component/path depth and length limits, Unicode NFC/case-fold duplicate and
  prefix collisions. Encrypted entries, unsupported compression methods, symlink/special Unix
  modes, directory/file conflicts and duplicate ZIP entries are rejected.
- **Manifest required and versioned:** archives must contain root-level
  `savebridge-manifest.json` with `protocol_version: 1`, a bounded transfer ID, complete inventory,
  sizes and lowercase SHA-256 hashes; optional title/game/profile metadata is schema-validated
  without inventing unavailable fields. Manifest-less legacy archives are rejected by the
  desktop receiver. See `docs/PROTOCOL.md`.
- **Resource limits:** defaults cap file count (10,000), total size (2 GiB), per-file size
  (512 MiB), compression ratio (200:1), manifest size (1 MiB), path length (240) and depth
  (32). Actual streamed bytes, sizes and hashes are checked during staging, not only ZIP
  metadata.
- **Hash and integrity verification:** every payload file is streamed into a private stage
  beside the destination and verified by size + SHA-256; the manifest inventory must match the
  archive inventory. Legacy `Title_Name/` entries are validated then excluded from the staged
  save payload. The staged tree is re-verified before any destination is touched, and each
  committed destination is re-verified against the manifest after atomic swap.
- **Transactional replacement with recovery:** a durable atomic journal tracks
  `planned → receiving → staged → verified → preimage_saved → committing → committed` (plus
  failure states). Pre-existing destinations are renamed to same-volume `.backup` trees; stage
  directories are renamed into place; handled failures roll back under destination locks.
  `recover_transactions()`/`recover_desktop_transactions()` is idempotent, restores incomplete
  states, cleans abandoned stages/temp files, and preserves/report orphan backups. Backups are
  deleted only after a durable commit record and post-commit destination hash verification.
  A `committed` journal whose destination cannot be hash-verified is never auto-cleaned.
- **Bounded download:** desktop download requires HTTP 200 and a valid bounded
  `Content-Length`, enforces a maximum archive size derived from limits, applies connect/socket
  timeouts, rejects truncated/oversized responses, writes via a `.partial` file with fsync,
  and removes partial downloads on failure. Missing manifest validation happens before mapping
  prompts or destination changes.
- **Destination checks:** destination must be an existing directory or absent under an existing
  parent directory; symlink/reparse-point destinations and parents are rejected. Destination
  locks prevent same-process concurrent transactions against the same path.
- **Failure reporting:** classified errors (`ManifestError`, `ArchiveError`,
  `TransactionError`, `RecoveryError`, `ReceiverError`, `MissingMappingError`) are caught by
  the desktop UI; success is reported only after commit verification.

### Tested behavior

The stdlib `unittest` suite (`python -m unittest discover -s tests -t .`) exercises the engine
and the integrated desktop receiver path (`desktop.transfer_core.receive_from_host`) over a
real loopback TCP server. It covers valid transfers, corrupted/truncated archives, missing
manifests, hash and size mismatches, path traversal and Windows reserved names, duplicate
entries/paths, ZIP bombs and limits, existing-save preservation, failed staging, failed commit,
rollback after swap, interrupted recovery at multiple states, repeated recovery, commit-proof
backup preservation, manifest generation/metadata, successful replacement, multi-title
metadata handling, incomplete/oversized download handling and a 10 MiB large-save transfer.
All 28 tests passed on the Windows development host at the time of writing.

### Not verified / remaining limitations

- **Transport is still unauthenticated and unencrypted.** Plain TCP port 8080 with a
  legacy HTTP-like GET, no pairing, no peer identity, no TLS, no replay protection; the
  desktop sender still binds `0.0.0.0:8080` and accepts unauthenticated `SHUTDOWN`. Manifest
  hashes detect corruption/tampering relative to the manifest but cannot stop an attacker who
  replaces the whole archive with a self-consistent one. Do not expose the listener to
  untrusted networks or use unattended sync yet.
- **Switch side is unchanged and unsafe.** The upstream NRO sender emits no manifest, so the
  desktop receiver rejects its archives. The upstream NRO receiver can read the desktop v1
  layout (manifest lands harmlessly on SD as an extra file) but still extracts without
  validation and deletes `save:/` before copying. Required Switch-side changes are documented
  in `docs/PROTOCOL.md`; no Switch build or hardware test was possible here.
- **Only the desktop receiving path is protected.** Sender-side staging on desktop copies
  selected save folders into the legacy temp tree before archiving; it does not stop an
  emulator that is actively writing to those folders. Emulator process-active detection and
  stable snapshots are not implemented.
- **Crash recovery was tested by fault injection in-process** (including `BaseException`
  simulated termination) and via engine/recovery unit tests, not by real power loss or
  process kill on every filesystem variant. Directory fsync is best-effort on Windows.
  Locks are per-process, not cross-process OS file locks.
- **Recovery scope:** journal recovery and orphan stage/temp cleanup scan the configured state
  root; desktop state journals live in `<configDir>/transactions` while stage/backup
  directories live in each destination's parent `.savebridge`. Journals repair their known
  placement paths, but a `.savebridge` stage left without a journal (e.g. journal manually
  deleted) is not discovered by scanning an unrelated state root; orphan backups are always
  preserved rather than guessed.
- **UI/runtime:** Dear PyGui and Windows keyboard integration were not launched in this
  environment; tests exercise the same non-UI core invoked by `desktop/main.py`. Qt/UI
  behavior on Windows and Linux is unverified. Desktop receiver behavior on mapped network
  drives/OneDrive/NTFS reparse edge cases is not hardware-tested.
- **No SQLite/version history or retention policy** exists yet; Phase 1 journals are JSON
  files local to the machine. Automatic cleanup of committed backups is intentional after
  proof, so only the current destination (not historical revisions) is retained.

## Required design controls (Phase 2 and later, not yet implemented)

The following remain design requirements for later phases and must not be read as implemented:

- Pair devices through a short-lived user-approved code/QR exchange. Authenticate every request
  and bind credentials to a device identity. Discovery advertises endpoints only; it confers no
  trust.
- Encrypt transport with a reviewed TLS configuration. Pin paired peer identity; reject
  downgrade and unknown protocol versions. Use request IDs, replay-resistant pairing/session
  semantics and explicit authorization for restore operations; add explicit acks and
  structured errors to the versioned protocol.
- Use SQLite parameterized queries, migrations and transactions for metadata/revision history.
  Store secrets in Windows Credential Manager/DPAPI and an appropriate Switch secure-storage
  mechanism after feasibility review; never log credentials or save contents.
- Bind the Windows listener only to selected private interfaces. Provide an explicit,
  removable firewall rule limited to private networks and the configured port. Never configure
  Internet port forwarding.
- Add emulator process-active observation and post-exit stable snapshots before any write;
  never edit emulator data while its process is active.
- Redact save paths, user identifiers and content from routine logs. Diagnostic bundles require
  explicit review and exclude save data, keys and credentials.

## Restore state machine

Implemented: `planned → receiving → staged → verified → preimage_saved → committing → committed`

Failure before commit removes only the staging tree (and restores any moved pre-image during
the preimage phase). Failure during commit consults the durable journal to restore the
pre-image or finish the same verified commit; backups are only deleted after commit proof and
destination hash verification. In Phase 2, do not report a revision as current until the
destination and database agree, and keep the previous verified revision under an explicit
retention policy; the Phase 1 engine retains only the pre-image until the commit is proven.

## Switch launch behavior

Launch preflight must have a hard deadline, cancellation path and local-save fallback.
Unknown firmware/Atmosphère hashes must disable the integration before patching or intercepting
a launch. Installation must preserve originals and provide exact recovery/uninstall
instructions. No compatibility claim should rely solely on compilation or simulated lifecycle
events. None of this is implemented in Phase 1.
