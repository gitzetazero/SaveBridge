import hashlib
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import transfer_engine as engine
from desktop import transfer_core
from tests.helpers import (
    MANIFEST,
    TITLE_ID,
    make_title_archive,
    make_zip,
    manifest_for,
    seed_destination,
    sha256_bytes,
    snapshot_tree,
)


class SimulatedCrash(BaseException):
    pass


class EngineTestBase(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.dest = self.root / "dest"
        self.state_root = self.root / "state" / ".savebridge"
        seed_destination(self.dest)
        self.original = snapshot_tree(self.dest)

    def assert_dest_unchanged(self):
        self.assertEqual(snapshot_tree(self.dest), self.original)

    def assert_no_transaction_leftovers(self, state_root=None):
        sr = Path(state_root or self.state_root)
        if sr.exists():
            self.assertEqual([p.name for p in sr.iterdir()], [])
        sb = self.dest.parent / ".savebridge"
        if sb.exists():
            self.assertEqual([p.name for p in sb.iterdir()], [])

    def flat_archive(self, name="a.zip", files=None, **manifest_kw):
        files = files if files is not None else {"save.dat": b"new-data", "sub/x.bin": b"xyz"}
        manifest = manifest_for(files, **manifest_kw)
        return make_zip(self.root / name, files, manifest)


class TransferEngineTests(EngineTestBase):
    def test_valid_archive_transfer_and_successful_replacement(self):
        archive = self.flat_archive()
        tx = engine.receive(archive, self.dest, state_root=self.state_root)
        self.assertRegex(tx, r"^[0-9a-f]{32}$")
        self.assertEqual(snapshot_tree(self.dest), {
            "save.dat": b"new-data",
            "sub/x.bin": b"xyz",
        })
        self.assert_no_transaction_leftovers()

    def test_corrupted_archive_rejected(self):
        bad = self.root / "corrupt.zip"
        bad.write_bytes(b"PK\x03\x04 this is not a valid zip archive")
        with self.assertRaises(engine.ArchiveError):
            engine.receive(bad, self.dest, state_root=self.state_root)
        self.assert_dest_unchanged()
        # Truncated valid zip as well.
        good = self.flat_archive()
        data = good.read_bytes()
        trunc = self.root / "truncated.zip"
        trunc.write_bytes(data[: len(data) // 2])
        with self.assertRaises(engine.TransferError):
            engine.receive(trunc, self.dest, state_root=self.state_root)
        self.assert_dest_unchanged()
        # Corrupt a stored payload byte while keeping valid ZIP headers/manifest.
        stored = make_zip(self.root / "stored.zip", {"save.dat": b"UNIQUE-PAYLOAD-DATA"},
                          manifest_for({"save.dat": b"UNIQUE-PAYLOAD-DATA"}),
                          compression=zipfile.ZIP_STORED)
        raw = bytearray(stored.read_bytes())
        pos = raw.find(b"UNIQUE-PAYLOAD-DATA")
        self.assertGreaterEqual(pos, 0)
        raw[pos] ^= 0xFF
        bad_stored = self.root / "bad_stored.zip"
        bad_stored.write_bytes(bytes(raw))
        with self.assertRaises(engine.TransferError):
            engine.receive(bad_stored, self.dest, state_root=self.state_root)
        self.assert_dest_unchanged()
        self.assert_no_transaction_leftovers()

    def test_missing_manifest_rejected(self):
        archive = make_zip(self.root / "legacy.zip", {"temp/x/save.dat": b"abc"}, None)
        with self.assertRaises(engine.ManifestError):
            engine.receive(archive, self.dest, state_root=self.state_root)
        self.assert_dest_unchanged()
        self.assert_no_transaction_leftovers()

    def test_hash_mismatch_rejected(self):
        files = {"save.dat": b"actual-bytes"}
        manifest = manifest_for(files)
        manifest["files"][0]["sha256"] = "0" * 64
        archive = make_zip(self.root / "hash.zip", files, manifest)
        with self.assertRaises(engine.ArchiveError):
            engine.receive(archive, self.dest, state_root=self.state_root)
        self.assert_dest_unchanged()
        self.assert_no_transaction_leftovers()

    def test_size_mismatch_rejected(self):
        files = {"save.dat": b"actual-bytes"}
        manifest = manifest_for(files)
        manifest["files"][0]["size"] = 5
        archive = make_zip(self.root / "size.zip", files, manifest)
        with self.assertRaises(engine.TransferError):
            engine.receive(archive, self.dest, state_root=self.state_root)
        self.assert_dest_unchanged()

    def test_path_traversal_rejected(self):
        payload = b"pwned"
        manifest = manifest_for({"../escape.txt": payload})
        archive = make_zip(self.root / "trav.zip", {"../escape.txt": payload}, manifest)
        with self.assertRaises(engine.TransferError):
            engine.receive(archive, self.dest, state_root=self.state_root)
        self.assert_dest_unchanged()
        self.assertFalse((self.root / "escape.txt").exists())
        self.assertFalse((self.dest / "escape.txt").exists())
        # Archive entry path traversal and Windows reserved names.
        for bad_name in ("..\\escape.txt", "C:/escape.txt", "/abs.txt", "CON",
                         "sub/aux.txt", "file:stream", "trailing."):
            with self.subTest(name=bad_name):
                m = manifest_for({bad_name: payload})
                arc = make_zip(self.root / "t2.zip", {bad_name: payload}, m)
                with self.assertRaises(engine.TransferError):
                    engine.receive(arc, self.dest, state_root=self.state_root)
        self.assert_dest_unchanged()

    def test_duplicate_entry_rejected(self):
        files = {"save.dat": b"abc"}
        manifest = manifest_for(files)
        archive = make_zip(self.root / "dup.zip", files, manifest, duplicate=True)
        with self.assertRaises(engine.ArchiveError):
            engine.receive(archive, self.dest, state_root=self.state_root)
        self.assert_dest_unchanged()
        # Duplicate manifest inventory path.
        manifest2 = manifest_for(files)
        manifest2["files"].append(dict(manifest2["files"][0]))
        archive2 = make_zip(self.root / "dup2.zip", files, manifest2)
        with self.assertRaises(engine.ManifestError):
            engine.receive(archive2, self.dest, state_root=self.state_root)
        self.assert_dest_unchanged()
        # Case-colliding manifest paths.
        files3 = {"save.dat": b"abc", "SAVE.DAT": b"def"}
        manifest3 = manifest_for(files3)
        archive3 = make_zip(self.root / "dup3.zip", files3, manifest3)
        with self.assertRaises(engine.TransferError):
            engine.receive(archive3, self.dest, state_root=self.state_root)
        self.assert_dest_unchanged()

    def test_zip_bomb_protection(self):
        bomb = b"\0" * (2 * 1024 * 1024)
        files = {"bomb.bin": bomb}
        manifest = manifest_for(files)
        archive = make_zip(self.root / "bomb.zip", files, manifest, compression=zipfile.ZIP_DEFLATED)
        with self.assertRaises(engine.ArchiveError):
            engine.receive(archive, self.dest, state_root=self.state_root)
        self.assert_dest_unchanged()
        # Per-file and total declared limits are enforced as well.
        files2 = {"a.bin": b"a" * 1024, "b.bin": b"b" * 1024}
        archive2 = make_zip(self.root / "limits.zip", files2, manifest_for(files2))
        with self.assertRaises(engine.TransferError):
            engine.receive(archive2, self.dest, limits=engine.Limits(total=1500),
                           state_root=self.state_root)
        self.assert_dest_unchanged()
        with self.assertRaises(engine.TransferError):
            engine.receive(archive2, self.dest, limits=engine.Limits(files=1),
                           state_root=self.state_root)
        self.assert_dest_unchanged()
        self.assert_no_transaction_leftovers()

    def test_existing_destination_preserved_on_validation_failures(self):
        bad_cases = []
        bad_cases.append(make_zip(self.root / "b1.zip", {"x": b"x"}, None))
        m = manifest_for({"x": b"x"})
        m["protocol_version"] = 2
        bad_cases.append(make_zip(self.root / "b2.zip", {"x": b"x"}, m))
        m = manifest_for({"x": b"x"})
        m["transfer_id"] = ""
        bad_cases.append(make_zip(self.root / "b3.zip", {"x": b"x"}, m))
        for i, arc in enumerate(bad_cases):
            with self.subTest(case=i):
                with self.assertRaises(engine.TransferError):
                    engine.receive(arc, self.dest, state_root=self.state_root)
                self.assert_dest_unchanged()

    def test_failed_staging_preserves_destination_and_cleans_up(self):
        archive = self.flat_archive(files={"a": b"1", "b": b"2", "c": b"3"})
        calls = {"n": 0}

        def fault(event, detail=""):
            if event == "after_stage_file":
                calls["n"] += 1
                if calls["n"] == 1:
                    raise OSError("simulated disk write failure")

        with self.assertRaises(engine.TransferError):
            engine.receive(archive, self.dest, fault=fault, state_root=self.state_root)
        self.assert_dest_unchanged()
        self.assert_no_transaction_leftovers()

    def test_failed_commit_rolls_back(self):
        archive = self.flat_archive()

        def fault(event, detail=""):
            if event == "before_commit":
                raise RuntimeError("simulated commit failure")

        with self.assertRaises(engine.TransferError):
            engine.receive(archive, self.dest, fault=fault, state_root=self.state_root)
        self.assert_dest_unchanged()
        self.assert_no_transaction_leftovers()

    def test_failed_commit_after_swap_rolls_back(self):
        archive = self.flat_archive()

        def fault(event, detail=""):
            if event == "after_swap":
                raise RuntimeError("simulated post-swap failure")

        with self.assertRaises(engine.TransferError):
            engine.receive(archive, self.dest, fault=fault, state_root=self.state_root)
        self.assert_dest_unchanged()
        self.assert_no_transaction_leftovers()

    def test_recovery_after_preimage_interruption_and_repeated_recovery(self):
        archive = self.flat_archive()

        def crash(event, detail=""):
            if event == "after_preimage":
                raise SimulatedCrash("process terminated")

        with self.assertRaises(SimulatedCrash):
            engine.receive(archive, self.dest, fault=crash, state_root=self.state_root)
        self.assertFalse(self.dest.exists())
        journals = list(self.state_root.glob("*.json"))
        self.assertEqual(len(journals), 1)
        state = json.loads(journals[0].read_text())
        self.assertEqual(state["state"], "preimage_saved")
        results = engine.recover_transactions(self.state_root)
        self.assertTrue(results and results[0].ok, results)
        self.assert_dest_unchanged()
        self.assert_no_transaction_leftovers()
        # Repeated recovery is idempotent and touches nothing.
        self.assertEqual(engine.recover_transactions(self.state_root), [])
        self.assert_dest_unchanged()

    def test_recovery_after_verified_interruption_cleans_stage(self):
        archive = self.flat_archive()

        def crash(event, detail=""):
            if event == "after_verify":
                raise SimulatedCrash("process terminated")

        with self.assertRaises(SimulatedCrash):
            engine.receive(archive, self.dest, fault=crash, state_root=self.state_root)
        self.assert_dest_unchanged()
        results = engine.recover_transactions(self.state_root)
        self.assertTrue(results and results[0].ok, results)
        self.assert_dest_unchanged()
        self.assert_no_transaction_leftovers()
        self.assertEqual(engine.recover_transactions(self.state_root), [])

    def test_recovery_after_swap_confirms_proven_commit(self):
        archive = self.flat_archive()

        def crash(event, detail=""):
            if event == "after_swap":
                raise SimulatedCrash("process terminated")

        with self.assertRaises(SimulatedCrash):
            engine.receive(archive, self.dest, fault=crash, state_root=self.state_root)
        self.assertEqual(snapshot_tree(self.dest), {"save.dat": b"new-data", "sub/x.bin": b"xyz"})
        results = engine.recover_transactions(self.state_root)
        self.assertTrue(results and results[0].ok, results)
        self.assertEqual(snapshot_tree(self.dest), {"save.dat": b"new-data", "sub/x.bin": b"xyz"})
        self.assert_no_transaction_leftovers()
        self.assertEqual(engine.recover_transactions(self.state_root), [])

    def test_recovery_does_not_delete_backup_when_commit_cannot_be_proven(self):
        archive = self.flat_archive()

        def crash(event, detail=""):
            if event == "after_commit_record":
                raise SimulatedCrash("process terminated")

        with self.assertRaises(SimulatedCrash):
            engine.receive(archive, self.dest, fault=crash, state_root=self.state_root)
        # Tamper with the committed destination so it no longer matches the manifest.
        (self.dest / "save.dat").write_bytes(b"tampered-after-crash")
        backups = list((self.dest.parent / ".savebridge").glob("*.backup"))
        self.assertEqual(len(backups), 1)
        backup_snapshot = snapshot_tree(backups[0])
        self.assertEqual(backup_snapshot, self.original)
        results = engine.recover_transactions(self.state_root)
        self.assertTrue(results and not results[0].ok, results)
        self.assertTrue(backups[0].exists(), "backup must not be deleted without commit proof")
        self.assertTrue(list(self.state_root.glob("*.json")), "journal must be preserved")
        # Repeated recovery still preserves the backup.
        results2 = engine.recover_transactions(self.state_root)
        self.assertTrue(results2 and not results2[0].ok, results2)
        self.assertTrue(backups[0].exists())

    def test_incomplete_rollback_failure_keeps_backup(self):
        archive = self.flat_archive()

        def crash(event, detail=""):
            if event == "after_preimage":
                raise SimulatedCrash("process terminated")

        with self.assertRaises(SimulatedCrash):
            engine.receive(archive, self.dest, fault=crash, state_root=self.state_root)
        # Recovery also handles a missing backup conservatively.
        backups = list((self.dest.parent / ".savebridge").glob("*.backup"))
        self.assertEqual(len(backups), 1)
        results = engine.recover_transactions(self.state_root)
        self.assertTrue(results[0].ok)
        self.assert_dest_unchanged()

    def test_receive_titles_layout_metadata_and_profile(self):
        common = {
            "t1": {
                "path": f"temp/{TITLE_ID}/save.dat",
                "data": b"title-save",
            },
            "t2": {
                "path": f"temp/{TITLE_ID}/Title_Name/title.txt",
                "data": b"Test Game",
            },
        }
        files = {v["path"]: v["data"] for v in common.values()}
        title = {
            "title_id": TITLE_ID,
            "root": f"temp/{TITLE_ID}",
            "game": {"title_id": TITLE_ID, "name": "Test Game"},
            "profile": {"name": "Player", "slot": 0},
        }
        # Only payload file declared in titles but metadata also in manifest inventory.
        all_entries = dict(files)
        manifest = manifest_for(all_entries, titles=[title])
        archive = make_zip(self.root / "titles.zip", all_entries, manifest)
        info = engine.inspect_archive(archive)
        self.assertEqual(info.titles[0].profile, {"name": "Player", "slot": 0})
        tx = engine.receive_titles(archive, {TITLE_ID: self.dest}, state_root=self.state_root)
        self.assertRegex(tx, r"^[0-9a-f]{32}$")
        self.assertEqual(snapshot_tree(self.dest), {"save.dat": b"title-save"})
        self.assert_no_transaction_leftovers()

    def test_manifest_generation_metadata_and_hashes(self):
        staged = self.root / "staged"
        tid_dir = staged / TITLE_ID
        tid_dir.mkdir(parents=True)
        payload = b"generated-save-content" * 100
        (tid_dir / "save.bin").write_bytes(payload)
        (tid_dir / "sub").mkdir()
        (tid_dir / "sub" / "other.bin").write_bytes(b"other")
        archive = self.root / "generated.zip"
        info = transfer_core.build_send_archive(
            staged, archive,
            [{"title_id": TITLE_ID, "game": {"title_id": TITLE_ID, "name": "My Game"}}],
        )
        with zipfile.ZipFile(archive) as zf:
            names = zf.namelist()
            self.assertIn(MANIFEST, names)
            raw = json.loads(zf.read(MANIFEST))
            self.assertEqual(raw["protocol_version"], 1)
            self.assertRegex(raw["transfer_id"], r"^[0-9a-f]{32}$")
            self.assertEqual(raw["titles"][0]["title_id"], TITLE_ID)
            self.assertEqual(raw["titles"][0]["game"], {"title_id": TITLE_ID, "name": "My Game"})
            self.assertNotIn("profile", raw["titles"][0], "unavailable profile must not be invented")
            self.assertNotIn("profile", raw)
            files = {f["path"]: f for f in raw["files"]}
            self.assertEqual(files[f"temp/{TITLE_ID}/save.bin"]["size"], len(payload))
            self.assertEqual(files[f"temp/{TITLE_ID}/save.bin"]["sha256"], sha256_bytes(payload))
            self.assertEqual(files[f"temp/{TITLE_ID}/sub/other.bin"]["size"], 5)
            # Existing Switch receiver layout/compatibility: temp/<TID>/... entries.
            self.assertIn(f"temp/{TITLE_ID}/save.bin", names)
            self.assertIn(f"temp/{TITLE_ID}/sub/other.bin", names)
        self.assertEqual(info.transfer_id, raw["transfer_id"])
        # Profile supplied by a sender that has it is preserved and validated.
        info2 = engine.build_archive_from_tree(
            self.root / "generated2.zip", staged,
            [{"title_id": TITLE_ID, "game": {"title_id": TITLE_ID},
              "profile": {"name": "Profile 1"}}],
        )
        self.assertEqual(info2.titles[0].profile, {"name": "Profile 1"})
        self.assertNotIn("name", info2.titles[0].game)

    def test_invalid_manifest_schema_rejections(self):
        files = {"a": b"a"}
        bad_manifests = []
        m = manifest_for(files); m["protocol_version"] = True; bad_manifests.append(m)
        m = manifest_for(files); m["protocol_version"] = 2; bad_manifests.append(m)
        m = manifest_for(files); m["files"][0]["size"] = True; bad_manifests.append(m)
        m = manifest_for(files); m["files"][0]["sha256"] = "A" * 64; bad_manifests.append(m)
        m = manifest_for(files); m["files"].append({"path": "a/b", "size": 1, "sha256": "0" * 64}); bad_manifests.append(m)
        m = manifest_for(files, titles=[{"title_id": "bad", "root": "temp/x"}]); bad_manifests.append(m)
        m = manifest_for(files, titles=[{"title_id": TITLE_ID, "root": "temp/other"}]); bad_manifests.append(m)
        for i, m in enumerate(bad_manifests):
            with self.subTest(case=i):
                arc = make_zip(self.root / f"bad{i}.zip", files, m)
                with self.assertRaises(engine.TransferError):
                    engine.inspect_archive(arc)


if __name__ == "__main__":
    unittest.main()
