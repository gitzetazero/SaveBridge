"""Non-UI transfer core used by the desktop receiver and sender.

The UI in ``desktop/main.py`` calls these functions directly; automated tests
exercise this same code path over a real TCP socket.
"""
from __future__ import annotations

import os
import socket
import sys
import tempfile
from pathlib import Path
from typing import Callable

_ROOT = str(Path(__file__).resolve().parent.parent)
if _ROOT not in sys.path:
    sys.path.insert(0, _ROOT)

import transfer_engine as engine
from transfer_engine import (  # re-exported for the UI
    ArchiveError,
    Limits,
    ManifestError,
    TransactionError,
    TransferError,
    build_archive_from_tree,
    inspect_archive,
    recover_transactions,
)

MAX_HEADER_BYTES = 64 * 1024


class ReceiverError(TransferError):
    pass


class MissingMappingError(ReceiverError):
    pass


def _send_shutdown(host: str, port: int, timeout: float = 2.0) -> None:
    """Preserve the legacy sender shutdown behavior; failure is non-fatal."""
    try:
        with socket.create_connection((host, port), timeout=timeout) as s:
            s.settimeout(timeout)
            s.sendall(b"SHUTDOWN")
            try:
                s.recv(128)
            except OSError:
                pass
    except OSError:
        pass


def download_archive(
    host: str,
    port: int,
    archive_path: str | Path,
    *,
    timeout: float = 30.0,
    max_bytes: int | None = None,
    progress: Callable[[int, int], None] | None = None,
) -> Path:
    """Download ``temp.zip`` using the existing HTTP-like protocol safely.

    Requires HTTP 200 and a bounded Content-Length; rejects truncated or
    oversized responses and removes partial downloads.
    """
    if not host or not str(host).strip():
        raise ReceiverError("switch host is not configured")
    out = Path(archive_path)
    out.parent.mkdir(parents=True, exist_ok=True)
    partial = out.with_name(out.name + ".partial")
    sock = None
    completed = False
    try:
        sock = socket.create_connection((str(host), int(port)), timeout=timeout)
        sock.settimeout(timeout)
        try:
            sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        except OSError:
            pass
        request = f"GET / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
        sock.sendall(request.encode("ascii", errors="strict"))
        header = b""
        while b"\r\n\r\n" not in header:
            chunk = sock.recv(64 * 1024)
            if not chunk:
                raise ReceiverError("connection closed before HTTP headers")
            header += chunk
            if len(header) > MAX_HEADER_BYTES:
                raise ReceiverError("HTTP headers too large")
        head, rest = header.split(b"\r\n\r\n", 1)
        lines = head.decode("iso-8859-1").split("\r\n")
        status = lines[0].strip() if lines else ""
        parts = status.split()
        if len(parts) < 2 or not parts[0].startswith("HTTP/") or parts[1] != "200":
            raise ReceiverError(f"unexpected HTTP status: {status!r}")
        headers: dict[str, str] = {}
        for line in lines[1:]:
            if ":" in line:
                k, v = line.split(":", 1)
                headers[k.strip().lower()] = v.strip()
        if "content-length" not in headers:
            raise ReceiverError("missing Content-Length")
        try:
            length = int(headers["content-length"])
        except ValueError as exc:
            raise ReceiverError("invalid Content-Length") from exc
        if length < 0:
            raise ReceiverError("invalid Content-Length")
        if max_bytes is not None and length > max_bytes:
            raise ReceiverError("archive exceeds configured size limit")
        if len(rest) > length:
            raise ReceiverError("response body exceeds Content-Length")
        total = 0
        with open(partial, "wb") as f:
            if rest:
                f.write(rest)
                total += len(rest)
                if progress:
                    progress(total, length)
            while total < length:
                data = sock.recv(min(1024 * 1024, length - total))
                if not data:
                    raise ReceiverError("truncated archive download")
                f.write(data)
                total += len(data)
                if progress:
                    progress(total, length)
            f.flush()
            try:
                os.fsync(f.fileno())
            except OSError:
                pass
        if total != length:
            raise ReceiverError("archive size mismatch")
        os.replace(partial, out)
        completed = True
    except ReceiverError:
        raise
    except (OSError, socket.timeout) as exc:
        raise ReceiverError(f"download failed: {exc}") from exc
    finally:
        if sock is not None:
            try:
                sock.close()
            except OSError:
                pass
        if not completed and partial.exists():
            try:
                partial.unlink()
            except OSError:
                pass
    _send_shutdown(str(host), int(port))
    return out


def _desktop_titles(manifest) -> list[dict]:
    out = []
    for t in manifest.titles:
        name = None
        if t.game and isinstance(t.game.get("name"), str):
            name = t.game["name"]
        elif t.game and isinstance(t.game.get("title_id"), str):
            name = t.game["title_id"]
        out.append({
            "title_id": t.title_id,
            "name": name or t.title_id,
            "root": t.root,
            "game": t.game,
            "profile": t.profile,
        })
    return out


def receive_from_host(
    host: str,
    port: int,
    *,
    state_root: str | Path,
    mappings: dict | None = None,
    mapping_resolver: Callable[[dict], str | None] | None = None,
    limits: Limits | None = None,
    timeout: float = 30.0,
    fault: Callable | None = None,
    progress: Callable[[int, int], None] | None = None,
    download_progress: Callable[[int, int], None] | None = None,
    work_dir: str | Path | None = None,
) -> dict:
    """Actual integrated desktop receiving workflow.

    1. Download archive over TCP (bounded, with timeouts).
    2. Validate archive structure and manifest completely.
    3. Resolve per-title destinations (UI callback or supplied mapping).
    4. Validate/stage/verify and commit/rollback via the safe engine.
    No destination data is modified before step 4 has fully validated the input.
    """
    limits = limits or Limits()
    state = Path(state_root)
    state.mkdir(parents=True, exist_ok=True)
    max_bytes = limits.total + limits.manifest_bytes + 8 * 1024 * 1024
    tmp_ctx = None
    if work_dir is None:
        tmp_ctx = tempfile.TemporaryDirectory(prefix="savebridge-")
        wd = Path(tmp_ctx.name)
    else:
        wd = Path(work_dir)
        wd.mkdir(parents=True, exist_ok=True)
    try:
        archive = wd / "incoming.zip"
        download_archive(host, port, archive, timeout=timeout, max_bytes=max_bytes,
                         progress=download_progress or progress)
        manifest = inspect_archive(archive, limits)
        if not manifest.titles:
            raise ManifestError("manifest has no title groups")
        titles = _desktop_titles(manifest)
        resolved: dict[str, str] = {}
        for t in titles:
            tid = t["title_id"]
            dest = None
            if mapping_resolver is not None:
                dest = mapping_resolver(t)
            if dest is None and mappings is not None:
                dest = mappings.get(tid)
                if dest is None:
                    for k, v in mappings.items():
                        if isinstance(k, str) and k.casefold() == tid.casefold():
                            dest = v
                            break
            if not dest:
                raise MissingMappingError(f"no emulator save directory mapped for {tid}")
            resolved[tid] = str(dest)
        tx = engine.receive_titles(archive, resolved, limits=limits, fault=fault,
                                   state_root=state)
        return {"transaction_id": tx, "titles": titles, "manifest": manifest.raw}
    finally:
        if tmp_ctx is not None:
            tmp_ctx.cleanup()


def build_send_archive(
    staged_root: str | Path,
    archive_path: str | Path,
    titles: list[dict],
    *,
    transfer_id: str | None = None,
    compression: int = 8,  # zipfile.ZIP_DEFLATED
    sender: dict | None = None,
):
    """Build and self-validate an outgoing manifest archive for the desktop sender."""
    if sender is None:
        sender = {"application": "NX-Save-Sync desktop"}
    return build_archive_from_tree(
        archive_path,
        staged_root,
        titles,
        archive_prefix="temp",
        transfer_id=transfer_id,
        sender=sender,
        compression=compression,
    )


def recover_desktop_transactions(state_root: str | Path):
    return recover_transactions(state_root)
