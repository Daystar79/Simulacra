"""Regression tests for the 2026-12-26 host-integration bug list (bugs.md #1-#9)."""

import json
import subprocess
import sys
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

import yaml

from scripts import golem  # noqa: F401  (sets up the scripts path)
from scripts import golem_loop
from scripts.golem_loop_modules import reading
from scripts.golem_loop_modules.decision_packet import PacketError
from scripts.golem_loop_modules.projection import intimacy_render

BODY_CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


def _cli(root, *args, payload=None, check=True):
    cmd = [sys.executable, str(golem.ROOT / "scripts/run.py"), "golem", "loop", *args]
    result = subprocess.run(cmd, cwd=root, input=json.dumps(payload) if payload is not None else None,
                            text=True, capture_output=True)
    if check:
        if result.returncode != 0:
            raise AssertionError(f"CLI failed: {result.stderr}")
        return json.loads(result.stdout)
    return result


class TestIntimacyRenderHumanPartner(unittest.TestCase):
    """Bugs #1 and #2: host-declared adult human partners, and the YAML mechanics module."""

    def _profile(self, root, character_id, adult_partners):
        characters = root / "characters"
        card = root / "card.yaml"
        card.write_text(f"name: Talia\ncharacter_id: {character_id}\nage: 30\ncanon_adult: true\n")
        _cli(root, "--characters-dir", "characters", "--character-id", character_id,
             "init", "--card", "card.yaml")
        db = characters / character_id / "runtime.sqlite3"
        if adult_partners is not None:
            with golem_loop.transaction(db) as connection:
                config = golem_loop.runtime_config(connection, character_id)
                config["adult_partners"] = adult_partners
                connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        return db

    def _prepare(self, root, character_id, event):
        return _cli(root, "--characters-dir", "characters", "--character-id", character_id,
                    "prepare", "--event", "-", payload=event)["request"]

    def test_human_operator_partner_declared_adult_gets_explicit_render(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            self._profile(root, "talia_h", ["Robert"])
            event = {"id": "scene", "kind": "incoming", "relationship_target": "Robert",
                     "scene_characters": ["talia_h", "Robert"], "depiction": "explicit"}
            request = self._prepare(root, "talia_h", event)
            self.assertIn("sexual detail is permitted", request["app_render"]["how_far_depiction_may_go"])
            # Bug #2: the structured mechanics module is loaded, not the .md draft.
            self.assertIn("willingness_state_machine", request["app_render"]["guide"])

    def test_undeclared_human_partner_still_falls_back_to_sfw(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            self._profile(root, "talia_h", None)
            event = {"id": "scene", "kind": "incoming", "relationship_target": "Robert",
                     "scene_characters": ["talia_h", "Robert"], "depiction": "explicit"}
            request = self._prepare(root, "talia_h", event)
            self.assertIn("Keep everything non-sexual", request["app_render"]["how_far_depiction_may_go"])

    def test_card_partners_still_need_canon_adult_and_age(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            self._profile(root, "talia_h", ["Robert"])
            characters = root / "characters"
            (characters / "robert" / "character.yaml").parent.mkdir(parents=True, exist_ok=True)
            (characters / "robert" / "character.yaml").write_text(
                "character_id: robert\nage: 17\ncanon_adult: true\n")
            (characters / "robert" / "runtime.sqlite3").write_bytes(b"")
            event = {"id": "scene", "kind": "incoming", "relationship_target": "robert",
                     "scene_characters": ["talia_h", "robert"], "depiction": "explicit"}
            request = self._prepare(root, "talia_h", event)
            self.assertIn("Keep everything non-sexual", request["app_render"]["how_far_depiction_may_go"])

    def test_intimacy_render_unit_level(self):
        request = {
            "event": {"depiction": "explicit", "relationship_target": "Robert",
                      "scene_characters": ["talia_h", "Robert"]},
            "tick": {"golem_meta": {"triggered_rules": ["ADULT_GATE:ELIGIBLE"]},
                     "psychosomatic_snapshot": {"character_id": "talia_h"}},
            "character": {"slug": "talia_h", "card": str(golem.ROOT / "Characters/_template.yaml")},
        }
        # Missing card gate falls back safely even with the human partner declared.
        self.assertEqual(intimacy_render(request, False, ["Robert"])["depiction"], "sfw")


class TestReadingShelfPortability(unittest.TestCase):
    """Bugs #4 and #9: migrated shelf paths degrade gracefully; unknown books are rejected."""

    def _profile(self, directory, library="default"):
        book = Path(directory) / "library" / "tokens.txt"
        book.parent.mkdir(parents=True, exist_ok=True)
        book.write_text(" ".join(f"w{i:03d}" for i in range(250)))
        card = Path(directory) / "character.yaml"
        card.write_text("name: Reader\ncharacter_id: reader_one\nage: 30\ncanon_adult: true\n")
        db = Path(directory) / "runtime.sqlite3"
        start = datetime(2026, 11, 19, 17, tzinfo=timezone.utc)
        golem_loop.initialize_character(db, card, history_at=start.isoformat())
        with golem_loop.transaction(db) as connection:
            config = golem_loop.runtime_config(connection, "reader_one")
            settings = {"books": [{"id": "tokens", "title": "Book of Tokens",
                                   "path": str(book), "chunk_words": 100}]}
            if library == "default":
                settings["library_root"] = str(Path(directory) / "library")
            elif library is not None:
                settings["library_root"] = library
            reading.configure(connection, config, settings, start)
        return db, start

    def _config(self, db):
        with golem_loop.transaction(db) as connection:
            return golem_loop.runtime_config(connection, "reader_one")

    def _turn(self, db, event, decision, at):
        with golem_loop.transaction(db) as connection:
            config = golem_loop.runtime_config(connection)
            golem_loop.enqueue(connection, event, config["history"], at)
            golem_loop.advance(connection, config, at)
            request = golem_loop.pending_request(connection)
            full = {**decision, "id": request["event"]["id"], "character_id": "reader_one",
                    "body_check": BODY_CHECK}
            result = golem_loop.resolve(connection, full, request["tick"]["next_history"], at)
            return request, result

    def test_missing_book_file_degrades_to_warning_instead_of_crashing(self):
        with TemporaryDirectory() as directory:
            db, start = self._profile(directory)
            with golem_loop.transaction(db) as connection:
                config = golem_loop.runtime_config(connection, "reader_one")
                # Simulate a host migration: the stored absolute path no longer exists.
                config["reading"]["books"]["tokens"]["path"] = "/old/workspace/library/nope.txt"
                connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
            payload = reading.shelf_payload(self._config(db))
            self.assertFalse(payload["books"][0]["available"])
            self.assertIn("not found", payload["books"][0]["warning"])
            # A live reading activity also degrades instead of raising FileNotFoundError.
            self._turn(db, {"id": "begin", "kind": "world", "at": start.isoformat()}, {
                "activity": {"op": "start", "id": "reading-1", "kind": "reading", "state": "awake",
                             "duration_seconds": 3600, "data": {"book": "tokens"}},
            }, start)
            next_at = start + timedelta(seconds=1)
            request, _ = self._turn(db, {"id": "next", "kind": "world", "at": next_at.isoformat()}, {}, next_at)
            self.assertTrue(request["reading"]["unavailable"])
            self.assertIn("not found", request["reading"]["warning"])

    def test_migrated_absolute_path_reanchors_onto_library_root(self):
        with TemporaryDirectory() as directory:
            db, start = self._profile(directory)
            with golem_loop.transaction(db) as connection:
                config = golem_loop.runtime_config(connection, "reader_one")
                config["reading"]["books"]["tokens"]["path"] = "/old/workspace/library/tokens.txt"
                # library_root still points at the real directory from configure().
                connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
            payload = reading.shelf_payload(self._config(db))
            self.assertTrue(payload["books"][0]["available"])
            self.assertEqual(payload["books"][0]["words_total"], 250)

    def test_reading_start_with_unknown_book_is_rejected(self):
        with TemporaryDirectory() as directory:
            db, start = self._profile(directory)
            with golem_loop.transaction(db) as connection:
                config = golem_loop.runtime_config(connection)
                golem_loop.enqueue(connection, {"id": "begin", "kind": "world", "at": start.isoformat()},
                                   config["history"], start)
                golem_loop.advance(connection, config, start)
                request = golem_loop.pending_request(connection)
                with self.assertRaisesRegex(ValueError, "reading shelf"):
                    golem_loop.resolve(connection, {
                        "id": request["event"]["id"], "character_id": "reader_one", "body_check": BODY_CHECK,
                        "activity": {"op": "start", "id": "reading-1", "kind": "reading", "state": "awake",
                                     "duration_seconds": 3600, "data": {"book": "no-such-book"}},
                    }, request["tick"]["next_history"], start)


class TestResolveSurface(unittest.TestCase):
    """Bugs #6, #7 and #8: real validation errors, named unknown keys, bodily warnings."""

    def _profile(self, directory):
        card = Path(directory) / "character.yaml"
        card.write_text("name: Mira\ncharacter_id: mira_one\nage: 30\ncanon_adult: true\n")
        db = Path(directory) / "runtime.sqlite3"
        start = datetime(2026, 11, 19, 17, tzinfo=timezone.utc)
        golem_loop.initialize_character(db, card, character_id="mira_one", history_at=start.isoformat())
        return db, start

    def _pending(self, db, start, event=None):
        with golem_loop.transaction(db) as connection:
            config = golem_loop.runtime_config(connection)
            golem_loop.enqueue(connection, event or {"id": "e1", "kind": "world", "at": start.isoformat()},
                               config["history"], start)
            golem_loop.advance(connection, config, start)
            return golem_loop.pending_request(connection)

    def test_unknown_top_level_decision_keys_are_named(self):
        with TemporaryDirectory() as directory:
            db, start = self._profile(directory)
            request = self._pending(db, start)
            with golem_loop.transaction(db) as connection:
                config = golem_loop.runtime_config(connection)
                with self.assertRaises(ValueError) as caught:
                    golem_loop.resolve(connection, {
                        "id": request["event"]["id"], "character_id": "mira_one", "body_check": BODY_CHECK,
                        "relationship_change": {"target": "x"}, "goal_updates": [],
                    }, request["tick"]["next_history"], start)
            self.assertIn("relationship_change", str(caught.exception))
            self.assertIn("goal_updates", str(caught.exception))

    def test_invalid_thermal_contact_surfaces_a_warning(self):
        with TemporaryDirectory() as directory:
            db, start = self._profile(directory)
            request = self._pending(db, start)
            with golem_loop.transaction(db) as connection:
                result = golem_loop.resolve(connection, {
                    "id": request["event"]["id"], "character_id": "mira_one", "body_check": BODY_CHECK,
                    "experience": {"stimulus": {"thermal_contact": "warm", "tactile_contact": -5}},
                }, request["tick"]["next_history"], start)
            warnings = " ".join(result.get("body_feedback_warnings", []))
            self.assertIn("thermal_contact", warnings)
            self.assertIn("tactile_contact", warnings)

    def test_cli_resolve_reports_real_error_not_database_locked(self):
        with TemporaryDirectory() as directory:
            db, start = self._profile(directory)
            self._pending(db, start)
            decision_file = Path(directory) / "decision.json"
            decision_file.write_text(json.dumps({
                "id": "e1", "character_id": "mira_one", "body_check": BODY_CHECK,
                "appraisal": {"unknown_signal": 50},
            }))
            result = _cli(directory, "--db", str(db), "resolve", str(decision_file), check=False)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("Appraisal", result.stderr)
            self.assertNotIn("database is locked", result.stderr)
            # The failure was recorded in the operator queue after rollback.
            with golem_loop.transaction(db) as connection:
                row = connection.execute(
                    "SELECT last_error FROM operator_queue_state WHERE event_id='e1'").fetchone()
            self.assertIsNotNone(row)
            self.assertIn("Appraisal", row["last_error"])

    def test_run_once_accepts_world_inventory(self):
        with TemporaryDirectory() as directory:
            db, start = self._profile(directory)
            inventory = Path(directory) / "world.json"
            inventory.write_text(json.dumps({"tools": [{"id": "lamp", "branch": "read",
                                                        "description": "Turn on the lamp"}],
                                             "observations": ["rain outside"]}))
            _cli(directory, "--db", str(db), "configure-behavior", "-",
                 payload={"interval_seconds": 3600, "capabilities": ["read", "write"], "contacts": {}})
            _cli(directory, "--db", str(db), "enqueue", "-", payload={"id": "e1", "kind": "world"})
            prepared = _cli(directory, "--db", str(db), "run", "--once", "--world", str(inventory))
            self.assertEqual(prepared["status"], "pending")
            request = _cli(directory, "--db", str(db), "pending")
            self.assertEqual(request["world"]["tools"][0]["id"], "lamp")
            self.assertEqual(request["world"]["observations"], ["rain outside"])


if __name__ == "__main__":
    unittest.main()
