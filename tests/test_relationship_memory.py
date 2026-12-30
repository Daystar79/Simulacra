import json
import tempfile
import unittest
from pathlib import Path

from scripts import golem_loop as loop


class TestRelationshipMemory(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.card = root / "shared.yaml"
        self.card.write_text("name: Jo\nrelationships:\n"
                             "  - {other: a, dynamic: old friends}\n"
                             "  - {other: b, notes: met at work}\n")
        self.log = root / "shared_log.yaml"
        self.log.write_text("relational_baselines:\n  a: {emotional_safety: 70}\n")
        self.db = root / "one.sqlite3"
        loop.initialize_character(self.db, self.card, log=self.log)

    def turn(self, event_id, speaker=None, change=None, db=None):
        seen = []
        def decide(request):
            seen.append(request)
            decision = {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"]}
            if change:
                decision["experience"] = {"relationship_change": change}
            return decision
        loop.wake_character(db or self.db, decide, actor_id=speaker,
                            event={"id": event_id, "kind": "incoming"})
        return seen

    def test_two_speakers_two_databases_and_delivery_retry(self):
        first, = self.turn("first", "a", {"delta": {"emotional_safety": -21}})
        self.assertEqual(first["relationship_state"]["where_it_is_now"]["emotional_safety"], 70)
        self.assertEqual(first["relationship_state"]["what_you_know_about_this_bond"], {"dynamic": "old friends"})
        self.assertIn("trusted colleague", first["reply_guidance"]["relationship"])
        self.assertIn("experience.relationship_change.delta", first["reply_guidance"]["relationship_update"])
        self.assertEqual(self.turn("first", "a"), [])
        with self.assertRaisesRegex(ValueError, "different contents"):
            self.turn("first", "b")

        second, = self.turn("second", "b")
        self.assertEqual(second["relationship_state"]["person"], "b")
        self.assertEqual(second["relationship_state"]["where_it_is_now"], {})
        self.assertEqual(second["relationship_state"]["what_you_know_about_this_bond"], {"notes": "met at work"})
        self.assertEqual(second["recent"][0]["relationship_target"], "a")
        self.turn("earn-trust", "b", {"delta": {"trust": 3}})
        earned, = self.turn("earned", "b")
        self.assertEqual(earned["relationship_state"]["where_it_is_now"]["trust"], 3)
        self.assertEqual(earned["relational_vectors"]["b"]["emotional_safety"], 3)
        third, = self.turn("third", "a")
        self.assertEqual(third["relational_vectors"]["a"]["emotional_safety"], 49)

        other_db = self.db.with_name("two.sqlite3")
        loop.initialize_character(other_db, self.card, log=self.log)
        other, = self.turn("third", "a", db=other_db)
        self.assertEqual(other["relational_vectors"]["a"]["emotional_safety"], 70)
        anonymous, = self.turn("anon")
        self.assertNotIn("relationship_state", anonymous)

    def test_wrong_target_rolls_back_and_pending_decision_can_resume(self):
        with self.assertRaisesRegex(ValueError, "current speaker"):
            self.turn("pending", "a", {"target": "b", "delta": {"trust": -30}})
        with loop.transaction(self.db) as connection:
            self.assertEqual(connection.execute("SELECT COUNT(*) FROM relationships").fetchone()[0], 0)
        self.turn("pending", "a", {"delta": {"trust": -10}})
        after, = self.turn("after", "a")
        self.assertEqual(after["relational_vectors"]["a"]["emotional_safety"], 60)
        with loop.transaction(self.db) as connection:
            rows = connection.execute("SELECT target,data FROM relationships").fetchall()
        self.assertEqual([(row[0], json.loads(row[1])["values"]["trust"]) for row in rows], [("a", 60)])

    def test_cli_prepare_actor_id_fills_relationship_target(self):
        from argparse import Namespace
        event_file = self.db.with_name("event.json")
        event_file.write_text(json.dumps({"id": "cli-1", "kind": "incoming", "context": "hi"}))
        packet = loop.execute(self.db, Namespace(command="prepare", event=event_file, actor_id="a"))
        request = packet["request"]
        self.assertEqual(request["event"]["relationship_target"], "a")
        self.assertEqual(request["relationship_state"]["person"], "a")
        self.assertIn("experience.relationship_change.delta", request["reply_guidance"]["relationship_update"])
        with loop.transaction(self.db) as connection:
            saved = json.loads(connection.execute(
                "SELECT input FROM events WHERE id='cli-1'").fetchone()[0])
        self.assertEqual(saved["relationship_target"], "a")
        other = self.db.with_name("event2.json")
        other.write_text(json.dumps({"id": "cli-2", "kind": "incoming", "context": "hi again"}))
        loop.execute(self.db, Namespace(command="enqueue", event=other, actor_id=None))
        with loop.transaction(self.db) as connection:
            saved = json.loads(connection.execute(
                "SELECT input FROM events WHERE id='cli-2'").fetchone()[0])
        self.assertNotIn("relationship_target", saved)

    def test_embedded_records_migrate_intact_and_clear_on_deletion(self):
        legacy = {"baseline": {"trust": 80}, "values": {"trust": 62},
                  "drift_per_day": {"trust": 0.5}, "updated_at": "2025-01-01T00:00:00+00:00"}
        with loop.transaction(self.db) as connection:
            config = loop.runtime_config(connection)
            config.pop("relationship_store_version")
            config["relationships"] = {"a": legacy, "b": legacy}
            connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
            connection.execute("DROP TABLE relationships")
        for _ in range(2):
            with loop.transaction(self.db) as connection:
                self.assertNotIn("relationships", loop.runtime_config(connection))
                rows = connection.execute("SELECT target,data FROM relationships").fetchall()
                self.assertEqual({key: json.loads(value) for key, value in rows}, {"a": legacy, "b": legacy})
        with loop.transaction(self.db) as connection:
            connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps({"lifecycle": "deleted"}),))
            self.assertEqual(loop.runtime_config(connection), {"lifecycle": "deleted"})
            self.assertEqual(connection.execute("SELECT COUNT(*) FROM relationships").fetchone()[0], 0)
