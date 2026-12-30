"""Durable character state lives in the runtime database, not the YAML log.

The card holds authored identity; everything that can change (evolved snapshot,
memories, relational baselines, goal updates) is stored in durable_state and
seeded once from a legacy YAML log.
"""

import json
import sqlite3
import tempfile
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path

import yaml

from scripts import golem_loop as loop


class TestDurableState(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        self.db = root / "state.db"
        self.card = root / "card.yaml"
        self.log = root / "log.yaml"
        self.card.write_text("name: Mira\ncharacter_id: mira\nage: 30\n"
                             "goals: {study: {objective: Learn the stars}}\n", encoding="utf-8")
        self.log.write_text(yaml.safe_dump({
            "character_id": "mira", "revision": 3,
            "snapshot": {"bias_strength": 72},
            "memories": {"detailed": [{"id": "m1", "summary": "An old ferry", "cues": ["water"]}]},
            "goal_updates": {"study": {"progress": "Read half the atlas"}},
        }), encoding="utf-8")
        self.start = datetime(2026, 11, 20, 9, 0, tzinfo=timezone.utc)
        loop.initialize_character(self.db, self.card, log=self.log, history_at=self.start.isoformat())

    def durable(self):
        with loop.transaction(self.db) as connection:
            return loop.load_durable(connection)

    def decide(self, request):
        return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                "id": request["event"]["id"]}

    def test_yaml_log_is_imported_once_and_left_untouched(self):
        durable = self.durable()
        self.assertEqual(durable["revision"], 3)
        self.assertEqual(durable["snapshot"]["bias_strength"], 72)
        self.assertEqual(durable["memories"]["detailed"][0]["id"], "m1")
        # The YAML file keeps its original bytes; the database is authoritative.
        self.assertIn("bias_strength: 72", self.log.read_text(encoding="utf-8"))

    def test_database_durable_wins_over_later_yaml_edits(self):
        self.log.write_text(yaml.safe_dump({"character_id": "mira", "snapshot": {"bias_strength": 99}}),
                            encoding="utf-8")
        seen = []
        loop.wake_character(self.db, lambda req: seen.append(req) or self.decide(req), max_events=1,
                            event={"id": "e1", "kind": "incoming", "at": self.start.isoformat()})
        with loop.transaction(self.db) as connection:
            state, _, durable = loop.load_cached_character(loop.runtime_config(connection), connection)
        self.assertEqual(state["bias_strength"], 72)
        self.assertEqual(durable["snapshot"]["bias_strength"], 72)

    def test_remember_writes_durable_in_database(self):
        memory = {"id": "mem_stars", "kind": "detailed", "summary": "Mira learned a constellation.",
                  "reason": "Asked about the sky", "cues": ["stars"]}
        with loop.transaction(self.db) as connection:
            config = loop.runtime_config(connection)
            saved = loop.load_durable(connection)
        from golem_memory import add_memory
        self.assertTrue(add_memory(saved, memory))
        with loop.transaction(self.db) as connection:
            loop.save_durable(connection, saved)
        durable = self.durable()
        self.assertEqual(durable["memories"]["detailed"][-1]["id"], "mem_stars")
        self.assertNotIn("mem_stars", self.log.read_text(encoding="utf-8"))

    def test_goal_updates_merge_into_database_durable(self):
        with loop.transaction(self.db) as connection:
            config = loop.runtime_config(connection)
            config["goal_changes"] = {"study": {"status": "completed"}}
            connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        self.assertTrue(loop.commit_goal_updates(self.db))
        self.assertFalse(loop.commit_goal_updates(self.db))
        durable = self.durable()
        self.assertEqual(durable["goal_updates"]["study"]["status"], "completed")
        self.assertEqual(durable["goal_updates"]["study"]["progress"], "Read half the atlas")
        self.assertEqual(durable["revision"], 4)
        with loop.transaction(self.db) as connection:
            self.assertNotIn("goal_changes", loop.runtime_config(connection))

    def test_mirror_memories_durable_is_idempotent_and_bumps_revision(self):
        entry = {"id": "walk", "kind": "detailed", "summary": "Walked in the rain",
                 "reason": "It started raining", "cues": ["rain"]}
        with loop.transaction(self.db) as connection:
            self.assertTrue(loop.mirror_memories_durable(connection, [entry], "mira"))
            self.assertFalse(loop.mirror_memories_durable(connection, [entry], "mira"))
        durable = self.durable()
        self.assertEqual(durable["revision"], 4)
        self.assertEqual(durable["memories"]["detailed"][-1]["id"], "walk")

    def test_database_compacts_periodically(self):
        def decide(request):
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                    "id": request["event"]["id"], "reply": "Ok."}

        loop.wake_character(self.db, decide,
                            event={"id": "e1", "kind": "incoming", "at": self.start.isoformat()})
        # One hour later: inside the 48h interval, nothing is archived.
        loop.wake_character(self.db, decide, event={
            "id": "e2", "kind": "incoming", "at": (self.start + timedelta(hours=1)).isoformat()})
        with loop.transaction(self.db) as connection:
            config = loop.runtime_config(connection)
            self.assertEqual(config["last_compaction"]["archived"], 0)
            self.assertEqual(connection.execute("SELECT count(*) FROM request_archive").fetchone()[0], 0)
        # 49 hours in: resolved requests are archived and slimmed.
        loop.wake_character(self.db, decide, event={
            "id": "e3", "kind": "incoming", "at": (self.start + timedelta(hours=49)).isoformat()})
        with loop.transaction(self.db) as connection:
            config = loop.runtime_config(connection)
            self.assertEqual(config["last_compaction"]["archived"], 2)
            self.assertEqual(connection.execute("SELECT count(*) FROM request_archive").fetchone()[0], 2)
            row = connection.execute("SELECT request FROM events WHERE id='e1'").fetchone()[0]
            self.assertNotIn('"tick"', row)
        # One hour after compaction: the interval gates a re-run.
        loop.wake_character(self.db, decide, event={
            "id": "e4", "kind": "incoming", "at": (self.start + timedelta(hours=50)).isoformat()})
        with loop.transaction(self.db) as connection:
            config = loop.runtime_config(connection)
            self.assertEqual(config["last_compaction"]["archived"], 2)
            self.assertEqual(connection.execute("SELECT count(*) FROM request_archive").fetchone()[0], 2)

    def test_autonomous_timer_fires_with_real_capabilities_by_default(self):
        # The wake-time character_id route (what hosts like Selene use) seeds
        # behavior settings; the default capability list must include real
        # activities, not just internal ones, or the timer fires but can
        # never produce a visible action.
        db = self.db.with_name("behavior.db")
        loop.initialize_character(db, self.card, history_at=self.start.isoformat(), idle_seconds=60)
        now = datetime.now(timezone.utc)

        def decide(request):
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                    "id": request["event"]["id"], "character_id": "mira"}

        loop.wake_character(db, decide, character_id="mira", max_events=3)
        with loop.transaction(db) as connection:
            config = loop.runtime_config(connection, character_id="mira")
            self.assertIn("behavior_settings", config)
            self.assertIn("read", config["behavior_settings"]["capabilities"])
            self.assertNotIn("contact", config["behavior_settings"]["capabilities"])
            self.assertIsNotNone(config.get("behavior_due_at"))
            # Force the timer overdue; an advance with no queued events must
            # prepare a behavior_timer turn, not just an idle one.
            config["behavior_due_at"] = (now - timedelta(seconds=10)).timestamp()
            config["idle_at"] = (now + timedelta(hours=5)).timestamp()
            loop.advance(connection, config, now)
            pending = loop.pending_request(connection)
            self.assertEqual(pending["event"].get("trigger"), "behavior_timer")
            possibilities = pending["behavior_context"]["possibilities"]
            available = {p["id"] for p in possibilities if p["available"]}
            self.assertIn("read", available)

    def test_migrate_backfills_legacy_empty_capabilities(self):
        # A runtime seeded before the default change carries capabilities: []
        # with no contacts; `migrate` fills in the full list. A plain read
        # must not mutate the database, so only the explicit command backfills.
        from argparse import Namespace
        db = self.db.with_name("legacy.db")
        loop.initialize_character(db, self.card, history_at=self.start.isoformat(), idle_seconds=60)
        with loop.transaction(db) as connection:
            config = loop.runtime_config(connection, character_id="mira")
            config["behavior_settings"]["capabilities"] = []
            connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        with loop.transaction(db) as connection:
            before = connection.execute("SELECT data FROM runtime WHERE id=1").fetchone()[0]
            loop.runtime_config(connection, character_id="mira")
            self.assertEqual(connection.execute("SELECT data FROM runtime WHERE id=1").fetchone()[0], before)
        loop.execute(db, Namespace(command="migrate", character_id="mira"))
        with loop.transaction(db) as connection:
            config = loop.runtime_config(connection, character_id="mira")
            self.assertIn("read", config["behavior_settings"]["capabilities"])
        # A config with contacts (or a nonempty list) is left alone.
        with loop.transaction(db) as connection:
            config = loop.runtime_config(connection, character_id="mira")
            config["behavior_settings"] = {"interval_seconds": 600,
                                           "capabilities": [],
                                           "contacts": {"bob": {"channel": "letter"}}}
            connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        loop.execute(db, Namespace(command="migrate", character_id="mira"))
        with loop.transaction(db) as connection:
            config = loop.runtime_config(connection, character_id="mira")
            self.assertEqual(config["behavior_settings"]["capabilities"], [])

    def test_wrong_character_durable_rejected(self):
        with loop.transaction(self.db) as connection:
            with self.assertRaises(ValueError):
                loop.mirror_memories_durable(connection, [{"id": "x", "summary": "s", "cues": ["c"]}], "selene")
            with self.assertRaises(ValueError):
                loop.merge_goal_updates_durable(connection, {"g": {"status": "active"}}, "selene")


if __name__ == "__main__":
    unittest.main()
