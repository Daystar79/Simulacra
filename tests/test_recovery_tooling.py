"""Recovery and integrity tooling: integrity-check, rebuild-state, recover_characters."""
import json
import sqlite3
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem_loop as loop
from scripts.recover_characters import integrity_check, rebuild_state_from_ledger, recover_installation, rollback_recovery

CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


class IntegrityCheckTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Mira\ncharacter_id: mira\n")
        self.db = root / "state.db"
        at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
        loop.initialize_character(self.db, card, character_id="mira", history_at=at)

    def test_integrity_check_on_healthy_db(self):
        result = integrity_check(self.db)
        self.assertTrue(result["ok"])
        self.assertTrue(result["integrity_ok"])
        self.assertTrue(result["foreign_keys_ok"])
        self.assertIn("events", result["tables"])
        self.assertEqual(result["character_id"], "mira")

    def test_integrity_check_missing_db(self):
        with self.assertRaises(ValueError):
            integrity_check(Path("/nonexistent/db.sqlite3"))

    def test_rebuild_state_from_ledger(self):
        event = {"id": "e1", "kind": "incoming", "at": datetime.now(timezone.utc).isoformat(),
                 "stimulus": {"senses": {}}}
        decision = {"id": "e1", "character_id": "mira", "body_check": CHECK,
                    "remember": {"id": "mem:test1", "summary": "A test memory",
                                  "cues": ["test"], "reason": "Testing rebuild"}}
        loop.wake_character(self.db, lambda _: decision, event=event, max_events=1)
        with loop.transaction(self.db) as conn:
            conn.execute("DELETE FROM memories WHERE id='mem:test1'")
        result = rebuild_state_from_ledger(self.db)
        self.assertGreaterEqual(result["memories_rebuilt"], 1)
        with loop.transaction(self.db) as conn:
            row = conn.execute("SELECT summary FROM memories WHERE id='mem:test1'").fetchone()
            self.assertIsNotNone(row)
            self.assertEqual(row["summary"], "A test memory")


class RecoverInstallationTests(unittest.TestCase):
    def test_recover_and_rollback(self):
        with TemporaryDirectory() as src, TemporaryDirectory() as out:
            src_root = Path(src)
            out_root = Path(out) / "recovered"
            card = src_root / "mira.yaml"
            card.write_text("name: Mira\ncharacter_id: mira\n")
            db = src_root / "mira.sqlite3"
            at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
            loop.initialize_character(db, card, character_id="mira", history_at=at)

            manifest = recover_installation(src_root, out_root)
            self.assertIn("mira", manifest["migrated_profiles"])
            self.assertTrue(manifest["verification"]["specimens_unmodified"])
            self.assertTrue(Path(manifest["migrated_profiles"]["mira"]["database"]).is_file())

            rb = rollback_recovery(src_root, out_root)
            self.assertTrue(rb["rolled_back"])
            self.assertTrue(rb["specimens_verified"])
            self.assertFalse(out_root.exists())


class CLIToolingTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Mira\ncharacter_id: mira\n")
        self.db = root / "state.db"
        at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
        loop.initialize_character(self.db, card, character_id="mira", history_at=at)

    def test_cli_integrity_check(self):
        import io
        from contextlib import redirect_stdout
        buf = io.StringIO()
        with redirect_stdout(buf):
            loop.main(["--db", str(self.db), "integrity-check"])
        result = json.loads(buf.getvalue())
        self.assertTrue(result["ok"])

    def test_cli_rebuild_state(self):
        import io
        from contextlib import redirect_stdout
        buf = io.StringIO()
        with redirect_stdout(buf):
            loop.main(["--db", str(self.db), "rebuild-state"])
        result = json.loads(buf.getvalue())
        self.assertIn("events_scanned", result)


if __name__ == "__main__":
    unittest.main()
