# SaveBridge transfer protocol

Status date: 2026-12-20. This document defines **protocol v1 as implemented and tested in
this repository** and separates it from proposed future wire changes. The implementation is
in `transfer_engine.py` and `desktop/transfer_core.py`; the desktop receiver in
`desktop/main.py` calls `desktop/transfer_core.py`.

## 1. Scope and versions

Protocol v1 has two layers:

1. **Transport v1 (legacy-compatible HTTP-like TCP):** a GET request returns a whole ZIP
   archive; a second connection sends `SHUTDOWN`. This is unchanged from
   `hobby-lc/NX-Save-Sync` commit `4d08a499ae64f6d9aa4b1c3d3e34d80cdc09a292` so existing
   endpoints can still participate in the byte exchange.
2. **Archive manifest v1 (new in Phase 1):** the ZIP contains a root-level
   `savebridge-manifest.json` that versions the content format, supplies a transfer identity,
   lists every payload file with size and SHA-256, and optionally describes titles,
   game identity and profile information. A receiver that enforces v1 **rejects an archive
   without a valid manifest**.

The version number in the manifest is `protocol_version: 1` (integer). There is no numeric
version field on the wire headers in v1; the manifest is the version boundary. A receiver
must reject an unknown, missing, non-integer or mismatched `protocol_version`. There is no
downgrade negotiation: a legacy (manifest-less) archive is rejected by this receiver, not
accepted with weaker checks.

Phase 1 does **not** add pairing, authentication, encryption, chunked transfer, resumable
download, or a network completion acknowledgement. Those remain Phase 2 work and are
described separately in section 10 as proposals, not implemented v1 behavior.

## 2. Transport v1 messages

Transport is plain TCP, default port 8080. Both sender applications bind a listening socket
and serve one file named `temp.zip` on disk. The desktop sender currently binds `0.0.0.0:8080`;
the Switch NRO does the same. There is no request-ID or session handshake.

| Message | Direction | Wire form (implemented) | Meaning / receiver handling |
|---|---|---|---|
| Download request | Receiver → sender | `GET / HTTP/1.1\r\nHost: <host>\r\nConnection: close\r\n\r\n` | Any request whose first bytes do not contain `SHUTDOWN` is treated by existing senders as a request for `temp.zip`. Path and method are not interpreted. |
| Archive response | Sender → receiver | `HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Disposition: attachment; filename="temp.zip"\r\nContent-Length: <n>\r\nConnection: close\|keep-alive\r\n\r\n` followed by exactly `<n>` archive bytes | Desktop receiver requires an `HTTP/` status line with code `200`, a decimal non-negative `Content-Length`, and a bounded body. It reads exactly Content-Length bytes; a short body, early close, oversized declared length or extra bytes in the initial header buffer are rejected. |
| Not found | Sender → receiver | `HTTP/1.1 404 Not Found\r\n\r\n` | Desktop receiver treats any status other than 200 as an error. |
| Shutdown request | Receiver → sender | New TCP connection whose request contains `SHUTDOWN` (desktop receiver sends exactly `SHUTDOWN`) | Existing senders answer `HTTP/1.1 200 OK\r\n\r\nServer shutting down` (desktop/Switch wording varies) and stop the server. Desktop receiver sends this only after a complete download; failure to send it is non-fatal. It is unauthenticated and can be sent by any client that can reach the port. |
| Wire errors | — | None defined in v1 | There is no structured error frame. Failures are connection resets/timeouts, non-200 status, malformed headers/Content-Length, truncated or oversized bodies, or local validation/transaction errors reported by the receiving application. |

### Download sequencing and timeouts

Implemented desktop receiver behavior (`desktop/transfer_core.py: download_archive`):

1. Connect to configured host and port with a default 30 second connect and socket timeout.
2. Send the GET request above.
3. Read headers up to `\r\n\r\n`; reject if more than 64 KiB arrives before the terminator.
4. Parse status and headers; require status `200` and `Content-Length`.
5. Reject immediately if declared length exceeds the configured archive cap. The integrated
   desktop flow sets `max_bytes = Limits.total + Limits.manifest_bytes + 8 MiB`
   (by default 2 GiB + 1 MiB + 8 MiB).
6. Stream the body to a `.partial` file, fsync, verify exact length, atomically rename to the
   final temporary archive path, and send `SHUTDOWN`. On any failure the partial archive is
   removed and no destination is touched.
7. The socket timeout is a per-operation idle timeout; v1 has no separate whole-transfer
   wall-clock deadline, no retry and no resume.

The sender desktop HTTP handler is a minimal blocking handler; it does not validate the
request form beyond looking for `SHUTDOWN`, and sends the archive in 4 KiB chunks. The Switch
sender sets a 30 second send timeout and sends 64 KiB chunks.

## 3. Transfer initiation and archive layout

A transfer is initiated by the user in the sender UI (push/export) and the receiver UI
(pull/import). There is no discovery or automatic negotiation in v1.

The sender stages a directory and builds a ZIP. The ZIP must contain:

- `savebridge-manifest.json` at the archive root (forward-slash path, no directory prefix), and
- every file listed in the manifest, at the exact relative path declared in the manifest.

The existing title layout is preserved:

```text
savebridge-manifest.json
temp/<TITLE_ID>/<save files...>
temp/<TITLE_ID>/Title_Name/title.txt      (optional legacy display metadata)
```

`<TITLE_ID>` is a 16-character hexadecimal title ID. The desktop sender's `push()` stages
each selected title at `temp/<TITLE_ID>/`, then writes the manifest and archive with
`desktop/transfer_core.py:build_send_archive`. The manifest's optional `titles` array maps
each title ID to a root prefix (`temp/<TITLE_ID>`) and lists every payload file under that
root, including `Title_Name/title.txt` when present. The desktop receiver treats any file
whose title-relative path starts with `Title_Name/` (case-insensitive) as legacy display
metadata: its size/hash is validated on extraction, it is removed from the staging tree
before the payload verification, and it is not copied into the emulator save directory.
The desktop receiver takes display names from `titles[].game.name` (falling back to title ID),
not from the discarded `title.txt`.

Archives without `titles` are supported by the engine's flat `receive()` API for tests and
future single-tree transfers; the integrated desktop receiver requires `titles` and a mapping
for every listed title.

## 4. Manifest v1

`savebridge-manifest.json` is UTF-8 JSON, at most `Limits.manifest_bytes` (default 1 MiB) and
never larger than `Limits.per_file`. The parsed value must be a JSON object. Unknown extra
fields are ignored by validation but remain visible in `ManifestInfo.raw`; they are not used to
grant trust.

```json
{
  "protocol_version": 1,
  "transfer_id": "b62f1a8c9d4e4f0aa1b2c3d4e5f60718",
  "created_at": "2026-12-20T12:34:56Z",
  "files": [
    {
      "path": "temp/0100000000000000/save.dat",
      "size": 4096,
      "sha256": "64 lowercase hexadecimal characters"
    },
    {
      "path": "temp/0100000000000000/Title_Name/title.txt",
      "size": 9,
      "sha256": "64 lowercase hexadecimal characters"
    }
  ],
  "titles": [
    {
      "title_id": "0100000000000000",
      "root": "temp/0100000000000000",
      "game": {
        "title_id": "0100000000000000",
        "name": "Example Game"
      },
      "profile": {
        "name": "Player 1",
        "slot": 0
      }
    }
  ],
  "sender": {
    "application": "NX-Save-Sync desktop"
  }
}
```

### Field rules

| Field | Required | Rules |
|---|---|---|
| `protocol_version` | yes | Integer exactly `1`. Booleans and other types are rejected. |
| `transfer_id` | yes | String matching `^[A-Za-z0-9._:-]{1,128}$`. Desktop-generated IDs are 32 lowercase hex characters (`uuid4().hex`). It is recorded in the receiver's journal together with the local 32-hex transaction ID; the two are deliberately distinct. Duplicate transfer IDs are not currently deduplicated across transfers. |
| `created_at` | no | Sender-supplied UTC timestamp string (desktop writes `YYYY-MM-DDTHH:MM:SSZ`). Receiver does not trust it for ordering or conflict resolution. |
| `files` | yes | Array of up to `Limits.files` entries. Must contain exactly one entry per non-manifest file in the archive, with matching paths and sizes. Empty list is accepted by schema validation only if the archive likewise has no payload files. |
| `files[].path` | yes | Archive-relative path using `/`, validated as described in section 5, not `savebridge-manifest.json`, no trailing `/`. |
| `files[].size` | yes | JSON integer (not boolean), `0 <= size <= Limits.per_file`. Sum of sizes must not exceed `Limits.total`. Must equal the ZIP entry size. |
| `files[].sha256` | yes | 64 lowercase hex characters (SHA-256 of the uncompressed file bytes). |
| `titles` | no | If present: non-empty array, at most 1024 entries. Each entry has `title_id` (16 hex characters, case-insensitive uniqueness) and `root` (safe relative path, no trailing `/`); roots must not overlap (`a` and `a/b` overlap). Every listed file must lie under exactly one title root. |
| `titles[].game` | no | If present, an object. Only `title_id` (16 hex chars; must match the title entry if present) and `name` (string <= 512 chars, no CR/LF/NUL) are retained. Other keys are ignored. |
| `titles[].profile` | no | If present, an object. Only `name` (string <= 256 chars), `slot` (integer >= 0; booleans rejected), `user_id` (string <= 128 chars) are retained. |
| `game`, `profile` (top level) | no | Same validation as above; used for flat manifests without `titles`. Not used by the integrated multi-title desktop receiver. |
| `sender` | no | Free-form sender object; not validated in v1 and never trusted. The desktop sender writes `{"application": "NX-Save-Sync desktop"}` only for identification. |

### "Where available" metadata policy

Metadata is emitted only when the sender actually has it. The desktop sender knows the
title ID and the configured title display name, so it writes
`game: {"title_id": ..., "name": ...}` and omits `profile`. A profile is required to be
absent rather than guessed; `build_archive_from_tree()` accepts and validates `profile` only
when a caller supplies real profile data. The desktop UI currently does not supply one.
`Title_Name/title.txt` is still included as a payload entry for layout compatibility, but the
structured manifest metadata is authoritative.

## 5. Validation and limits

All validation happens **before** any destination directory is removed, renamed or written.
`inspect_archive()` reads the ZIP central directory and manifest without extracting; the
engine re-checks the archive when staging. The defaults in `transfer_engine.Limits` are:

| Limit | Default | Enforcement |
|---|---|---|
| `files` | 10,000 | Manifest entries and total ZIP entries (manifest counts as one extra) |
| `total` | 2 GiB | Sum of declared uncompressed payload sizes and staged bytes |
| `per_file` | 512 MiB | Each manifest file size and each ZIP entry |
| `ratio` | 200.0 | Uncompressed/compressed ratio per non-empty ZIP entry (`compress_size == 0` with nonzero size rejected) |
| `manifest_bytes` | 1 MiB | Manifest read cap (also capped by `per_file`) |
| `path_length` | 240 chars | Whole archive path |
| `depth` | 32 components | Archive path depth |

Path rules (applied to both manifest paths and every ZIP entry, including directories):

- Relative, forward-slash separated, no empty components, no `.` or `..`, no leading `/`.
- No backslash, drive letter prefix (`C:`), NUL or ASCII control characters, or Windows
  illegal characters `< > : " | ? *`.
- No component ending in `.` or space, no component starting with space, component length
  <= 255.
- Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`,
  compared before the first dot, case-insensitive) are rejected on all platforms.
- Paths are compared with Unicode NFC normalization and case folding; duplicate or colliding
  paths, and file/directory prefix conflicts (e.g. `a` and `a/b`), are rejected.
- ZIP entries using encryption flags, unsupported compression methods (only `ZIP_STORED` and
  `ZIP_DEFLATED` are allowed), or Unix external attributes indicating symlinks/special files
  are rejected. Directory/file attribute inconsistencies are rejected.
- Manifest inventory and archive inventory (excluding the manifest itself) must have identical
  path sets and matching sizes. During extraction every byte is counted and hashed, and the
  resulting SHA-256 and size must match the manifest. ZIP CRC errors, truncation and corrupted
  entries are reported as transfer errors.

Destination targets must have an existing directory parent; the destination itself must be a
directory if present (or absent for a fresh install), and must not be a symlink or Windows
reparse point. Destination parent links/reparse points are rejected. Checks are conservative
and platform-independent at validation time; actual rename behavior depends on the host
filesystem.

## 6. Receiving transaction, verification and completion acknowledgement

Receiving is validate → stage → verify → save pre-image → commit → verify destination →
proof-gated cleanup. A single transaction can replace multiple title destinations atomically
from the application's viewpoint: all placements share one journal and rollback restores every
touched destination.

States written to the durable journal (schema 1, `<state_root>/<tx>.json`):

```text
planned → receiving → staged → verified → preimage_saved → committing → committed
                                      ↘ rolled_back / failed / rollback_failed on failures
```

- **planned**: journal created atomically before any stage directory, containing the local
  transaction ID, protocol version, transfer ID, manifest SHA-256, per-placement destination,
  stage/backup paths, pre-existence flag, exact file inventory (path/size/sha256) and metadata
  list.
- **receiving**: stage directories created under `<destination_parent>/.savebridge/` as
  `<tx>.<index>.stage`; files stream from the ZIP into the stage with hash/count checks.
- **staged**: staged tree verified against the placement inventory (including hashes, no
  extra/missing files, no links).
- **verified**: ready to touch the destination.
- **preimage_saved**: each pre-existing destination atomically renamed to
  `<tx>.<index>.backup` in the same parent directory; missing destinations are tracked as
  `had_destination: false`.
- **committing / committed**: stage directories atomically renamed to their destination paths,
  every committed destination is re-read and hash-verified against the manifest, then a
  `commit_verified` record is written with state `committed` and fsynced. The network layer
  has no completion-ack message; the local durable journal record plus post-commit
  destination verification is the completion proof. Backups are deleted only after that
  proof is durable and verified. If cleanup fails, the journal remains in `committed` state
  with a cleanup-pending error so recovery can retry.

On any handled failure, the engine rolls back under the destination locks: stage directories
are removed, backups are restored over any partially committed destinations, and
non-pre-existing destinations created by the attempt are removed. If rollback itself fails,
the journal is left in `rollback_failed`, backups are preserved, and recovery must resolve it.
Fault injection callbacks used by tests can raise `BaseException` to simulate a process crash
at named points; in that case the journal and stage/backup trees remain for recovery.

### Recovery

`recover_transactions(state_root)` (and `desktop/transfer_core.recover_desktop_transactions`,
called at the start of desktop `pull`) is idempotent:

- For a journal in `committed`, `committing` or `preimage_saved`, if every destination matches
  its manifest inventory by hash and no stage remains, the commit is proven: backups and
  leftover stages/failed trees are removed and the journal is deleted.
- A `committed` journal whose destination cannot be verified is **never** treated as complete;
  the backup is preserved and a manual action result is reported.
- Other incomplete states are rolled back to the pre-image; stages are removed. Repeated
  recovery after success is a no-op (empty result list).
- Orphan `.stage`, `.failed` and `.json.tmp` files named with a transaction ID and lacking a
  journal under `state_root` are cleaned. Orphan `.backup` trees are reported and preserved;
  they are never auto-deleted without commit proof.
- Corrupt, mismatched or unsupported journals are reported as `manual` and left in place.

The desktop stores journals in `<configDir>/transactions/` (`%LOCALAPPDATA%/NX-Save-Sync/transactions`
on Windows); stage/backup directories live beside the destination under `.savebridge/` so
rename stays on the same volume.

### Error classes

All expected transfer failures are subclasses of `transfer_engine.TransferError` (re-exported
by `desktop/transfer_core.py`): `ManifestError` (manifest absent/invalid/inconsistent),
`ArchiveError` (ZIP/path/limit/hash/CRC problems), `TransactionError` (destination/staging/
commit/rollback problems), `RecoveryError` (invalid state root/recovery). Download-level
failures use `ReceiverError`; a missing title mapping uses `MissingMappingError` (subclass of
`ReceiverError`). The desktop UI catches these and reports failure without claiming success.

## 7. Switch compatibility and required Switch-side changes

The upstream Switch C code was **not modified** in Phase 1 and no Switch build or hardware
test was possible in this environment. Its behavior below is from source inspection only.

### Existing Switch receiver ← desktop sender

The desktop sender keeps the legacy layout `temp/<TID>/...` and adds only a root-level
`savebridge-manifest.json`. The unmodified Switch `pull.c` unzips every non-directory entry
to `sdmc:/` + entry name, so it will extract the manifest to `sdmc:/savebridge-manifest.json`
(an inert leftover file) and otherwise process `temp/<TID>` folders as before. Thus the
byte/archive layout is compatible enough for the unmodified NRO to participate in a manual
desktop→Switch transfer, **but that NRO still deletes existing save data before copying and
performs no manifest, path or hash validation**. Installing or treating that receiver as safe
requires the changes below; Phase 1's engine protects the desktop receiver only.

### Existing Switch sender → desktop receiver

The unmodified Switch `push.c` (`zipDir`/`zipDirRec`) writes `sdmc:/temp.zip` with miniz and
no manifest. The Phase 1 desktop receiver **rejects these archives as missing a manifest**.
To participate, the Switch sender must be changed to:

1. Compute each file's size and SHA-256 while walking `sdmc:/temp/` (miniz exposes CRC/hash
   helpers, but SHA-256 must be computed with a SHA-256 implementation; do not invent values
   or reuse CRC).
2. Build the manifest JSON with `protocol_version: 1`, a generated `transfer_id`, and a
   `files` inventory for every archived path including `temp/<TID>/Title_Name/title.txt`.
   Group entries under `titles[]` per `<TID>` with `root: "temp/<TID>"` and
   `game: {"title_id": "<TID>"}`; add `game.name` if the title name is known and `profile`
   only if the player/profile identity is genuinely available. The current Switch app has
   title IDs/names and a selected user slot, but user/profile metadata availability and
   appropriateness must be verified before emitting it.
3. Add `savebridge-manifest.json` at the ZIP root (e.g. via `mz_zip_writer_add_mem`), ideally
   after payload entries so the legacy receiver extraction is unchanged; the manifest must be
   written before serving `temp.zip`. The build must fail closed if hashing/manifest creation
   fails.
4. Harden ZIP generation (currently `malloc(file_size)` without bounds/errors) and add a
   manifest self-check before serving.

### Existing Switch receiver hardening (required for safe Switch restores)

To make Switch-side imports use the same v1 guarantees, `pull.c` would need a native
equivalent of the engine: validate archive paths/limits/manifest before touching `save:/`,
reject legacy manifest-less or mismatched archives, stage and hash-verify files, keep a
pre-image backup, journal states on SD, atomically switch/restore, and recover incomplete
transactions. It must not use the current `unzip()` + `cleanDir()` + `moveSave()` sequence.
This is not implemented in Phase 1.

## 8. Security properties and non-properties

Implemented and tested on the desktop path: path traversal/absolute/reserved-name rejection,
duplicate and case-collision rejection, ZIP bomb/size/count/ratio limits, manifest required
and schema checked, per-file SHA-256 and size verified before destination modification, staged
atomic replacement with backup/rollback, durable journaling, crash-recovery idempotence, and
backup preservation when commit cannot be proven.

Not provided in v1: device pairing, authentication, authorization, encryption, integrity of
the transport itself (manifest hashes protect against accidental corruption and archive-level
tampering relative to the manifest, but an attacker who can replace the whole archive can
supply self-consistent hashes), replay/duplicate-transfer prevention, bind-interface
restriction, firewall setup, emulator process-active detection, TLS certificate handling, or
Switch-side safety. See `docs/SECURITY.md`.

## 9. Versioning rules

- Adding optional manifest fields that older v1 receivers ignore is backward-compatible for
  those receivers only if the sender keeps `protocol_version: 1` semantics; security-relevant
  semantics (such as new validation rules or transport authentication) require a new
  `protocol_version` and receiver rejection of unsupported versions.
- Changing the download request/response framing, adding chunk messages, or requiring
  exchange of an explicit manifest outside the archive requires protocol v2 or a negotiated
  version. v1 receivers ignore unknown HTTP request targets and do not perform version
  negotiation.
- `transfer_engine.PROTOCOL_VERSION`, manifest validation and desktop tests must be updated
  together with any version bump.

## 10. Proposed (not implemented) authenticated transport

For Phase 2 and later, the following is a direction only; none of it is implemented or
tested in this repository: explicit `HELLO`/version negotiation with device pairing and
pinned identity, authenticated `GET_MANIFEST`/`GET_CHUNK` or streamed transfer messages with
request IDs and bounded sizes, authenticated `COMMIT`/`ACK` with replay protection, structured
error responses, TLS 1.3 transport with certificate pinning, and resume/timeout policy. The
Phase 1 manifest schema and transaction/recovery invariants are intended to carry forward as
the content and local commit layer underneath such a protocol.
