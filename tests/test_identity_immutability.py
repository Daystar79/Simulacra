"""Identity core: seed fields are immutable; evolvable fields can change via sanctioned path."""
import json
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

import yaml

from scripts import golem_loop as loop
from scripts.golem_loop_modules.cache import (
    identity_core_hash, identity_seed_hash, verify_identity_core, authorize_identity_update,
)

CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


class IdentityImmutabilityTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.card = self.root / "card.yaml"
        self.card.write_text(
            "name: Mira\ncharacter_id: mira\nbirthday: '2001-11-30'\n"
            "cognitive_bias: Curiosity\nvoice:\n  baseline: warm\n"
        )
        self.db = self.root / "state.db"
        at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
        loop.initialize_character(self.db, card=self.card, character_id="mira", history_at=at)

    def _make_profile(self):
        chars_dir = self.root / "characters"
        loop.initialize_profile(chars_dir, "mira", self.card)
        return chars_dir / "mira" / "runtime.sqlite3", chars_dir / "mira" / "character.yaml"

    def test_hashes_stored_at_creation(self):
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            self.assertIn("identity_seed_hash", config)
            self.assertIn("identity_core_hash", config)
            self.assertEqual(len(config["identity_seed_hash"]), 64)
            self.assertEqual(len(config["identity_core_hash"]), 64)

    def test_seed_hash_ignores_evolvable_fields(self):
        card_data = yaml.safe_load(self.card.read_text())
        h1 = identity_seed_hash(card_data)
        card_data["cognitive_bias"] = "Trauma"
        card_data["voice"] = {"baseline": "changed"}
        h2 = identity_seed_hash(card_data)
        self.assertEqual(h1, h2)

    def test_core_hash_changes_with_evolvable_fields(self):
        card_data = yaml.safe_load(self.card.read_text())
        h1 = identity_core_hash(card_data)
        card_data["cognitive_bias"] = "Trauma"
        h2 = identity_core_hash(card_data)
        self.assertNotEqual(h1, h2)

    def test_seed_change_always_rejected(self):
        """Changing name/birthday is tampering, even via the sanctioned path."""
        db, card_path = self._make_profile()
        card_path.write_text("name: Tampered\ncharacter_id: mira\nbirthday: '2001-11-30'\n")
        with self.assertRaisesRegex(ValueError, "seed identity"):
            with loop.transaction(db) as conn:
                loop.runtime_config(conn)

    def test_evolvable_change_rejected_without_authorization(self):
        """Changing cognitive_bias without authorizing is tampering."""
        db, card_path = self._make_profile()
        card_path.write_text(
            "name: Mira\ncharacter_id: mira\nbirthday: '2001-11-30'\n"
            "cognitive_bias: Trauma\nvoice:\n  baseline: warm\n"
        )
        with self.assertRaisesRegex(ValueError, "sanctioned path"):
            with loop.transaction(db) as conn:
                loop.runtime_config(conn)

    def test_evolvable_change_allowed_via_sanctioned_path(self):
        """Growth inside the system: authorize the new identity, then load works."""
        import scripts.golem as golem_mod
        db, card_path = self._make_profile()
        # Simulate life changing the card (e.g. trauma shifts cognitive_bias)
        card_path.write_text(
            "name: Mira\ncharacter_id: mira\nbirthday: '2001-11-30'\n"
            "cognitive_bias: Trauma\nvoice:\n  baseline: guarded\n"
        )
        # Load fails because the new card hasn't been authorized yet
        with self.assertRaisesRegex(ValueError, "sanctioned path"):
            with loop.transaction(db) as conn:
                loop.runtime_config(conn)
        # Authorize through the sanctioned path (read config raw, bypassing verify)
        with loop.transaction(db) as conn:
            raw = conn.execute("SELECT data FROM runtime WHERE id=1").fetchone()["data"]
            config = json.loads(raw)
            loaded_card = golem_mod.load_character(card_path, config.get("slug"))
            result = authorize_identity_update(conn, config, loaded_card, actor="system", reason="trauma response")
            self.assertTrue(result["authorized"])
        # Now loading works
        with loop.transaction(db) as conn:
            config = loop.runtime_config(conn)
            self.assertIn("identity_update_audit", config)
            self.assertEqual(config["identity_update_audit"][-1]["reason"], "trauma response")

    def test_cli_identity_update(self):
        import io
        from contextlib import redirect_stdout
        db, card_path = self._make_profile()
        buf = io.StringIO()
        with redirect_stdout(buf):
            loop.main([
                "--characters-dir", str(self.root / "characters"),
                "--character-id", "mira",
                "identity-update", "--actor", "system", "--reason", "character growth",
            ])
        result = json.loads(buf.getvalue())
        self.assertTrue(result["authorized"])

    def test_non_identity_card_edit_allowed(self):
        """Editing a non-identity field should not trigger any hash check."""
        db, card_path = self._make_profile()
        card_path.write_text(
            "name: Mira\ncharacter_id: mira\nbirthday: '2001-11-30'\n"
            "cognitive_bias: Curiosity\nvoice:\n  baseline: warm\nextra_note: hello\n"
        )
        with loop.transaction(db) as conn:
            config = loop.runtime_config(conn)
            self.assertIn("identity_core_hash", config)

    def test_verify_skipped_without_stored_hash(self):
        verify_identity_core({}, {"name": "Anyone"})


if __name__ == "__main__":
    unittest.main()
