from datetime import datetime, timedelta, timezone
import tempfile
import unittest
from pathlib import Path

import yaml

from scripts import golem_loop as loop


class TestGoalEvolution(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.db = root / "character.sqlite"
        self.card = root / "card.yaml"
        self.log = root / "log.yaml"
        self.card.write_text("name: Rowan\nmotivations: {music: {reason: Enjoys playing}}\n"
                             "goals: {perform: {objective: Play in public, motivation: music}}\n")
        self.log.write_text("revision: 1\ngoal_updates: {perform: {progress: Found a venue}}\n")
        loop.initialize_character(self.db, self.card, log=self.log)

    def turn(self, event_id, changes=None, **kwargs):
        requests = []

        def decide(request):
            with loop.transaction(self.db) as conn:
                requests.append(loop.pending_request(conn))
            decision = {"id": event_id, **kwargs}
            if changes is not None:
                decision["goal_events"] = changes
            return decision

        loop.wake_character(self.db, decide, event={"id": event_id, "kind": "world"})
        return requests[0]

    def test_choices_and_goals_carry_across_wakes_and_log_commit(self):
        original = self.card.read_bytes()
        self.turn("busy", {"perform": {"choice": "prevented", "evidence": "Worked the late shift."}})
        request = self.turn("free", {"perform": {"choice": "passed", "evidence": "Spent the afternoon teaching."}})
        self.assertEqual(request["current_goals"]["perform"]["status"], "active")
        request = self.turn("class", {
            "perform": {"status": "dormant", "evidence": "Released the reserved venue."},
            "teach": {"objective": "Start a class", "motivation": "music", "commitment": "tentative",
                      "choice": "pursued", "evidence": "Booked a room for a first lesson."},
        }, experience={"topic": "teaching", "benefit": 80, "cost": 20})
        self.assertEqual(request["goal_evidence"]["perform"]["choices"], {"prevented": 1, "passed": 1})
        self.assertEqual(request["current_goals"]["perform"]["status"], "active")
        request = self.turn("return", {
            "perform": {"status": "active", "evidence": "Accepted a concert invitation."},
            "teach": {"objective": "Teach a full term", "commitment": "central",
                      "evidence": "Signed up for twelve weeks."},
        })
        self.assertIn("teaching", request["expectations"])
        self.assertEqual(request["current_goals"]["perform"]["status"], "dormant")
        self.assertEqual(request["current_goals"]["teach"]["status"], "active")
        request = self.turn("finish", {
            "perform": {"status": "abandoned", "evidence": "Gave up the concert spot."},
            "teach": {"status": "completed", "evidence": "Delivered the last lesson."},
        })
        self.assertEqual(request["current_goals"]["perform"]["status"], "active")
        self.assertEqual(request["current_goals"]["teach"]["commitment"], "central")
        self.assertTrue(loop.commit_goal_updates(self.db))
        self.assertFalse(loop.commit_goal_updates(self.db))
        request = self.turn("later")
        self.assertEqual(request["current_goals"]["perform"], {
            "objective": "Play in public", "motivation": "music", "progress": "Found a venue",
            "status": "abandoned",
        })
        self.assertEqual(request["current_goals"]["teach"]["status"], "completed")
        self.assertEqual(request["current_goals"]["teach"]["motivation"], "music")
        self.assertEqual(self.card.read_bytes(), original)
        self.assertEqual(yaml.safe_load(self.log.read_text())["revision"], 2)

    def test_idle_host_can_pursue_a_goal_without_an_incoming_message(self):
        with loop.transaction(self.db) as connection:
            config = loop.runtime_config(connection)
            config["idle_at"] = 0
            loop.advance(connection, config, datetime.now(timezone.utc))

        def decide(packet):
            context = packet["dynamic_turn"]
            self.assertEqual(context["event"]["kind"], "idle")
            self.assertEqual(packet["static_prefix"]["current_goals"]["perform"]["status"], "active")
            self.assertIn("concrete feasible step", context["goal_guidance"])
            return {
                "id": context["event"]["id"],
                "action": "Practices the opening piece.",
                "goal_events": {"perform": {"choice": "pursued", "progress": "Rehearsed opener",
                                            "evidence": "Practiced the opening piece."}},
            }

        result = loop.wake_character(self.db, decide, split_cache=True, max_events=1)
        self.assertNotIn("reply", result["events"][0])
        observed = self.turn("next")
        self.assertEqual(observed["current_goals"]["perform"]["progress"], "Rehearsed opener")
        self.assertEqual(loop.decision_context(observed)["goal_evidence"]["perform"]["choices"], {"pursued": 1})

    def test_idle_reading_persists_as_a_timed_activity(self):
        start = datetime.now(timezone.utc) - timedelta(hours=1)
        db = self.db.with_name("leisure.sqlite")
        loop.initialize_character(db, self.card, history_at=start.isoformat(), idle_seconds=60)
        with loop.transaction(db) as connection:
            config = loop.runtime_config(connection)
            config["idle_at"] = start.timestamp()
            idle = loop.advance(connection, config, start)
            request = loop.pending_request(connection)
            self.assertIn("read a book", loop.decision_context(request)["goal_guidance"])
            decision = {"id": idle["id"], "action": "Picks up the library book.", "activity": {
                "op": "start", "id": "reading", "kind": "reading", "state": "resting",
                "duration_seconds": 1800, "data": {"book": "the library novel", "starting_point": "chapter 3"},
            }}
            loop.resolve(connection, decision, config["history"], start)

        def finish(request):
            self.assertEqual(request["activity"]["data"]["starting_point"], "chapter 3")
            return {"id": request["event"]["id"], "activity": {"op": "complete", "id": "reading"},
                    "outcome": "Leaves a bookmark at chapter 5."}
        result = loop.wake_character(db, finish, max_events=1)
        self.assertNotIn("reply", result["events"][0])
        with loop.transaction(db) as connection:
            completed = loop.recent_events(connection)[-1]
            self.assertEqual(completed["decision"]["outcome"], "Leaves a bookmark at chapter 5.")
            self.assertNotIn("goal_evidence", loop.runtime_config(connection))

    def test_motivation_and_elapsed_scene_time_survive_background_turns(self):
        start = datetime.now(timezone.utc) - timedelta(days=5)
        db = self.db.with_name("timeline.sqlite")
        loop.initialize_character(db, self.card, history_at=start.isoformat())

        def turn(name, day, kind, decision):
            seen = []
            def decide(packet):
                seen.append(packet)
                return {"id": name, **decision}
            at = (start + timedelta(days=day)).isoformat()
            loop.wake_character(db, decide, max_events=1,
                                event={"id": name, "at": at, "kind": kind})
            return seen[0]

        first = turn("conversation", 0, "incoming", {
            "motivation_events": {"music": {"strength": 30, "status": "dormant",
                                            "evidence": "Realized performing had begun to feel like an obligation."}},
            "goal_events": {"perform": {"status": "dormant", "evidence": "Decided to take a break."}},
        })
        self.assertNotIn("seconds_since_last_incoming", first["scene_time"])
        day_two = turn("reflect", 2, "world", {})
        self.assertEqual(day_two["scene_time"], {"elapsed_seconds": 172800, "seconds_since_last_incoming": 172800})
        self.assertEqual(day_two["motivations"]["music"],
                         {"reason": "Enjoys playing", "strength": 30, "status": "dormant"})
        self.assertEqual(day_two["motivation_evidence"]["music"]["at"], start.isoformat())
        self.assertEqual(day_two["current_goals"]["perform"]["status"], "dormant")
        day_three = turn("return", 3, "incoming", {})
        self.assertEqual(day_three["scene_time"], {"elapsed_seconds": 86400, "seconds_since_last_incoming": 259200})

    def test_returning_speaker_sees_own_gap_despite_intervening_turns(self):
        start = datetime.now(timezone.utc) - timedelta(days=1)
        db = self.db.with_name("contact.sqlite")
        loop.initialize_character(db, self.card, history_at=start.isoformat())

        def turn(event_id, minutes, kind, **fields):
            seen = []
            def decide(packet):
                seen.append(packet["dynamic_turn"])
                return {"id": event_id}
            loop.wake_character(db, decide, max_events=1, split_cache=True,
                                event={"id": event_id, "kind": kind,
                                       "at": (start + timedelta(minutes=minutes)).isoformat(), **fields})
            return seen[0]

        first = turn("confidence", 0, "incoming", topic="confidence",
                     stimulus={"caller_or_target": " Ari ", "appraisal": {"unease": 80}})
        self.assertNotIn("previous_contact", first["scene_time"])
        turn("practice", 110, "world")
        turn("visitor", 119, "incoming", relationship_target="Nia")
        resumed = turn("return", 121, "incoming", relationship_target="Ari")
        self.assertEqual(resumed["scene_time"]["elapsed_seconds"], 120)
        self.assertEqual(resumed["scene_time"]["seconds_since_last_incoming"], 120)
        self.assertEqual(resumed["scene_time"]["previous_contact"], {
            "event_id": "confidence", "at": start.isoformat(), "elapsed_seconds": 7260, "topic": "confidence",
        })
        self.assertFalse(any(item["id"] == "confidence" for item in resumed["recent"]))
        self.assertIn("acknowledge the pause", resumed["reply_guidance"]["continuity"])
        anonymous = turn("anonymous", 122, "incoming")
        self.assertNotIn("previous_contact", anonymous["scene_time"])

    def test_invalid_goal_rolls_back_and_replayed_decision_counts_once(self):
        with self.assertRaisesRegex(ValueError, "objective"):
            self.turn("try", {
                "perform": {"choice": "pursued", "evidence": "Rehearsed."},
                "typo": {"status": "completed", "evidence": "Finished."},
            })
        decision = {"id": "try", "goal_events": {"perform": {"choice": "pursued", "evidence": "Rehearsed."}}}
        loop.wake_character(self.db, lambda _: decision)
        with loop.transaction(self.db) as connection:
            config = loop.runtime_config(connection)
            self.assertEqual(config["goal_evidence"]["perform"]["choices"], {"pursued": 1})
            self.assertFalse(loop.resolve(connection, decision, config["history"], None)["resolved"])
