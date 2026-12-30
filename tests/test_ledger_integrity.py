"""Ledger referential integrity: FK pragma enabled, contract documented, audit works."""
import json
import sqlite3
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem_loop as loop
from scripts.golem_loop_modules.db import LEDGER_CONTRACT
from scripts.recover_characters import integrity_check

CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


class LedgerIntegrityTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Mira\ncharacter_id: mira\n")
        self.db = root / "state.db"
        at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
        loop.initialize_character(self.db, card, character_id="mira", history_at=at)

    def test_foreign_keys_pragma_enabled_on_runtime_connection(self):
        conn = loop._runtime_connection(self.db)
        try:
            result = conn.execute("PRAGMA foreign_keys").fetchone()[0]
            self.assertEqual(result, 1)
        finally:
            conn.close()

    def test_request_archive_fk_enforced(self):
        """Inserting a request_archive row with a dangling event_id must fail."""
        with loop.transaction(self.db) as conn:
            conn.execute(
                """CREATE TABLE IF NOT EXISTS request_archive (
                    event_id TEXT PRIMARY KEY,
                    compressed BLOB NOT NULL,
                    FOREIGN KEY(event_id) REFERENCES events(id))"""
            )
            with self.assertRaises(sqlite3.IntegrityError):
                conn.execute(
                    "INSERT INTO request_archive (event_id, compressed) VALUES ('nonexistent', x'00')"
                )

    def test_ledger_contract_documented(self):
        self.assertIn("events", LEDGER_CONTRACT)
        self.assertIn("request_archive", LEDGER_CONTRACT)
        refs = LEDGER_CONTRACT["events"]["references_from"]
        self.assertTrue(any("request_archive" in r for r in refs))

    def test_integrity_check_reports_contract_and_fk(self):
        result = integrity_check(self.db)
        self.assertTrue(result["foreign_keys_ok"])
        self.assertIn("ledger_contract", result)
        self.assertIn("events", result["ledger_contract"])

    def test_dangling_reference_detected_by_fk_check(self):
        """Manually insert a dangling request_archive row (FK off) then detect via foreign_key_check."""
        conn = sqlite3.connect(self.db)
        conn.execute("PRAGMA foreign_keys=OFF")
        conn.execute(
            """CREATE TABLE IF NOT EXISTS request_archive (
                event_id TEXT PRIMARY KEY,
                compressed BLOB NOT NULL,
                FOREIGN KEY(event_id) REFERENCES events(id))"""
        )
        conn.execute("INSERT OR IGNORE INTO request_archive (event_id, compressed) VALUES ('dangling', x'00')")
        conn.commit()
        conn.close()
        result = integrity_check(self.db)
        self.assertFalse(result["foreign_keys_ok"])
        self.assertGreater(len(result["foreign_key_violations"]), 0)


if __name__ == "__main__":
    unittest.main()
