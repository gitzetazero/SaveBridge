# Phase 1 continuation audit (pre-change findings)

Date: 2026-12-20
Scope: `transfer_engine.py` (uncommitted preliminary engine), `upstream-NX-Save-Sync/desktop/main.py`,
`upstream-NX-Save-Sync/switch/src/push.c`, `pull.c`, `main.c`, `util.c`.
The upstream snapshot was inspected read-only at commit
`4d08a499ae64f6d9aa4b1c3d3e34d80cdc09a292` and was not modified.

This document records weaknesses found **before** changing the implementation.

## 1. Preliminary `transfer_engine.py`

The preliminary engine contained some useful checks, but it was not a complete safe transfer
transaction and it was not reachable from the desktop application.

### Integration and protocol gaps

- Not imported or called anywhere in `desktop/main.py`. The real receiver still used
  `zipfile.extractall()` and recursive destination deletion.
- No manifest generation existed in the desktop sender (`push()`/`zipfile.ZipFile`).
- Manifest v1 required only `protocol_version == 1`, a string `transfer_id`, and a flat
  `files` list. It had no game identity, profile metadata, protocol negotiation, sender
  metadata or title grouping. It could not represent the existing multi-title archive layout
  (`temp/<TID>/...` plus `Title_Name/title.txt`).
- Existing Switch NRO archives have no manifest at all. The preliminary engine would reject
  every unmodified Switch→PC archive with no documented protocol change or compatibility path.
- The manifest `transfer_id` was never related to the local transaction identifier or to any
  journal field, and `protocol_version: true` was accepted because `True == 1` in Python.
- Exceptions were raw `BadZipFile`, `JSONDecodeError`, `KeyError`, `AttributeError` and `OSError`
  values rather than classified transfer errors.

### Path, archive and limit gaps

- `_safe_name()` rejected `..`, drive letters, backslashes and Windows-illegal characters, but
  allowed Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`-`COM9`,
  `LPT1`-`LPT9`), overlong components and paths, and Unicode-normalisation aliases.
- Prefix collisions (`a` declared as a file and `a/b` declared as another file) were not
  rejected up front; they failed later with incidental filesystem errors.
- Duplicate paths inside the manifest `files` list silently overwrote earlier entries.
- `size` accepted booleans (`isinstance(True, int)`) and had no check against the archive's
  declared central-directory size before extraction.
- No encrypted-entry rejection, no compression-method allowlist, no symlink/special-file
  rejection; directory entries and Unix mode bits were not validated.
- `zipfile` CRC verification depended on reading to EOF; no explicit check existed. The manifest
  was read with an unbounded `z.read(MANIFEST)` up to the general total limit rather than a
  dedicated manifest cap.
- Compression-ratio and size checks used untrusted central-directory metadata only and did not
  cap manifest size, path depth or entry-name length.
- No destination symlink/reparse-point check; `Path.resolve()` would follow a destination
  symlink and then rename the symlink target. A destination that was a regular file was
  accepted until cleanup failed after commit.
- Staging/backup/state directory `.savebridge` was created before archive validation, so an
  invalid archive still created filesystem side effects.
- No concurrency control; the desktop server starts a thread per connection and two transfers
  to the same destination could race with independent UUIDs.

### Transaction and recovery gaps

- No recovery API existed. Journals, `.stage` directories and `.backup` directories left by a
  crash were never inspected or cleaned.
- Journal writes used `Path.write_text()` directly: no atomic temp-file replace, no `fsync`,
  no durable parent-directory update. A crash mid-write could corrupt the only journal.
- Journal state was only an ad-hoc string with no timestamps, transfer identity, backup/staging
  tracking flags, per-file commit inventory, destination pre-existence flag or errors.
- Staging failures left the partial `.stage` directory and journal in place.
- Rollback only ran inside `except Exception`, and only restored the backup when
  `not dest.exists()`. It did not clean stages, could not roll back a post-swap failure, and
  could mask the original error if restoration failed.
- A crash between `os.replace(dest, backup)` and `os.replace(stage, dest)` left the destination
  missing with no automatic recovery.
- A crash after `os.replace(stage, dest)` but before the journal said `committed` left the
  backup orphaned and the transaction ambiguous.
- After marking `committed`, the engine immediately ran `shutil.rmtree(backup)` without
  verifying the committed destination and without a durable completion record. A failure while
  deleting the backup could partially destroy the only rollback copy; a crash left the journal
  saying `committed` with an unknown backup state.
- No post-commit hash verification of the destination and no commit-proof inventory in the
  journal.
- No cleanup of abandoned stages, Orphan backups were neither preserved nor reported.
- Fault injection only existed at one point (`fault()` before stage→destination), so staging,
  backup, post-swap and post-commit failures could not be tested.

## 2. Existing desktop receiver (`upstream-NX-Save-Sync/desktop/main.py`)

Every place where incoming saves are extracted, copied, replaced or deleted:

1. `downloadZip()` (lines 130-194): opens `scriptDir/temp.zip` with `"wb"` and streams bytes
   before any validation. It does not bound total response size; header parsing is line-based
   and expects `Content-Length`; failure paths can still leave a partial `temp.zip`. It sends
   the unauthenticated `SHUTDOWN` command on a second connection after download.
2. `pull()` lines 875-876: `zipfile.ZipFile(...).extractall(scriptDir)` extracts the entire
   archive directly into the application directory with no path validation, size limits,
   duplicate checks, manifest or hash verification.
3. `pull()` lines 882-892: reads `temp/<TID>/Title_Name/title.txt` and calls
   `shutil.rmtree(titleFile)` on the extracted `Title_Name` directory.
4. `pull()` lines 910-926: **destructive legacy replacement**. If the configured destination
   exists, it iterates `os.listdir(dstDir)` and calls `os.unlink()`/`shutil.rmtree()` on every
   entry, deleting the existing save before any incoming file has been proven valid. If the
   copy later fails, the old save is already gone.
5. `pull()` lines 927-934: copies or `copytree`s files from the extracted `temp/<TID>` into
   `dstDir` non-atomically; partial copies remain on error. No rollback/backup exists.
6. `cleanUp()` lines 747-751: removes `temp.zip` and the entire `temp` directory.
7. `checkForTemp()` lines 763-767: on starting a pull, deletes any existing `temp.zip` and
   `temp` directory.
8. `uploadZip.run()` lines 281-284: server shutdown deletes `temp.zip` and `temp` with
   unguarded `os.remove`/`shutil.rmtree`.
9. `push()` lines 962-964: on a missing configured save folder, runs `shutil.rmtree("temp")`
   relative to the current working directory.
10. `createWindow()` lines 588-589: constructs an unused `uploadZip()` server object while
    exiting.

Other desktop problems:

- `downloadZip` failure paths reference `client_socket` in `finally` even if socket creation
  failed; `file_handle` is not closed on all exception paths.
- No timeout is set on the receiving socket; a stalled sender can block indefinitely.
- No response-size cap or Content-Length consistency check (short reads, extra bytes,
  oversized archives).
- `uploadZip` binds `0.0.0.0:8080` and accepts unauthenticated `SHUTDOWN` from any client.
- `push()` zips from paths relative to the process working directory (`'temp'`, `'temp.zip'`)
  while other logic uses `scriptDir`; the ZIP is written once per selected title in a loop over
  a growing `temp` tree.
- No manifest or hash inventory is produced before serving the ZIP; no game/profile metadata is
  written.

## 3. Existing ZIP generation

- Switch `push.c` (`zipDirRec`/`zipDir`, lines 225-293): recursively walks `sdmc:/temp/` and
  writes `sdmc:/temp.zip` with miniz. Entries are named `temp/<TID>/...` and include
  `temp/<TID>/Title_Name/title.txt`. Reads whole files into `malloc(file_size)` with no size
  check or hash; no manifest; compression optional by config.
- Desktop `push()` (lines 945-979): copies selected configured save folders into `temp/<TID>/`
  and writes `temp.zip` with `zipfile.ZIP_DEFLATED`, archiving entries as `temp/<TID>/...`.
  No manifest, hashes, size limits or metadata.
- Existing archives therefore carry no protocol version, transfer ID, inventory, sizes for
  verification or SHA-256 hashes.

## 4. Existing TCP protocol

- Both senders are minimal HTTP-like servers on TCP port 8080:
  - Desktop `uploadZip.handle_client()` / Switch `handleHttp()` respond to any request with
    `temp.zip` if present; response is `HTTP/1.1 200 OK` with `Content-Type: application/zip`,
    `Content-Length`, `Connection: close` (desktop) or `keep-alive` (Switch).
  - A separate connection whose first bytes contain `SHUTDOWN` stops the server.
- Desktop `downloadZip()` and Switch `pull.c:downloadZip()` connect, send
  `GET / HTTP/1.1...`, parse headers manually, save to `temp.zip`, then send `SHUTDOWN`.
- There is no version negotiation, handshake, request identity, manifest exchange, chunking,
  hashing, per-message size limit, response status validation on the Switch side, or timeout
  on desktop. Neither side authenticates or encrypts (documented as baseline limitation, not
  solved by Phase 1).
- Existing archive directory layout is `temp/<TID>/<save files>` plus optional
  `temp/<TID>/Title_Name/title.txt`. Both receivers depend on that layout.

## 5. Existing Switch receiver (`upstream-NX-Save-Sync/switch/src/pull.c`)

- `unzip()` (lines 119-158) extracts every non-directory entry to
  `sdmc:/` + `file_stat.m_filename` with no path traversal, duplicate, size/ratio, encryption,
  symlink or manifest validation. `makeDir()` creates parent directories. It can overwrite
  arbitrary files under `sdmc:/` if the archive is hostile.
- `pull()` lines 483-490: calls `cleanDir("save:/")` to delete every existing save entry, then
  `moveSave(backup_path, "save:/")` to copy staged files, then `fsdevCommitDevice("save")`.
  There is no backup, staging verification, hash check or rollback; failure/termination after
  `cleanDir` leaves the console save partially or completely deleted. The migration also moves
  the `Title_Name` metadata folder into the save filesystem for archives containing it.
- `checkTempZip()`/`checkTempFolder()` delete `sdmc:/temp.zip` / `sdmc:/temp/` on user request.
- `push.c` `cleanUp()` (via `util.c` `removeDir`) removes the temp tree and `temp.zip`.

## 6. Phase 1 gaps to close

1. Integrate a validated, staged, journaled transaction engine into the actual desktop
   receiving path and remove all `extractall`/pre-validation destination deletion paths.
2. Generate manifests in the desktop sender with protocol version, transfer identity, available
   game/profile metadata, complete inventory, sizes and SHA-256 hashes, while keeping the
   existing archive layout and root-level manifest ignored safely by existing Switch receivers.
3. Validate the manifest completely before any destination data is modified; reject legacy
   manifest-less archives (document the required Switch sender change instead of silently
   trusting them).
4. Implement durable atomic journals, explicit transaction states, backup/staging/commit
   tracking, idempotent crash recovery, safe rollback, abandoned-stage cleanup and
   commit-proof-gated backup deletion.
5. Test the real integrated receiving path (not just helpers) for valid and invalid transfers,
   preservation of existing saves, rollback, interruption recovery, repeated recovery and large
   saves.
6. Document protocol v1, compatibility and required Switch-side changes, plus the Rust
   migration evaluation and updated security/roadmap/architecture status.
