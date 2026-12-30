"""P0 integrity fixes: identity-core verification, migrate backfill, read-only
inspection, CLI no-op guard, maintenance host-context gate, idle default."""
import io
import json
import unittest
from contextlib import redirect_stderr, redirect_stdout
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem_loop as loop
from scripts.golem_loop_modules.cache import (
    IDENTITY_SEED_FIELDS,
    identity_core_hash,
    identity_seed_hash,
    verify_identity_core,
)

GUID = "2c353bbe-6e94-4db5-a566-efc544e4aab5"


class IdentityCoreVerificationTests(unittest.TestCase):
    def setUp(self):
        self.card = {"name": "Mira", "character_id": "mira", "cultural_bias": "warm"}
        self.config = {
            "identity_seed_hash": identity_seed_hash(self.card),
            "identity_core_hash": identity_core_hash(self.card),
            "identity_core_authorized_hashes": [identity_core_hash(self.card)],
            "identity_seed_absent_fields": ["birthday"],
        }

    def test_seed_fill_does_not_skip_core_hash_check(self):
        """Adding an absent birthday alongside a core mutation must raise."""
        tampered = {**self.card, "birthday": "2001-11-30", "cultural_bias": "cold"}
        with self.assertRaisesRegex(ValueError, "sanctioned path"):
            verify_identity_core(self.config, tampered)

    def test_seed_fill_alone_still_requires_core_authorization(self):
        """A pending birthday fill is not accepted until identity-update runs."""
        filled = {**self.card, "birthday": "2001-11-30"}
        with self.assertRaisesRegex(ValueError, "sanctioned path"):
            verify_identity_core(self.config, filled)

    def test_authorized_fill_passes(self):
        filled = {**self.card, "birthday": "2001-11-30"}
        authorized = {
            **self.config,
            "identity_seed_hash": identity_seed_hash(filled),
            "identity_core_hash": identity_core_hash(filled),
            "identity_core_authorized_hashes": [identity_core_hash(filled)],
        }
        verify_identity_core(authorized, filled)


class MigrateBackfillTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.card = self.root / "card.yaml"
        self.card.write_text("name: Mira\ncharacter_id: mira\ncultural_bias: warm\n")
        self.db = self.root / "mira.sqlite3"
        at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
        loop.initialize_character(self.db, self.card, character_id="mira", history_at=at)
        # Simulate a legacy database that predates absent-seed tracking.
        with loop.transaction(self.db) as conn:
            row = conn.execute("SELECT data FROM runtime WHERE id=1").fetchone()
            config = json.loads(row["data"])
            del config["identity_seed_absent_fields"]
            conn.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))

    def test_migrate_backfills_absent_seed_fields_then_identity_update_authorizes_birthday(self):
        result = loop.execute(self.db, _ns("migrate"))
        self.assertTrue(result["migrate"]["identity_seed_absent_fields_backfilled"])
        absent = [f for f in IDENTITY_SEED_FIELDS if f != "name"]
        self.assertEqual(result["migrate"]["identity_seed_absent_fields"], absent)
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
        self.assertEqual(config["identity_seed_absent_fields"], absent)

        self.card.write_text("name: Mira\ncharacter_id: mira\nbirthday: '2001-11-30'\ncultural_bias: warm\n")
        update = loop.execute(self.db, _ns("identity-update", actor="operator", reason="character chose a birthday"))
        self.assertTrue(update["authorized"])

    def test_migrate_does_not_backfill_when_card_seed_hash_differs(self):
        self.card.write_text("name: Tampered\ncharacter_id: mira\ncultural_bias: warm\n")
        result = loop.execute(self.db, _ns("migrate"))
        self.assertFalse(result["migrate"]["identity_seed_absent_fields_backfilled"])
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
        self.assertNotIn("identity_seed_absent_fields", config)


class ReadOnlyInspectionTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.card = self.root / "card.yaml"
        self.card.write_text("name: Mira\ncharacter_id: mira\n")
        self.db = self.root / "mira.sqlite3"
        at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
        loop.initialize_character(self.db, self.card, character_id="mira", history_at=at)
        # Simulate a dormant profile with no behavior configuration.
        with loop.transaction(self.db) as conn:
            row = conn.execute("SELECT data FROM runtime WHERE id=1").fetchone()
            config = json.loads(row["data"])
            for key in ("behavior_settings", "behavior_due_at", "behavior_defaulted"):
                config.pop(key, None)
            conn.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        with loop.transaction(self.db) as conn:
            self.before = conn.execute("SELECT data FROM runtime WHERE id=1").fetchone()["data"]

    def test_status_and_wake_status_leave_dormant_profile_untouched(self):
        status = loop.execute(self.db, _ns("status"))
        self.assertIn("history", status)
        loop.check_character_wake(self.db, character_id="mira")
        with loop.transaction(self.db) as conn:
            after = conn.execute("SELECT data FROM runtime WHERE id=1").fetchone()["data"]
            config = json.loads(after)
        self.assertEqual(after, self.before)
        self.assertNotIn("behavior_settings", config)
        self.assertNotIn("behavior_due_at", config)

    def test_migrate_still_seeds_explicitly(self):
        result = loop.execute(self.db, _ns("migrate"))
        self.assertTrue(result["migrate"]["behavior_defaulted"])
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
        self.assertIn("behavior_settings", config)
        self.assertIn("behavior_due_at", config)


class CliGuardTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def test_bare_invocation_exits_nonzero_with_usage(self):
        stderr = io.StringIO()
        with self.assertRaises(SystemExit) as caught, redirect_stderr(stderr):
            loop.main([])
        self.assertNotEqual(caught.exception.code, 0)
        self.assertIn("usage", stderr.getvalue().lower())

    def test_init_idle_seconds_defaults_to_3600(self):
        card = self.root / "card.yaml"
        card.write_text("name: Mira\ncharacter_id: mira\n")
        db = self.root / "mira.sqlite3"
        stdout = io.StringIO()
        with redirect_stdout(stdout):
            code = loop.main(["--db", str(db), "init", "--card", str(card)])
        self.assertEqual(code, 0)
        self.assertTrue(json.loads(stdout.getvalue())["initialized"])
        with loop.transaction(db) as conn:
            config = loop.runtime_config(conn)
        self.assertEqual(config["idle_seconds"], 3600)


class MaintenanceGateTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.chars = self.root / "characters"
        self.card = self.root / "card.yaml"
        self.card.write_text("name: Mira\ncharacter_id: mira\n")
        loop.initialize_profile(self.chars, "mira", self.card)
        self.db = loop.character_database(self.chars, "mira")
        loop.execute(self.db, _ns("bind-context", character_id="mira", context_guid=GUID))
        self.manifest = self.root / "context.json"
        self.manifest.write_text(json.dumps({"character_id": "mira", "context_guid": GUID}))

    def test_maintenance_requires_host_context(self):
        with self.assertRaisesRegex(ValueError, "requires a host context file"):
            loop.execute(self.db, _ns("maintenance", character_id="mira", context_file=None))
        other = self.root / "other.json"
        other.write_text(json.dumps({"character_id": "mira", "context_guid": "a897146b-f378-4999-932c-b381ab30c287"}))
        with self.assertRaisesRegex(ValueError, "does not match"):
            loop.execute(self.db, _ns("maintenance", character_id="mira", context_file=other))

    def test_maintenance_works_with_matching_context(self):
        result = loop.execute(self.db, _ns("maintenance", character_id="mira", context_file=self.manifest))
        self.assertEqual(result["character_id"], "mira")
        self.assertIn(result["status"], {"idle", "waiting_for_host", "woke"})


def _ns(command, **kwargs):
    from argparse import Namespace
    return Namespace(command=command, **kwargs)


if __name__ == "__main__":
    unittest.main()
