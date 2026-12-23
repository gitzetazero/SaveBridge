"""SaveBridge Phase 1 safe transfer engine.

Protocol v1: an archive contains ``savebridge-manifest.json`` at its root plus the
payload files. The manifest lists protocol version, transfer identity, optional
game/profile metadata, and a complete inventory of file paths, sizes and SHA-256
hashes. Receiving is validate-then-stage-then-journaled-commit with durable
backups and crash recovery.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import stat
import threading
import unicodedata
import uuid
import zipfile
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Callable

PROTOCOL_VERSION = 1
MANIFEST = "savebridge-manifest.json"
JOURNAL_SCHEMA = 1
TX_RE = re.compile(r"^[0-9a-f]{32}$")
TRANSFER_ID_RE = re.compile(r"^[A-Za-z0-9._:-]{1,128}$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
TITLE_RE = re.compile(r"^[0-9A-Fa-f]{16}$")
WINDOWS_RESERVED = {
    "CON", "PRN", "AUX", "NUL",
    *(f"COM{i}" for i in range(1, 10)),
    *(f"LPT{i}" for i in range(1, 10)),
}
ALLOWED_METHODS = {zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED}
CHUNK = 1024 * 1024


class TransferError(Exception):
    """Base class for rejected or failed transfers."""


class ManifestError(TransferError):
    pass


class ArchiveError(TransferError):
    pass


class TransactionError(TransferError):
    pass


class RecoveryError(TransferError):
    pass


@dataclass
class Limits:
    files: int = 10_000
    total: int = 2 * 1024 ** 3
    per_file: int = 512 * 1024 ** 2
    ratio: float = 200.0
    manifest_bytes: int = 1024 ** 2
    path_length: int = 240
    depth: int = 32


@dataclass
class FileEntry:
    path: str
    size: int
    sha256: str


@dataclass
class TitleInfo:
    title_id: str
    root: str
    game: dict | None = None
    profile: dict | None = None


@dataclass
class ManifestInfo:
    protocol_version: int
    transfer_id: str
    files: list[FileEntry]
    titles: list[TitleInfo]
    raw: dict
    manifest_sha256: str
    archive: str


@dataclass
class RecoveryResult:
    transaction_id: str
    action: str
    detail: str = ""
    ok: bool = True


# ---------------------------------------------------------------------------
# Filesystem helpers
# ---------------------------------------------------------------------------

def _is_link(path: Path) -> bool:
    try:
        if path.is_symlink():
            return True
    except OSError:
        return True
    try:
        st = os.lstat(path)
    except FileNotFoundError:
        return False
    except OSError:
        return True
    if hasattr(os.path, "isjunction") and os.path.isjunction(path):
        return True
    # Windows reparse points: FILE_ATTRIBUTE_REPARSE_POINT = 0x400
    attrs = getattr(st, "st_file_attributes", 0)
    return bool(attrs & 0x400)


def _fsync_dir(path: Path) -> None:
    try:
        fd = os.open(str(path), os.O_RDONLY)
    except OSError:
        return
    try:
        os.fsync(fd)
    except OSError:
        pass
    finally:
        os.close(fd)


def _atomic_write_json(path: Path, data: dict) -> None:
    raw = json.dumps(data, sort_keys=True, separators=(",", ":")).encode("utf-8")
    tmp = path.with_name(path.name + ".tmp")
    with open(tmp, "wb") as f:
        f.write(raw)
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)
    _fsync_dir(path.parent)


def _ensure_state_dir(state_root: Path) -> Path:
    root = Path(state_root)
    if _is_link(root):
        raise TransactionError("state directory is a link/reparse point")
    root.mkdir(parents=True, exist_ok=True)
    if not root.is_dir() or _is_link(root):
        raise TransactionError("invalid state directory")
    return root


def _sha256_file(path: Path) -> tuple[int, str]:
    h = hashlib.sha256()
    n = 0
    with open(path, "rb") as f:
        while True:
            b = f.read(CHUNK)
            if not b:
                break
            n += len(b)
            h.update(b)
    return n, h.hexdigest()


def _remove_tree(path: Path, *, allow_root: Path) -> None:
    """Remove a staging/failed path known to belong to a transaction."""
    try:
        if not os.path.lexists(path):
            return
    except OSError:
        return
    if _is_link(path) or path.is_file():
        try:
            path.unlink()
        except OSError:
            pass
        return
    # Guard: never remove an ancestor of the state root or a filesystem root.
    try:
        rp = Path(os.path.abspath(path))
        ar = Path(os.path.abspath(allow_root))
        if rp == ar or rp in ar.parents:
            raise TransactionError("refusing to remove protected directory")
    except Exception:
        raise
    shutil.rmtree(path, ignore_errors=False)


def _fault(fault: Callable | None, event: str, detail: str = "") -> None:
    if fault is None:
        return
    try:
        fault(event, detail)
    except TypeError:
        # Backwards-compatible no-argument fault hook.
        if detail:
            raise
        fault()


# ---------------------------------------------------------------------------
# Path and manifest validation
# ---------------------------------------------------------------------------

def _safe_name(name: str, limits: Limits | None = None) -> bool:
    if not isinstance(name, str) or not name:
        return False
    if "\x00" in name or "\\" in name or name.startswith("/"):
        return False
    if re.match(r"^[A-Za-z]:", name):
        return False
    if any(ord(c) < 32 or c in '<>:"|?*' for c in name):
        return False
    stripped = name[:-1] if name.endswith("/") else name
    if not stripped:
        return False
    parts = stripped.split("/")
    if limits and (len(parts) > limits.depth or len(name) > limits.path_length):
        return False
    for p in parts:
        if p in ("", ".", ".."):
            return False
        if p.endswith((".", " ")) or p.startswith(" "):
            return False
        if len(p) > 255:
            return False
        base = p.split(".", 1)[0].upper()
        if base in WINDOWS_RESERVED:
            return False
    return True


def _norm_key(path: str) -> str:
    return unicodedata.normalize("NFC", path).casefold()


def _check_file_path_set(paths: list[str], limits: Limits) -> None:
    keys: set[str] = set()
    for p in paths:
        if not _safe_name(p, limits) or p.endswith("/"):
            raise ManifestError(f"unsafe manifest path: {p!r}")
        key = _norm_key(p)
        if key in keys:
            raise ManifestError("duplicate or colliding manifest path")
        keys.add(key)
    # Reject a file path that is an ancestor of another file path.
    for p in paths:
        parts = _norm_key(p).split("/")
        for i in range(1, len(parts)):
            if "/".join(parts[:i]) in keys:
                raise ManifestError("file/directory prefix conflict in manifest")


def _validate_metadata(meta: Any, label: str) -> dict | None:
    if meta is None:
        return None
    if not isinstance(meta, dict):
        raise ManifestError(f"{label} must be an object")
    out: dict = {}
    if label == "game":
        if "title_id" in meta:
            if not isinstance(meta["title_id"], str) or not TITLE_RE.fullmatch(meta["title_id"]):
                raise ManifestError("invalid game.title_id")
            out["title_id"] = meta["title_id"]
        if "name" in meta:
            if not isinstance(meta["name"], str) or len(meta["name"]) > 512:
                raise ManifestError("invalid game.name")
            if any(c in meta["name"] for c in "\r\n\x00"):
                raise ManifestError("invalid game.name")
            out["name"] = meta["name"]
    else:
        if "name" in meta:
            if not isinstance(meta["name"], str) or len(meta["name"]) > 256:
                raise ManifestError("invalid profile.name")
            out["name"] = meta["name"]
        if "slot" in meta:
            if type(meta["slot"]) is not int or meta["slot"] < 0:
                raise ManifestError("invalid profile.slot")
            out["slot"] = meta["slot"]
        if "user_id" in meta:
            if not isinstance(meta["user_id"], str) or len(meta["user_id"]) > 128:
                raise ManifestError("invalid profile.user_id")
            out["user_id"] = meta["user_id"]
    return out


def validate_manifest_dict(raw: Any, limits: Limits) -> tuple[str, list[FileEntry], list[TitleInfo]]:
    if not isinstance(raw, dict):
        raise ManifestError("manifest must be a JSON object")
    pv = raw.get("protocol_version")
    if type(pv) is not int or pv != PROTOCOL_VERSION:
        raise ManifestError("unsupported protocol_version")
    tid = raw.get("transfer_id")
    if not isinstance(tid, str) or not TRANSFER_ID_RE.fullmatch(tid):
        raise ManifestError("invalid transfer_id")
    files_raw = raw.get("files")
    if not isinstance(files_raw, list) or len(files_raw) > limits.files:
        raise ManifestError("invalid or excessive files list")
    files: list[FileEntry] = []
    total = 0
    for item in files_raw:
        if not isinstance(item, dict):
            raise ManifestError("invalid file entry")
        p, sz, h = item.get("path"), item.get("size"), item.get("sha256")
        if not isinstance(p, str) or not _safe_name(p, limits) or p.endswith("/"):
            raise ManifestError("unsafe manifest path")
        if p == MANIFEST or _norm_key(p) == _norm_key(MANIFEST):
            raise ManifestError("manifest cannot list itself")
        if type(sz) is not int or sz < 0 or sz > limits.per_file:
            raise ManifestError("invalid file size")
        if not isinstance(h, str) or not SHA256_RE.fullmatch(h):
            raise ManifestError("invalid sha256")
        files.append(FileEntry(p, sz, h))
        total += sz
    if total > limits.total:
        raise ManifestError("manifest total size limit exceeded")
    _check_file_path_set([f.path for f in files], limits)

    titles: list[TitleInfo] = []
    titles_raw = raw.get("titles")
    if titles_raw is not None:
        if not isinstance(titles_raw, list) or not titles_raw or len(titles_raw) > 1024:
            raise ManifestError("invalid titles list")
        seen_ids: set[str] = set()
        roots: list[str] = []
        for t in titles_raw:
            if not isinstance(t, dict):
                raise ManifestError("invalid title entry")
            title_id = t.get("title_id")
            root = t.get("root")
            if not isinstance(title_id, str) or not TITLE_RE.fullmatch(title_id):
                raise ManifestError("invalid title_id")
            if title_id.upper() in seen_ids:
                raise ManifestError("duplicate title_id")
            seen_ids.add(title_id.upper())
            if not isinstance(root, str) or root.endswith("/") or not _safe_name(root, limits):
                raise ManifestError("invalid title root")
            game = _validate_metadata(t.get("game"), "game")
            profile = _validate_metadata(t.get("profile"), "profile")
            if game and "title_id" in game and game["title_id"].upper() != title_id.upper():
                raise ManifestError("game title_id does not match title entry")
            roots.append(root)
            titles.append(TitleInfo(title_id, root, game, profile))
        nroots = [_norm_key(r) for r in roots]
        for i, a in enumerate(nroots):
            for b in nroots[i + 1:]:
                if a == b or a.startswith(b + "/") or b.startswith(a + "/"):
                    raise ManifestError("overlapping title roots")
        # Every file must belong to exactly one title root.
        for f in files:
            k = _norm_key(f.path)
            owners = [r for r in nroots if k.startswith(r + "/")]
            if len(owners) != 1:
                raise ManifestError("file outside title roots")
    else:
        _validate_metadata(raw.get("game"), "game")
        _validate_metadata(raw.get("profile"), "profile")
    return tid, files, titles


def _open_zip_checked(archive: str | os.PathLike, limits: Limits):
    try:
        z = zipfile.ZipFile(archive)
    except (zipfile.BadZipFile, OSError) as exc:
        raise ArchiveError(f"invalid zip archive: {exc}") from exc
    try:
        infos = z.infolist()
    except Exception as exc:
        z.close()
        raise ArchiveError(f"invalid zip archive: {exc}") from exc
    if len(infos) > limits.files + 1:
        z.close()
        raise ArchiveError("file count limit exceeded")
    seen: dict[str, zipfile.ZipInfo] = {}
    file_infos: dict[str, zipfile.ZipInfo] = {}
    dir_infos: list[str] = []
    total = 0
    file_paths: list[str] = []
    for i in infos:
        name = i.filename
        is_dir = i.is_dir() or name.endswith("/")
        if not _safe_name(name, limits):
            z.close()
            raise ArchiveError("unsafe archive path")
        key = _norm_key(name.rstrip("/") if is_dir else name)
        if key in seen:
            z.close()
            raise ArchiveError("duplicate or colliding archive entry")
        seen[key] = i
        if getattr(i, "flag_bits", 0) & 0x1:
            z.close()
            raise ArchiveError("encrypted archive entry")
        if getattr(i, "compress_type", 0) not in ALLOWED_METHODS:
            z.close()
            raise ArchiveError("unsupported compression method")
        mode = (getattr(i, "external_attr", 0) >> 16) & 0o170000
        if mode and mode not in (stat.S_IFREG, stat.S_IFDIR):
            z.close()
            raise ArchiveError("special or symlink archive entry")
        if i.file_size < 0 or i.compress_size < 0:
            z.close()
            raise ArchiveError("invalid archive entry size")
        if is_dir:
            if mode == stat.S_IFREG:
                z.close()
                raise ArchiveError("inconsistent directory entry")
            dir_infos.append(name)
            continue
        if mode == stat.S_IFDIR:
            z.close()
            raise ArchiveError("inconsistent file entry")
        total += i.file_size
        if i.file_size > limits.per_file or total > limits.total:
            z.close()
            raise ArchiveError("archive size limit exceeded")
        if i.file_size and i.compress_size == 0:
            z.close()
            raise ArchiveError("invalid compression ratio")
        if i.compress_size and (i.file_size / i.compress_size) > limits.ratio:
            z.close()
            raise ArchiveError("compression ratio limit exceeded")
        file_infos[name] = i
        file_paths.append(name)
    # Prefix conflicts among files.
    fkeys = {_norm_key(p) for p in file_paths}
    for p in file_paths:
        parts = _norm_key(p).split("/")
        for k in range(1, len(parts)):
            if "/".join(parts[:k]) in fkeys:
                z.close()
                raise ArchiveError("file/directory prefix conflict")
    # A directory entry must not also appear as a file.
    for d in dir_infos:
        if _norm_key(d.rstrip("/")) in fkeys:
            z.close()
            raise ArchiveError("duplicate directory/file entry")
    return z, infos, file_infos


def _read_manifest_bytes(z: zipfile.ZipFile, info: zipfile.ZipInfo, limits: Limits) -> bytes:
    if info.file_size > min(limits.manifest_bytes, limits.per_file):
        raise ManifestError("manifest too large")
    try:
        with z.open(info) as f:
            data = f.read(min(limits.manifest_bytes, limits.per_file) + 1)
    except (zipfile.BadZipFile, OSError, RuntimeError) as exc:
        raise ArchiveError(f"cannot read manifest: {exc}") from exc
    if len(data) > min(limits.manifest_bytes, limits.per_file):
        raise ManifestError("manifest too large")
    if len(data) != info.file_size:
        raise ArchiveError("manifest size mismatch")
    return data


def inspect_archive(archive: str | os.PathLike, limits: Limits | None = None) -> ManifestInfo:
    """Validate archive structure and manifest without extracting or writing."""
    limits = limits or Limits()
    z, infos, file_infos = _open_zip_checked(archive, limits)
    try:
        if MANIFEST not in file_infos:
            raise ManifestError("manifest missing")
        mbytes = _read_manifest_bytes(z, file_infos[MANIFEST], limits)
        try:
            raw = json.loads(mbytes.decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError) as exc:
            raise ManifestError("invalid manifest JSON") from exc
        tid, files, titles = validate_manifest_dict(raw, limits)
        declared = {f.path: f for f in files}
        actual = {p: i for p, i in file_infos.items() if p != MANIFEST}
        if set(declared) != set(actual):
            raise ManifestError("manifest inventory mismatch")
        for p, f in declared.items():
            if actual[p].file_size != f.size:
                raise ArchiveError("archive entry size does not match manifest")
        return ManifestInfo(PROTOCOL_VERSION, tid, files, titles, raw,
                            hashlib.sha256(mbytes).hexdigest(), str(archive))
    finally:
        z.close()


# ---------------------------------------------------------------------------
# Manifest/archive generation for senders
# ---------------------------------------------------------------------------

def build_manifest(
    files: list[dict],
    *,
    transfer_id: str | None = None,
    titles: list[dict] | None = None,
    game: dict | None = None,
    profile: dict | None = None,
    sender: dict | None = None,
    created_at: str | None = None,
) -> dict:
    tid = transfer_id or uuid.uuid4().hex
    manifest: dict[str, Any] = {
        "protocol_version": PROTOCOL_VERSION,
        "transfer_id": tid,
        "created_at": created_at or datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "files": files,
    }
    if titles is not None:
        manifest["titles"] = titles
    if game is not None:
        manifest["game"] = game
    if profile is not None:
        manifest["profile"] = profile
    if sender is not None:
        manifest["sender"] = sender
    validate_manifest_dict(manifest, Limits())
    return manifest


def build_archive_from_tree(
    archive_path: str | os.PathLike,
    staged_root: str | os.PathLike,
    titles: list[dict] | None = None,
    *,
    archive_prefix: str = "temp",
    transfer_id: str | None = None,
    sender: dict | None = None,
    profile: dict | None = None,
    compression: int = zipfile.ZIP_DEFLATED,
) -> ManifestInfo:
    """Create a manifest-bearing ZIP from a staged tree and self-validate it.

    ``staged_root`` contains ``<TID>/...`` files. Archive paths are
    ``<archive_prefix>/<TID>/...`` matching the legacy NX-Save-Sync layout.
    ``titles`` entries must contain ``title_id`` and may contain ``game`` and
    ``profile``; unavailable metadata is omitted rather than invented.
    """
    root = Path(staged_root)
    if not root.is_dir() or _is_link(root):
        raise ArchiveError("staged root is not a directory")
    files_payload: list[dict] = []
    paths: list[tuple[str, Path]] = []
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames.sort()
        filenames.sort()
        for fn in filenames:
            fp = Path(dirpath) / fn
            if _is_link(fp) or not fp.is_file():
                raise ArchiveError("staged tree contains link or non-regular file")
            rel = fp.relative_to(root).as_posix()
            arc = f"{archive_prefix}/{rel}" if archive_prefix else rel
            if not _safe_name(arc):
                raise ArchiveError("staged path cannot be represented safely")
            size, digest = _sha256_file(fp)
            files_payload.append({"path": arc, "size": size, "sha256": digest})
            paths.append((arc, fp))
    if titles is not None:
        norm_titles = []
        for t in titles:
            if not isinstance(t, dict) or "title_id" not in t:
                raise ArchiveError("title metadata requires title_id")
            title_id = t["title_id"]
            entry: dict[str, Any] = {
                "title_id": title_id,
                "root": t.get("root", f"{archive_prefix}/{title_id}" if archive_prefix else title_id),
            }
            game = t.get("game")
            if game is None:
                game = {"title_id": title_id}
                if t.get("name"):
                    game["name"] = t["name"]
            entry["game"] = game
            if t.get("profile") is not None:
                entry["profile"] = t["profile"]
            norm_titles.append(entry)
        titles = norm_titles
    manifest = build_manifest(
        files_payload,
        transfer_id=transfer_id,
        titles=titles,
        sender=sender,
        profile=profile,
    )
    manifest_bytes = json.dumps(manifest, indent=2, sort_keys=True).encode("utf-8")
    out = Path(archive_path)
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_name(out.name + ".tmp")
    with zipfile.ZipFile(tmp, "w", compression=compression) as zf:
        zf.writestr(MANIFEST, manifest_bytes)
        for arc, fp in paths:
            zf.write(fp, arc)
    os.replace(tmp, out)
    # Self-validate before returning/serving.
    return inspect_archive(out)


# ---------------------------------------------------------------------------
# Transaction execution and recovery
# ---------------------------------------------------------------------------

_DEST_LOCKS: dict[str, threading.Lock] = {}
_DEST_LOCKS_GUARD = threading.Lock()


def _dest_lock(dest: Path) -> threading.Lock:
    key = os.path.normcase(os.path.abspath(str(dest)))
    with _DEST_LOCKS_GUARD:
        return _DEST_LOCKS.setdefault(key, threading.Lock())


def _validate_destination(destination: str | os.PathLike) -> tuple[Path, bool]:
    dest = Path(os.path.abspath(str(destination)))
    parent = dest.parent
    if not parent.exists() or not parent.is_dir() or _is_link(parent):
        raise TransactionError(f"destination parent is not a directory: {parent}")
    if os.path.lexists(dest):
        if _is_link(dest):
            raise TransactionError("destination is a link/reparse point")
        if not dest.is_dir():
            raise TransactionError("destination is not a directory")
        return dest, True
    return dest, False


def _verify_tree(root: Path, files: list[dict], *, check_hash: bool = True) -> bool:
    if not os.path.lexists(root) or _is_link(root) or not root.is_dir():
        return False
    expected = {_norm_key(f["path"]): f for f in files}
    seen: set[str] = set()
    for dirpath, dirnames, filenames in os.walk(root):
        for d in list(dirnames):
            dp = Path(dirpath) / d
            if _is_link(dp):
                return False
        for fn in filenames:
            fp = Path(dirpath) / fn
            if _is_link(fp) or not fp.is_file():
                return False
            rel = fp.relative_to(root).as_posix()
            key = _norm_key(rel)
            if key not in expected or key in seen:
                return False
            seen.add(key)
            entry = expected[key]
            if entry["path"] != rel:
                return False
            try:
                st = fp.stat()
            except OSError:
                return False
            if st.st_size != entry["size"]:
                return False
            if check_hash:
                n, h = _sha256_file(fp)
                if n != entry["size"] or h != entry["sha256"]:
                    return False
    return seen == set(expected)


def _write_journal(journal_path: Path, journal: dict, state: str | None = None) -> None:
    if state is not None:
        journal["state"] = state
    journal["updated_at"] = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    _atomic_write_json(journal_path, journal)


def _prune_empty_parents(path: Path, stop: Path) -> None:
    cur = path.parent
    while True:
        try:
            if cur == stop or cur == cur.parent:
                break
            cur.rmdir()
        except OSError:
            break
        cur = cur.parent


def _cleanup_stage(stage: Path, allow_root: Path) -> None:
    try:
        if os.path.lexists(stage):
            _remove_tree(stage, allow_root=allow_root)
    except OSError:
        pass


def _rollback_in_process(journal: dict, journal_path: Path, placements: list[dict],
                         state_root: Path) -> None:
    errors: list[str] = []
    for i, p in enumerate(placements):
        dest = Path(p["destination"])
        stage = Path(p["stage"])
        backup = Path(p["backup"])
        failed = backup.with_name(backup.name[:-len(".backup")] + ".failed") \
            if backup.name.endswith(".backup") else backup.with_name(backup.name + ".failed")
        try:
            if os.path.lexists(backup):
                if os.path.lexists(dest):
                    if os.path.lexists(failed):
                        _remove_tree(failed, allow_root=dest.parent)
                    os.replace(dest, failed)
                    _fsync_dir(dest.parent)
                os.replace(backup, dest)
                _fsync_dir(dest.parent)
                if os.path.lexists(failed):
                    _remove_tree(failed, allow_root=dest.parent)
            elif not p.get("had_destination", False):
                if os.path.lexists(dest) and p.get("_swapped"):
                    if os.path.lexists(failed):
                        _remove_tree(failed, allow_root=dest.parent)
                    os.replace(dest, failed)
                    _fsync_dir(dest.parent)
                    _remove_tree(failed, allow_root=dest.parent)
            # If had_destination and no backup exists, dest is the untouched original.
            if os.path.lexists(stage):
                _remove_tree(stage, allow_root=dest.parent)
        except Exception as exc:  # keep backup/journal for recovery
            errors.append(f"placement {i}: {exc}")
    if errors:
        journal["error"] = "rollback failed: " + "; ".join(errors)
        try:
            _write_journal(journal_path, journal, "rollback_failed")
        except Exception:
            pass
        raise TransactionError("rollback failed; backup preserved for recovery: " + "; ".join(errors))
    try:
        _write_journal(journal_path, journal, "rolled_back")
    except Exception as exc:
        raise TransactionError(f"could not record rollback: {exc}") from exc
    try:
        journal_path.unlink(missing_ok=True)
        _fsync_dir(state_root)
    except OSError:
        pass


def _execute_transfer(
    archive: str | os.PathLike,
    manifest: ManifestInfo,
    plans: list[dict],
    *,
    state_root: str | os.PathLike,
    limits: Limits,
    fault: Callable | None,
) -> str:
    tx = uuid.uuid4().hex
    root = _ensure_state_dir(Path(state_root))
    journal_path = root / f"{tx}.json"

    # Validate and prepare destinations (still no writes to any destination).
    placements: list[dict] = []
    seen_dest: set[str] = set()
    for i, plan in enumerate(plans):
        dest, had = _validate_destination(plan["destination"])
        key = os.path.normcase(str(dest))
        if key in seen_dest:
            raise TransactionError("duplicate destination in one transaction")
        seen_dest.add(key)
        dest_state_dir = _ensure_state_dir(dest.parent / ".savebridge")
        stage = dest_state_dir / f"{tx}.{i}.stage"
        backup = dest_state_dir / f"{tx}.{i}.backup"
        if os.path.lexists(stage) or os.path.lexists(backup):
            raise TransactionError("transaction path already exists")
        placements.append({
            "destination": str(dest),
            "stage": str(stage),
            "backup": str(backup),
            "had_destination": had,
            "title_id": plan.get("title_id"),
            "files": [dict(path=f.path, size=f.size, sha256=f.sha256)
                      for f in plan["files"]],
            "metadata": list(plan.get("metadata", [])),
        })

    # Map manifest files to extraction targets/modes before creating a journal.
    extract_map: dict[str, tuple[int, str, bool]] = {}
    for idx, plan in enumerate(plans):
        for arc, rel, is_meta in plan["file_map"]:
            if arc in extract_map:
                raise ArchiveError("file assigned to more than one destination")
            extract_map[arc] = (idx, rel, is_meta)
    planned_paths = {f.path for f in manifest.files}
    if set(extract_map) != planned_paths:
        raise ArchiveError("manifest file has no destination plan")

    now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    journal: dict[str, Any] = {
        "schema": JOURNAL_SCHEMA,
        "id": tx,
        "created_at": now,
        "updated_at": now,
        "state": "planned",
        "protocol_version": manifest.protocol_version,
        "transfer_id": manifest.transfer_id,
        "manifest_sha256": manifest.manifest_sha256,
        "placements": placements,
        "error": None,
    }
    _write_journal(journal_path, journal, "planned")

    locks: list[threading.Lock] = []
    try:
        for p in placements:
            locks.append(_dest_lock(Path(p["destination"])))
        for lock in sorted(locks, key=id):
            lock.acquire()

        # Create staging roots.
        _write_journal(journal_path, journal, "receiving")
        for p in placements:
            stage = Path(p["stage"])
            stage.mkdir(parents=False, exist_ok=False)
        _fault(fault, "before_extract")

        z, _infos, file_infos = _open_zip_checked(archive, limits)
        try:
            for f in sorted(manifest.files, key=lambda x: x.path):
                if f.path not in extract_map:
                    raise ArchiveError("manifest file has no destination plan")
                idx, rel, _is_meta = extract_map[f.path]
                target = Path(placements[idx]["stage"]).joinpath(*rel.split("/"))
                target.parent.mkdir(parents=True, exist_ok=True)
                if target.exists() or _is_link(target):
                    raise ArchiveError("duplicate staging target")
                digest = hashlib.sha256()
                count = 0
                flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL
                if hasattr(os, "O_BINARY"):
                    flags |= os.O_BINARY
                try:
                    fd = os.open(str(target), flags, 0o600)
                    with os.fdopen(fd, "wb") as dst, z.open(file_infos[f.path]) as src:
                        while True:
                            b = src.read(CHUNK)
                            if not b:
                                break
                            count += len(b)
                            if count > f.size:
                                raise ArchiveError("file size mismatch")
                            digest.update(b)
                            dst.write(b)
                        dst.flush()
                        os.fsync(dst.fileno())
                except (zipfile.BadZipFile, RuntimeError, EOFError) as exc:
                    raise ArchiveError(f"corrupted archive entry: {exc}") from exc
                if count != f.size or digest.hexdigest() != f.sha256:
                    raise ArchiveError("file hash mismatch")
                _fault(fault, "after_stage_file", f.path)
        finally:
            z.close()

        # Remove legacy Title_Name metadata from staged payload before verification.
        for idx, p in enumerate(placements):
            stage = Path(p["stage"])
            for rel in p.get("metadata", []):
                mp = stage.joinpath(*rel.split("/"))
                if os.path.lexists(mp):
                    if _is_link(mp) or not mp.is_file():
                        raise ArchiveError("invalid metadata entry")
                    mp.unlink()
                    _prune_empty_parents(mp, stage)

        _write_journal(journal_path, journal, "staged")
        for p in placements:
            stage = Path(p["stage"])
            if not _verify_tree(stage, p["files"], check_hash=True):
                raise TransactionError("staged content verification failed")
        _write_journal(journal_path, journal, "verified")
        _fault(fault, "after_verify")

        # Move existing destinations to backups (atomic same-directory rename).
        for p in placements:
            dest = Path(p["destination"])
            backup = Path(p["backup"])
            if p["had_destination"]:
                if not os.path.lexists(dest) or _is_link(dest) or not dest.is_dir():
                    raise TransactionError("destination changed during transfer")
                if os.path.lexists(backup):
                    raise TransactionError("backup path already exists")
                os.replace(dest, backup)
                _fsync_dir(dest.parent)
        _write_journal(journal_path, journal, "preimage_saved")
        _fault(fault, "after_preimage")

        _write_journal(journal_path, journal, "committing")
        _fault(fault, "before_commit")
        for i, p in enumerate(placements):
            stage = Path(p["stage"])
            dest = Path(p["destination"])
            if not os.path.lexists(stage) or _is_link(stage):
                raise TransactionError("staging directory missing at commit")
            if os.path.lexists(dest):
                raise TransactionError("destination appeared before commit")
            os.replace(stage, dest)
            _fsync_dir(dest.parent)
            p["_swapped"] = True
            _fault(fault, "after_swap", str(i))

        # Verify every committed destination against the manifest inventory.
        for p in placements:
            if not _verify_tree(Path(p["destination"]), p["files"], check_hash=True):
                raise TransactionError("committed destination verification failed")
        _fault(fault, "before_commit_record")

        journal["commit_verified"] = True
        _write_journal(journal_path, journal, "committed")
        _fault(fault, "after_commit_record")

        # Backup deletion is allowed only after durable commit proof was written
        # and the destination was verified against the manifest inventory.
        cleanup_errors: list[str] = []
        for p in placements:
            backup = Path(p["backup"])
            try:
                if os.path.lexists(backup):
                    _remove_tree(backup, allow_root=Path(p["destination"]).parent)
            except Exception as exc:
                cleanup_errors.append(str(exc))
        if cleanup_errors:
            journal["error"] = "backup cleanup pending: " + "; ".join(cleanup_errors)
            _write_journal(journal_path, journal, "committed")
        else:
            journal_path.unlink(missing_ok=True)
            _fsync_dir(root)
        return tx
    except Exception as exc:
        # Roll back any preimage/commit changes; preserve backup if rollback fails.
        try:
            _rollback_in_process(journal, journal_path, placements, root)
        except TransactionError:
            raise
        except Exception as rb_exc:
            raise TransactionError(f"transfer failed and rollback failed: {rb_exc}") from exc
        if isinstance(exc, TransferError):
            raise
        if isinstance(exc, OSError):
            raise TransactionError(f"filesystem operation failed: {exc}") from exc
        raise TransactionError(f"transfer failed: {exc}") from exc
    finally:
        for lock in locks:
            try:
                lock.release()
            except RuntimeError:
                pass


def receive(
    archive: str | os.PathLike,
    destination: str | os.PathLike,
    limits: Limits | None = None,
    fault: Callable | None = None,
    *,
    state_root: str | os.PathLike | None = None,
) -> str:
    """Safely receive a flat manifest archive into one destination directory."""
    limits = limits or Limits()
    manifest = inspect_archive(archive, limits)
    if manifest.titles:
        raise ManifestError("multi-title manifest requires receive_titles()")
    plan = {
        "destination": Path(destination),
        "title_id": None,
        "files": list(manifest.files),
        "metadata": [],
        "file_map": [(f.path, f.path, False) for f in manifest.files],
    }
    if state_root is None:
        d = Path(os.path.abspath(str(destination)))
        state_root = d.parent / ".savebridge"
    return _execute_transfer(archive, manifest, [plan], state_root=state_root,
                             limits=limits, fault=fault)


def _lookup_mapping(mappings: dict, title_id: str):
    if title_id in mappings:
        return mappings[title_id]
    for k, v in mappings.items():
        if isinstance(k, str) and k.casefold() == title_id.casefold():
            return v
    return None


def receive_titles(
    archive: str | os.PathLike,
    mappings: dict,
    limits: Limits | None = None,
    fault: Callable | None = None,
    *,
    state_root: str | os.PathLike,
) -> str:
    """Safely receive a multi-title archive into per-title destination dirs.

    ``mappings`` maps title IDs (16 hex chars) to destination directories. The
    whole archive is validated before any destination is modified; all title
    replacements are committed and rolled back as one journaled transaction.
    """
    limits = limits or Limits()
    manifest = inspect_archive(archive, limits)
    if not manifest.titles:
        raise ManifestError("manifest has no title groups")
    plans: list[dict] = []
    for t in manifest.titles:
        dest = _lookup_mapping(mappings, t.title_id)
        if dest is None or str(dest) == "":
            raise ManifestError(f"missing destination mapping for title {t.title_id}")
        files: list[FileEntry] = []
        metadata: list[str] = []
        file_map: list[tuple[str, str, bool]] = []
        prefix_key = _norm_key(t.root) + "/"
        for f in manifest.files:
            if not _norm_key(f.path).startswith(prefix_key):
                continue
            rel = f.path.split("/", t.root.count("/") + 1)[-1]
            is_meta = _norm_key(rel).startswith("title_name/")
            file_map.append((f.path, rel, is_meta))
            if is_meta:
                metadata.append(rel)
            else:
                files.append(FileEntry(rel, f.size, f.sha256))
        plans.append({
            "destination": Path(dest),
            "title_id": t.title_id,
            "files": files,
            "metadata": metadata,
            "file_map": file_map,
        })
    return _execute_transfer(archive, manifest, plans, state_root=state_root,
                             limits=limits, fault=fault)


# ---------------------------------------------------------------------------
# Recovery
# ---------------------------------------------------------------------------

def _valid_inventory(items: Any) -> bool:
    if not isinstance(items, list):
        return False
    seen: set[str] = set()
    for f in items:
        if not isinstance(f, dict):
            return False
        p, sz, h = f.get("path"), f.get("size"), f.get("sha256")
        if not isinstance(p, str) or not _safe_name(p) or p.endswith("/"):
            return False
        if type(sz) is not int or sz < 0:
            return False
        if not isinstance(h, str) or not SHA256_RE.fullmatch(h):
            return False
        k = _norm_key(p)
        if k in seen:
            return False
        seen.add(k)
    return True


def _validate_journal(raw: Any, journal_path: Path) -> tuple[dict | None, str]:
    if not isinstance(raw, dict) or raw.get("schema") != JOURNAL_SCHEMA:
        return None, "unsupported journal schema"
    tx = raw.get("id")
    if not isinstance(tx, str) or not TX_RE.fullmatch(tx) or journal_path.name != f"{tx}.json":
        return None, "journal id/filename mismatch"
    state = raw.get("state")
    states = {"planned", "receiving", "staged", "verified", "preimage_saved",
              "committing", "committed", "rolled_back", "failed", "rollback_failed"}
    if state not in states:
        return None, "unknown journal state"
    placements = raw.get("placements")
    if not isinstance(placements, list) or not placements:
        return None, "missing placements"
    for i, p in enumerate(placements):
        if not isinstance(p, dict):
            return None, "invalid placement"
        dest, stage, backup = p.get("destination"), p.get("stage"), p.get("backup")
        if not all(isinstance(x, str) and Path(x).is_absolute() for x in (dest, stage, backup)):
            return None, "non-absolute placement path"
        stage_p, backup_p = Path(stage), Path(backup)
        if stage_p.name != f"{tx}.{i}.stage" or backup_p.name != f"{tx}.{i}.backup":
            return None, "placement path does not match transaction id"
        if stage_p.parent.name != ".savebridge" or backup_p.parent.name != ".savebridge":
            return None, "placement path outside transaction state directory"
        if type(p.get("had_destination")) is not bool:
            return None, "invalid had_destination"
        if not _valid_inventory(p.get("files")):
            return None, "invalid placement inventory"
    return raw, ""


def _journal_failed_path(p: dict) -> Path:
    backup = Path(p["backup"])
    base = backup.name[:-len(".backup")] if backup.name.endswith(".backup") else backup.name
    return backup.with_name(base + ".failed")


def _cleanup_backups(placements: list[dict]) -> list[str]:
    errors: list[str] = []
    for p in placements:
        backup = Path(p["backup"])
        try:
            if os.path.lexists(backup):
                _remove_tree(backup, allow_root=Path(p["destination"]).parent)
        except Exception as exc:
            errors.append(f"{backup}: {exc}")
    return errors


def _remove_stages_and_failed(tx: str, placements: list[dict]) -> list[str]:
    errors: list[str] = []
    for p in placements:
        allowed = Path(p["destination"]).parent
        for path in (Path(p["stage"]), _journal_failed_path(p)):
            try:
                if os.path.lexists(path):
                    _remove_tree(path, allow_root=allowed)
            except Exception as exc:
                errors.append(f"{path}: {exc}")
    return errors


def _recover_journal(state_root: Path, journal_path: Path) -> RecoveryResult:
    tx = journal_path.stem
    try:
        raw = json.loads(journal_path.read_text(encoding="utf-8"))
    except Exception as exc:
        return RecoveryResult(tx, "manual", f"unreadable journal: {exc}", False)
    journal, problem = _validate_journal(raw, journal_path)
    if journal is None:
        return RecoveryResult(tx, "manual", problem, False)
    placements = journal["placements"]
    state = journal["state"]

    def all_committed_proven() -> bool:
        for p in placements:
            stage = Path(p["stage"])
            dest = Path(p["destination"])
            if os.path.lexists(stage):
                return False
            if not _verify_tree(dest, p["files"], check_hash=True):
                return False
        return True

    def rollback_all() -> tuple[bool, str]:
        problems: list[str] = []
        for i, p in enumerate(placements):
            dest = Path(p["destination"])
            stage = Path(p["stage"])
            backup = Path(p["backup"])
            failed = _journal_failed_path(p)
            try:
                if os.path.lexists(backup):
                    if os.path.lexists(dest):
                        if _is_link(dest) or not dest.is_dir():
                            problems.append(f"placement {i}: destination is not a directory")
                            continue
                        if os.path.lexists(failed):
                            _remove_tree(failed, allow_root=dest.parent)
                        os.replace(dest, failed)
                        _fsync_dir(dest.parent)
                    os.replace(backup, dest)
                    _fsync_dir(dest.parent)
                    if os.path.lexists(failed):
                        _remove_tree(failed, allow_root=dest.parent)
                elif p["had_destination"]:
                    if not os.path.lexists(dest):
                        problems.append(f"placement {i}: destination and backup both missing")
                        continue
                    # dest is the untouched original (preimage move never happened
                    # or was already restored).
                else:
                    if os.path.lexists(dest):
                        if os.path.lexists(stage):
                            problems.append(f"placement {i}: unexpected destination while stage exists")
                            continue
                        # Original destination did not exist; stage was swapped in.
                        if os.path.lexists(failed):
                            _remove_tree(failed, allow_root=dest.parent)
                        os.replace(dest, failed)
                        _fsync_dir(dest.parent)
                        _remove_tree(failed, allow_root=dest.parent)
                if os.path.lexists(stage):
                    _remove_tree(stage, allow_root=dest.parent)
            except Exception as exc:
                problems.append(f"placement {i}: {exc}")
        if problems:
            return False, "; ".join(problems)
        return True, ""

    if state in ("committed", "committing", "preimage_saved") and all_committed_proven():
        # Destination hashes prove the commit; only now may backups be removed.
        errors = _cleanup_backups(placements)
        errors += _remove_stages_and_failed(tx, placements)
        if errors:
            journal["error"] = "cleanup pending: " + "; ".join(errors)
            try:
                _write_journal(journal_path, journal, "committed")
            except Exception:
                pass
            return RecoveryResult(tx, "cleanup_pending", journal["error"], False)
        try:
            journal_path.unlink(missing_ok=True)
            _fsync_dir(state_root)
        except OSError as exc:
            return RecoveryResult(tx, "cleanup_pending", str(exc), False)
        return RecoveryResult(tx, "completed_or_confirmed_commit",
                              "destination verified; temporary data cleaned", True)

    if state == "committed":
        # The journal claims committed but the destination cannot be proven to
        # match the manifest. Never delete the backup in this case.
        return RecoveryResult(
            tx, "manual",
            "committed destination verification failed; backup preserved", False)

    if state in ("planned", "receiving", "staged", "verified", "preimage_saved",
                 "committing"):
        ok, detail = rollback_all()
        if not ok:
            journal["error"] = "recovery rollback failed: " + detail
            try:
                _write_journal(journal_path, journal, "rollback_failed")
            except Exception:
                pass
            return RecoveryResult(tx, "manual", journal["error"], False)
        try:
            _write_journal(journal_path, journal, "rolled_back")
            journal_path.unlink(missing_ok=True)
            _fsync_dir(state_root)
        except OSError as exc:
            return RecoveryResult(tx, "rollback_pending", str(exc), False)
        action = "cleaned_incomplete" if state in ("planned", "receiving", "staged", "verified") else "rolled_back"
        return RecoveryResult(tx, action, "original destination preserved/restored", True)

    if state in ("rolled_back", "failed", "rollback_failed"):
        if any(os.path.lexists(Path(p["backup"])) for p in placements):
            return RecoveryResult(tx, "manual", "unexpected backup present; preserved", False)
        errors = _remove_stages_and_failed(tx, placements)
        if errors:
            return RecoveryResult(tx, "cleanup_pending", "; ".join(errors), False)
        try:
            journal_path.unlink(missing_ok=True)
            _fsync_dir(state_root)
        except OSError as exc:
            return RecoveryResult(tx, "cleanup_pending", str(exc), False)
        return RecoveryResult(tx, "cleaned", "temporary data cleaned", True)

    return RecoveryResult(tx, "manual", "unhandled journal state", False)


def recover_transactions(state_root: str | os.PathLike) -> list[RecoveryResult]:
    """Recover incomplete transactions and clean abandoned staging data.

    Idempotent: completed/unneeded journals are removed and a second run is a
    no-op. Backups are never deleted unless destination hashes prove commit.
    """
    root = Path(state_root)
    if not os.path.lexists(root):
        return []
    if _is_link(root) or not root.is_dir():
        raise RecoveryError("invalid state root")
    results: list[RecoveryResult] = []
    journals: set[str] = set()
    for entry in sorted(root.iterdir(), key=lambda p: p.name):
        name = entry.name
        if name.endswith(".json") and TX_RE.fullmatch(name[:-5]):
            journals.add(entry.stem)
            results.append(_recover_journal(root, entry))
    # Orphan temporary data without a journal.
    for entry in sorted(root.iterdir(), key=lambda p: p.name):
        name = entry.name
        m = re.fullmatch(r"([0-9a-f]{32})\.(?:\d+\.)?stage", name)
        if m and m.group(1) not in journals:
            try:
                _remove_tree(entry, allow_root=root)
                results.append(RecoveryResult(m.group(1), "removed_orphan_stage", name, True))
            except Exception as exc:
                results.append(RecoveryResult(m.group(1), "cleanup_pending", f"{name}: {exc}", False))
            continue
        if re.fullmatch(r"[0-9a-f]{32}\.\d+\.failed", name) and not (root / f"{name.split('.')[0]}.json").exists():
            try:
                _remove_tree(entry, allow_root=root)
                results.append(RecoveryResult(name.split(".")[0], "removed_orphan_failed", name, True))
            except Exception as exc:
                results.append(RecoveryResult(name.split(".")[0], "cleanup_pending", f"{name}: {exc}", False))
            continue
        if name.endswith(".tmp") and re.fullmatch(r"[0-9a-f]{32}\.json\.tmp", name):
            try:
                entry.unlink()
                results.append(RecoveryResult(name[:-9], "removed_orphan_tmp", name, True))
            except OSError as exc:
                results.append(RecoveryResult(name[:-9], "cleanup_pending", f"{name}: {exc}", False))
            continue
        m = re.fullmatch(r"([0-9a-f]{32}\.\d+\.backup|[0-9a-f]{32}\.backup)", name)
        if m:
            results.append(RecoveryResult(name.split(".")[0], "orphan_backup_preserved",
                                          f"backup without journal preserved: {name}", False))
    return results


# Compatibility alias for callers that just want "recover".
def recover(state_root: str | os.PathLike) -> list[RecoveryResult]:
    return recover_transactions(state_root)

