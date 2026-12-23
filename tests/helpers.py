import hashlib
import json
import socket
import threading
import time
import warnings
import zipfile
from pathlib import Path

from transfer_engine import MANIFEST, PROTOCOL_VERSION

TITLE_ID = "0100000000000000"


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def manifest_for(entries: dict[str, bytes | bytes], transfer_id: str = "a" * 32,
                 titles: list[dict] | None = None, game: dict | None = None,
                 profile: dict | None = None, extra_files: list[dict] | None = None) -> dict:
    files = []
    for path, data in entries.items():
        if path == MANIFEST or path.endswith("/"):
            continue
        if isinstance(data, tuple):
            data = data[0]
        files.append({"path": path, "size": len(data), "sha256": sha256_bytes(data)})
    if extra_files:
        files.extend(extra_files)
    m = {
        "protocol_version": PROTOCOL_VERSION,
        "transfer_id": transfer_id,
        "files": files,
    }
    if titles is not None:
        m["titles"] = titles
    if game is not None:
        m["game"] = game
    if profile is not None:
        m["profile"] = profile
    return m


def make_zip(path: Path, entries: dict[str, bytes], manifest: dict | bytes | str | None,
             compression: int = zipfile.ZIP_DEFLATED, extra_entries: list[tuple[str, bytes]] | None = None,
             manifest_path: str = MANIFEST, duplicate: bool = False) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", UserWarning)
        with zipfile.ZipFile(path, "w", compression=compression) as zf:
            if manifest is not None:
                raw = manifest if isinstance(manifest, bytes) else (
                    manifest.encode("utf-8") if isinstance(manifest, str)
                    else json.dumps(manifest).encode("utf-8"))
                zf.writestr(manifest_path, raw)
            for name, data in entries.items():
                if name.endswith("/"):
                    zf.writestr(zipfile.ZipInfo(name), b"")
                else:
                    zf.writestr(name, data)
                if duplicate:
                    zf.writestr(name, data)
            for name, data in (extra_entries or []):
                zf.writestr(name, data)
    return path


def make_title_archive(path: Path, *, title_id: str = TITLE_ID,
                       files: dict[str, bytes] | None = None,
                       game_name: str = "Test Game",
                       profile: dict | None = None,
                       include_legacy_metadata: bool = True,
                       transfer_id: str = "b" * 32,
                       compression: int = zipfile.ZIP_DEFLATED) -> Path:
    files = files if files is not None else {"save.dat": b"new-save-data-0123456789"}
    root = f"temp/{title_id}"
    entries: dict[str, bytes] = {}
    for rel, data in files.items():
        entries[f"{root}/{rel}"] = data
    if include_legacy_metadata:
        entries[f"{root}/Title_Name/title.txt"] = game_name.encode("utf-8")
    game = {"title_id": title_id, "name": game_name}
    title = {"title_id": title_id, "root": root, "game": game}
    if profile is not None:
        title["profile"] = profile
    manifest = manifest_for(entries, transfer_id=transfer_id, titles=[title])
    return make_zip(path, entries, manifest, compression=compression)


def seed_destination(dest: Path, files: dict[str, bytes] | None = None) -> None:
    files = files if files is not None else {
        "existing.sav": b"ORIGINAL-SAVE-DATA",
        "nested/old.dat": b"OLD-NESTED",
    }
    dest.mkdir(parents=True, exist_ok=True)
    for rel, data in files.items():
        p = dest / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(data)


def snapshot_tree(root: Path) -> dict[str, bytes]:
    out = {}
    if not root.exists():
        return out
    for p in sorted(root.rglob("*")):
        if p.is_file():
            out[p.relative_to(root).as_posix()] = p.read_bytes()
    return out


class ArchiveHTTPServer:
    """Minimal emulation of the Switch/desktop HTTP-like sender protocol."""

    def __init__(self, payload: bytes, *, declared_length: int | None = None,
                 send_body: bytes | None = None, status: str = "HTTP/1.1 200 OK",
                 connection: str = "close"):
        self.payload = payload
        self.declared_length = len(payload) if declared_length is None else declared_length
        self.send_body = payload if send_body is None else send_body
        self.status = status
        self.connection = connection
        self.stop_event = threading.Event()
        self.ready = threading.Event()
        self.requests = []
        self.socket = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.socket.bind(("127.0.0.1", 0))
        self.port = self.socket.getsockname()[1]
        self.socket.listen(5)
        self.socket.settimeout(0.2)
        self.thread = threading.Thread(target=self._run, daemon=True)

    def __enter__(self):
        self.thread.start()
        return self

    def __exit__(self, *exc):
        self.stop_event.set()
        self.thread.join(timeout=3)
        try:
            self.socket.close()
        except OSError:
            pass

    def _client(self, conn: socket.socket):
        try:
            conn.settimeout(2)
            data = conn.recv(1024)
            if not data:
                return
            self.requests.append(data)
            if b"SHUTDOWN" in data:
                self.stop_event.set()
                try:
                    conn.sendall(b"HTTP/1.1 200 OK\r\n\r\nServer shutting down")
                except OSError:
                    pass
                return
            headers = (
                f"{self.status}\r\n"
                "Content-Type: application/zip\r\n"
                f"Content-Length: {self.declared_length}\r\n"
                f"Connection: {self.connection}\r\n\r\n"
            ).encode()
            conn.sendall(headers)
            conn.sendall(self.send_body)
        except OSError:
            pass
        finally:
            try:
                conn.close()
            except OSError:
                pass

    def _run(self):
        self.ready.set()
        while not self.stop_event.is_set():
            try:
                conn, _ = self.socket.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            threading.Thread(target=self._client, args=(conn,), daemon=True).start()
