import os
import tempfile
import unittest
import zipfile
from pathlib import Path

import transfer_engine as engine
from desktop import transfer_core
from tests.helpers import (
    ArchiveHTTPServer,
    TITLE_ID,
    make_title_archive,
    make_zip,
    manifest_for,
    seed_destination,
    snapshot_tree,
)


class SimulatedCrash(BaseException):
    pass


class DesktopReceiverIntegrationTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.dest = self.root / "emulator_save"
        self.state_root = self.root / "transactions"
        seed_destination(self.dest)
        self.original = snapshot_tree(self.dest)

    def assert_dest_unchanged(self):
        self.assertEqual(snapshot_tree(self.dest), self.original)

    def assert_no_journals_or_stages(self):
        if self.state_root.exists():
            leftovers = [p.name for p in self.state_root.iterdir()
                         if p.name.endswith(".json") or p.name.endswith(".stage")]
            self.assertEqual(leftovers, [])
        sb = self.dest.parent / ".savebridge"
        if sb.exists():
            leftovers = [p.name for p in sb.iterdir()
                         if p.name.endswith(".stage") or p.name.endswith(".backup")]
            self.assertEqual(leftovers, [])

    def receive_bytes(self, payload: bytes, **server_kw):
        with ArchiveHTTPServer(payload, **server_kw) as server:
            return transfer_core.receive_from_host(
                "127.0.0.1", server.port, state_root=self.state_root,
                mappings={TITLE_ID: self.dest},
            )

    def test_valid_transfer_over_real_tcp_replaces_destination(self):
        arc = make_title_archive(
            self.root / "valid.zip",
            files={"save.dat": b"new-save-data", "sub/second.bin": b"second"},
            game_name="Test Game",
            profile={"name": "Profile 1", "slot": 0},
        )
        payload = arc.read_bytes()
        captured = {}

        def resolver(info):
            captured.update(info)
            return str(self.dest)

        with ArchiveHTTPServer(payload) as server:
            result = transfer_core.receive_from_host(
                "127.0.0.1", server.port, state_root=self.state_root,
                mapping_resolver=resolver,
            )
            self.assertTrue(any(b"GET /" in r for r in server.requests))
            self.assertTrue(any(b"SHUTDOWN" in r for r in server.requests))
        self.assertRegex(result["transaction_id"], r"^[0-9a-f]{32}$")
        self.assertEqual(captured["title_id"], TITLE_ID)
        self.assertEqual(captured["name"], "Test Game")
        self.assertEqual(captured["profile"], {"name": "Profile 1", "slot": 0})
        self.assertEqual(snapshot_tree(self.dest), {
            "save.dat": b"new-save-data",
            "sub/second.bin": b"second",
        })
        self.assertNotIn("Title_Name", os.listdir(self.dest))
        self.assert_no_journals_or_stages()

    def test_integrated_rejection_cases_preserve_existing_save(self):
        valid_entries = {f"temp/{TITLE_ID}/save.dat": b"candidate-data"}
        title = {"title_id": TITLE_ID, "root": f"temp/{TITLE_ID}",
                 "game": {"title_id": TITLE_ID, "name": "Test Game"}}
        base_manifest = manifest_for(valid_entries, titles=[title])

        cases = []

        # Corrupted archive.
        cases.append(("corrupt-zip", b"not a zip at all"))

        # Corrupted/truncated valid archive.
        good = make_title_archive(self.root / "good.zip").read_bytes()
        cases.append(("truncated-zip", good[: len(good) // 2]))

        # Missing manifest (legacy NRO archive).
        legacy = make_zip(self.root / "legacy.zip", valid_entries, None)
        cases.append(("missing-manifest", legacy.read_bytes()))

        # Hash mismatch.
        bad_manifest = dict(base_manifest)
        bad_manifest["files"] = [dict(base_manifest["files"][0], sha256="f" * 64)]
        cases.append(("hash-mismatch",
                      make_zip(self.root / "hash.zip", valid_entries, bad_manifest).read_bytes()))

        # Path traversal (in archive and manifest).
        trav_entries = {f"temp/{TITLE_ID}/../../escape.txt": b"escape"}
        trav_manifest = manifest_for(trav_entries, titles=[dict(title)])
        cases.append(("path-traversal",
                      make_zip(self.root / "trav.zip", trav_entries, trav_manifest).read_bytes()))

        # Duplicate archive entry.
        cases.append(("duplicate-entry",
                      make_zip(self.root / "dup.zip", valid_entries,
                               dict(base_manifest), duplicate=True).read_bytes()))

        # ZIP bomb (high compression ratio).
        bomb_entries = {f"temp/{TITLE_ID}/bomb.bin": b"\0" * (2 * 1024 * 1024)}
        bomb_manifest = manifest_for(bomb_entries, titles=[dict(title)])
        cases.append(("zip-bomb",
                      make_zip(self.root / "bomb.zip", bomb_entries, bomb_manifest).read_bytes()))

        for name, payload in cases:
            with self.subTest(case=name):
                with ArchiveHTTPServer(payload) as server:
                    with self.assertRaises(transfer_core.TransferError):
                        transfer_core.receive_from_host(
                            "127.0.0.1", server.port, state_root=self.state_root,
                            mappings={TITLE_ID: self.dest},
                        )
                self.assert_dest_unchanged()
                self.assert_no_journals_or_stages()

        # Incomplete download: declared length longer than sent body.
        arc_bytes = make_title_archive(self.root / "incomplete.zip").read_bytes()
        with self.subTest(case="incomplete-download"):
            with ArchiveHTTPServer(arc_bytes, declared_length=len(arc_bytes) + 500) as server:
                with self.assertRaises(transfer_core.TransferError):
                    transfer_core.receive_from_host(
                        "127.0.0.1", server.port, state_root=self.state_root,
                        mappings={TITLE_ID: self.dest},
                    )
            self.assert_dest_unchanged()
            self.assert_no_journals_or_stages()

        # Oversized Content-Length is rejected before writing body.
        with self.subTest(case="oversized-declared-length"):
            with ArchiveHTTPServer(arc_bytes, declared_length=10 ** 12) as server:
                with self.assertRaises(transfer_core.ReceiverError):
                    transfer_core.receive_from_host(
                        "127.0.0.1", server.port, state_root=self.state_root,
                        mappings={TITLE_ID: self.dest},
                    )
            self.assert_dest_unchanged()
            self.assert_no_journals_or_stages()

    def test_integrated_missing_mapping_preserves_destination(self):
        arc = make_title_archive(self.root / "unmapped.zip")
        with ArchiveHTTPServer(arc.read_bytes()) as server:
            with self.assertRaises(transfer_core.MissingMappingError):
                transfer_core.receive_from_host(
                    "127.0.0.1", server.port, state_root=self.state_root,
                    mappings={},
                )
        self.assert_dest_unchanged()
        self.assert_no_journals_or_stages()

    def test_integrated_failed_staging_and_commit_preserve_or_restore_save(self):
        arc = make_title_archive(
            self.root / "multi.zip",
            files={"a.bin": b"a" * 1000, "b.bin": b"b" * 1000, "c.bin": b"c" * 1000},
        )
        payload = arc.read_bytes()

        def staging_fault(event, detail=""):
            if event == "after_stage_file":
                raise OSError("simulated staging write failure")

        with ArchiveHTTPServer(payload) as server:
            with self.assertRaises(transfer_core.TransferError):
                transfer_core.receive_from_host(
                    "127.0.0.1", server.port, state_root=self.state_root,
                    mappings={TITLE_ID: self.dest}, fault=staging_fault,
                )
        self.assert_dest_unchanged()
        self.assert_no_journals_or_stages()

        def commit_fault(event, detail=""):
            if event == "before_commit":
                raise RuntimeError("simulated commit failure")

        with ArchiveHTTPServer(payload) as server:
            with self.assertRaises(transfer_core.TransferError):
                transfer_core.receive_from_host(
                    "127.0.0.1", server.port, state_root=self.state_root,
                    mappings={TITLE_ID: self.dest}, fault=commit_fault,
                )
        self.assert_dest_unchanged()
        self.assert_no_journals_or_stages()

        def post_swap_fault(event, detail=""):
            if event == "after_swap":
                raise RuntimeError("simulated failure after swap")

        with ArchiveHTTPServer(payload) as server:
            with self.assertRaises(transfer_core.TransferError):
                transfer_core.receive_from_host(
                    "127.0.0.1", server.port, state_root=self.state_root,
                    mappings={TITLE_ID: self.dest}, fault=post_swap_fault,
                )
        self.assert_dest_unchanged()
        self.assert_no_journals_or_stages()

    def test_integrated_interrupted_transaction_recovery_and_repeat(self):
        arc = make_title_archive(self.root / "crash.zip")
        payload = arc.read_bytes()

        def crash(event, detail=""):
            if event == "after_preimage":
                raise SimulatedCrash("simulated application termination")

        with ArchiveHTTPServer(payload) as server:
            with self.assertRaises(SimulatedCrash):
                transfer_core.receive_from_host(
                    "127.0.0.1", server.port, state_root=self.state_root,
                    mappings={TITLE_ID: self.dest}, fault=crash,
                )
        self.assertFalse(self.dest.exists())
        journals = list(self.state_root.glob("*.json"))
        self.assertEqual(len(journals), 1)
        results = transfer_core.recover_desktop_transactions(self.state_root)
        self.assertTrue(results and results[0].ok, results)
        self.assert_dest_unchanged()
        self.assert_no_journals_or_stages()
        # Repeated recovery on the integrated state root is a no-op.
        self.assertEqual(transfer_core.recover_desktop_transactions(self.state_root), [])
        self.assert_dest_unchanged()

    def test_integrated_crash_after_swap_recovery_completes_proven_commit(self):
        arc = make_title_archive(self.root / "crash2.zip",
                                 files={"save.dat": b"committed-new-save"})
        payload = arc.read_bytes()

        def crash(event, detail=""):
            if event == "after_swap":
                raise SimulatedCrash("simulated application termination")

        with ArchiveHTTPServer(payload) as server:
            with self.assertRaises(SimulatedCrash):
                transfer_core.receive_from_host(
                    "127.0.0.1", server.port, state_root=self.state_root,
                    mappings={TITLE_ID: self.dest}, fault=crash,
                )
        self.assertEqual(snapshot_tree(self.dest), {"save.dat": b"committed-new-save"})
        results = transfer_core.recover_desktop_transactions(self.state_root)
        self.assertTrue(results and results[0].ok, results)
        self.assertEqual(snapshot_tree(self.dest), {"save.dat": b"committed-new-save"})
        self.assert_no_journals_or_stages()
        self.assertEqual(transfer_core.recover_desktop_transactions(self.state_root), [])

    def test_end_to_end_generated_manifest_archive_over_tcp(self):
        staged = self.root / "staged"
        title_dir = staged / TITLE_ID
        title_dir.mkdir(parents=True)
        (title_dir / "save.bin").write_bytes(b"end-to-end-save" * 50)
        archive = self.root / "outgoing.zip"
        transfer_core.build_send_archive(
            staged, archive,
            [{"title_id": TITLE_ID, "game": {"title_id": TITLE_ID, "name": "Generated Game"}}],
        )
        with ArchiveHTTPServer(archive.read_bytes()) as server:
            result = transfer_core.receive_from_host(
                "127.0.0.1", server.port, state_root=self.state_root,
                mappings={TITLE_ID: self.dest},
            )
        self.assertEqual(snapshot_tree(self.dest), {
            "save.bin": b"end-to-end-save" * 50,
        })
        self.assertEqual(result["titles"][0]["game"]["name"], "Generated Game")
        self.assert_no_journals_or_stages()

    def test_large_save_transfer_over_tcp(self):
        large = os.urandom(10 * 1024 * 1024)
        arc = make_title_archive(
            self.root / "large.zip",
            files={"large.bin": large, "small.bin": b"small"},
            compression=zipfile.ZIP_STORED,
        )
        with ArchiveHTTPServer(arc.read_bytes()) as server:
            transfer_core.receive_from_host(
                "127.0.0.1", server.port, state_root=self.state_root,
                mappings={TITLE_ID: self.dest},
            )
        self.assertEqual((self.dest / "large.bin").read_bytes(), large)
        self.assertEqual((self.dest / "small.bin").read_bytes(), b"small")
        self.assertFalse((self.dest / "existing.sav").exists())
        self.assert_no_journals_or_stages()


if __name__ == "__main__":
    unittest.main()
