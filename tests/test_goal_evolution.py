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
            decision = {"id": event_id, "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, **kwargs}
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
        with loop.transaction(self.db) as connection:
            self.assertEqual(loop.load_durable(connection)["revision"], 2)

    def test_idle_host_can_pursue_a_goal_without_an_incoming_message(self):
        with loop.transaction(self.db) as connection:
            config = loop.runtime_config(connection)
            config["idle_at"] = 0
            loop.advance(connection, config, datetime.now(timezone.utc))

        def decide(packet):
            context = packet["dynamic_turn"]
            self.assertEqual(context["event"]["what_this_turn_is"], "This is your own time. Nobody new has arrived, and the moment is yours to spend or leave quiet.")
            self.assertEqual(packet["static_prefix"]["current_goals"]["perform"]["where_it_stands"], "You're working on this.")
            self.assertIn("concrete feasible step", context["goal_guidance"])
            return {
                "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, 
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
            context = loop.decision_context(request)
            self.assertEqual(context["event"]["what_this_turn_is"], "This is your own time. Nobody new has arrived, and the moment is yours to spend or leave quiet.")
            self.assertEqual(context["body"]["activity"], "awake")
            self.assertIn("awake or resting for daytime downtime", context["goal_guidance"])
            self.assertIn("read a book", context["goal_guidance"])
            decision = {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": idle["id"], "action": "Picks up the library book.", "activity": {
                "op": "start", "id": "reading", "kind": "reading", "state": "resting",
                "duration_seconds": 1800, "data": {"book": "the library novel", "starting_point": "chapter 3", "topic": "Reading", "expected_outcome": "Reach chapter 4 without interruption.",
                         "expectation": {"benefit": 60, "cost": 20}},
            }}
            loop.resolve(connection, decision, config["history"], start)

        with self.assertRaisesRegex(ValueError, "due activity decision"):
            loop.wake_character(db, lambda request: {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"]}, max_events=1)

        def finish(request):
            self.assertEqual(request["activity"]["data"]["starting_point"], "chapter 3")
            self.assertIn("for the same activity ID", request["goal_guidance"])
            self.assertEqual(request["event"]["topic"], "reading")
            self.assertIn("Picks up the library book.", request["event"]["context"])
            self.assertIn("Reach chapter 4 without interruption.", request["event"]["context"])
            self.assertEqual(request["situational_expectations"]["reading"], {"benefit": 60, "cost": 20})
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"], "activity": {"op": "complete", "id": "reading"},
                    "outcome": "Leaves a bookmark at chapter 5.", "experience": {"benefit": 80, "cost": 4},
                    "plans": [{"id": "read-later", "topic": "reading",
                               "at": (start + timedelta(minutes=45)).isoformat()}]}
        result = loop.wake_character(db, finish, max_events=1)
        self.assertNotIn("reply", result["events"][0])
        with loop.transaction(db) as connection:
            completed = loop.recent_events(connection)[-1]
            self.assertEqual(completed["decision"]["outcome"], "Leaves a bookmark at chapter 5.")
            self.assertNotIn("goal_evidence", loop.runtime_config(connection))
            assessment = completed["assessment"]
            self.assertEqual(assessment["forecast"], {"benefit": 60, "cost": 20})
            self.assertEqual(assessment["planned_action"], "Picks up the library book.")
            self.assertEqual(assessment["expected_outcome"], "Reach chapter 4 without interruption.")
            self.assertEqual(assessment["outcome"], "Leaves a bookmark at chapter 5.")
            self.assertEqual(assessment["forecast_error"], {"benefit": 20, "cost": -16})

        def follow_up(request):
            self.assertEqual(request["event"]["context"], "Leaves a bookmark at chapter 5.")
            self.assertEqual(request["situational_expectations"]["reading"], {"benefit": 65, "cost": 16})
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"]}
        loop.wake_character(db, follow_up, max_events=1)

    def test_idle_reflection_revisits_a_memory_with_new_evidence(self):
        start = datetime.now(timezone.utc) - timedelta(days=2)
        db = self.db.with_name("reflect.sqlite")
        log = self.log.with_name("reflect.yaml")
        old = {"id": "missed-rehearsal", "summary": "I took the missed rehearsal as a rejection.",
               "reason": "Remembered it after the concert", "cues": ["rehearsal"]}
        log.write_text(yaml.safe_dump({"memories": {"detailed": [old]}}), encoding="utf-8")
        loop.initialize_character(db, self.card, log=log, history_at=start.isoformat(), idle_seconds=60)
        loop.wake_character(db, lambda request: {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"]}, max_events=1,
                            event={"id": "explanation", "kind": "incoming", "at": start.isoformat(),
                                   "text": "The bridge closed before rehearsal. I couldn't get across."})
        with loop.transaction(db) as connection:
            config = loop.runtime_config(connection)
            config["idle_at"] = start.timestamp()
            loop.advance(connection, config, start + timedelta(minutes=1))

        def reflect(packet):
            request = packet["dynamic_turn"]
            self.assertEqual(request["event"]["what_this_turn_is"], "This is your own time. Nobody new has arrived, and the moment is yours to spend or leave quiet.")
            self.assertIn("missed-rehearsal", {item["id"] for item in request["recalled_memories"]})
            self.assertIn("explanation", {item["id"] for item in request["recent"]})
            self.assertIn("separate remember entry", request["goal_guidance"])
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"], "remember": {
                "id": "rehearsal-reconsidered", "summary": "The absence may have been about the closed bridge.",
                "reason": "Revisited missed-rehearsal after explanation.", "cues": ["rehearsal"],
            }}

        result = loop.wake_character(db, reflect, max_events=1, split_cache=True)
        self.assertNotIn("reply", result["events"][0])
        with loop.transaction(db) as connection:
            memories = loop.load_durable(connection)["memories"]["detailed"]
        self.assertEqual(memories[0], old)
        self.assertEqual(memories[1]["id"], "rehearsal-reconsidered")
        with loop.transaction(db) as connection:
            config = loop.runtime_config(connection)
            config["idle_at"] = start.timestamp()
            loop.advance(connection, config, start + timedelta(minutes=2))
            self.assertNotIn("recalled_memories", loop.pending_request(connection))

    def test_motivation_and_elapsed_scene_time_survive_background_turns(self):
        start = datetime.now(timezone.utc) - timedelta(days=5)
        db = self.db.with_name("timeline.sqlite")
        loop.initialize_character(db, self.card, history_at=start.isoformat())

        def turn(name, day, kind, decision):
            seen = []
            def decide(packet):
                seen.append(packet)
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": name, **decision}
            at = (start + timedelta(days=day)).isoformat()
            loop.wake_character(db, decide, max_events=1,
                                event={"id": name, "at": at, "kind": kind})
            return seen[0]

        first = turn("conversation", 0, "incoming", {
            "motivation_events": {"music": {"strength": 30, "status": "dormant",
                                            "evidence": "Realized performing had begun to feel like an obligation."}},
            "goal_events": {"perform": {"status": "dormant", "evidence": "Decided to take a break."}},
        })
        self.assertNotIn("seconds_since_someone_last_spoke", first["scene_time"])
        day_two = turn("reflect", 2, "world", {})
        self.assertEqual(day_two["scene_time"]["elapsed_seconds"], 172800)
        self.assertEqual(day_two["scene_time"]["seconds_since_someone_last_spoke"], 172800)
        self.assertEqual(day_two["scene_time"]["elapsed"], "2 days")
        self.assertEqual(day_two["scene_time"]["since_someone_last_spoke"], "2 days")
        self.assertEqual(day_two["scene_time"]["how_time_is_moving_for_you"], 1.0)
        self.assertEqual(day_two["scene_time"]["how_long_it_felt"], "2 days")
        self.assertEqual(day_two["motivations"]["music"],
                         {"reason": "Enjoys playing", "strength": 30, "where_it_stands": "This is quiet in you just now, not gone."})
        self.assertEqual(day_two["motivation_evidence"]["music"]["at"], start.isoformat())
        self.assertIn("resting", day_two["current_goals"]["perform"]["where_it_stands"])
        day_three = turn("return", 3, "incoming", {})
        self.assertEqual(day_three["scene_time"]["elapsed_seconds"], 86400)
        self.assertEqual(day_three["scene_time"]["seconds_since_someone_last_spoke"], 259200)
        self.assertEqual(day_three["scene_time"]["elapsed"], "about a day")
        self.assertEqual(day_three["scene_time"]["since_someone_last_spoke"], "3 days")

    def test_returning_speaker_sees_own_gap_despite_intervening_turns(self):
        start = datetime.now(timezone.utc) - timedelta(days=1)
        db = self.db.with_name("contact.sqlite")
        loop.initialize_character(db, self.card, history_at=start.isoformat())

        def turn(event_id, minutes, kind, **fields):
            seen = []
            def decide(packet):
                seen.append(packet["dynamic_turn"])
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": event_id}
            loop.wake_character(db, decide, max_events=1, split_cache=True,
                                event={"id": event_id, "kind": kind,
                                       "at": (start + timedelta(minutes=minutes)).isoformat(), **fields})
            return seen[0]

        first = turn("confidence", 0, "incoming", topic="confidence",
                     stimulus={"caller_or_target": " Ari ", "appraisal": {"unease": 80}})
        self.assertNotIn("last_time_with_this_person", first["scene_time"])
        turn("practice", 110, "world")
        turn("visitor", 119, "incoming", relationship_target="Nia")
        resumed = turn("return", 121, "incoming", relationship_target="Ari")
        self.assertEqual(resumed["scene_time"]["elapsed_seconds"], 120)
        self.assertEqual(resumed["scene_time"]["elapsed"], "2 minutes")
        self.assertEqual(resumed["scene_time"]["seconds_since_someone_last_spoke"], 120)
        self.assertEqual(resumed["scene_time"]["last_time_with_this_person"], {
            "at": start.isoformat(), "elapsed_seconds": 7260,
            "elapsed": "2 hours", "how_long_it_felt": "2 hours", "topic": "confidence",
        })
        self.assertFalse(any(item["id"] == "confidence" for item in resumed["recent"]))
        self.assertIn("acknowledge the pause", resumed["reply_guidance"]["continuity"])
        anonymous = turn("anonymous", 122, "incoming")
        self.assertNotIn("last_time_with_this_person", anonymous["scene_time"])

    def test_card_timezone_puts_a_local_wall_clock_in_scene_time(self):
        # 2026-12-25T02:27:46Z is Thursday 6:27 PM in Los Angeles. Gaps
        # alone read "moments" for a rapid batch; the packet must also say
        # what time of day it is where the character lives.
        card = self.card.with_name("clock-card.yaml")
        card.write_text("name: Rowan\ntimezone: America/Los_Angeles\n")
        db = self.db.with_name("clock.sqlite")
        start = datetime(2026, 12, 25, 2, 27, 46, tzinfo=timezone.utc)
        loop.initialize_character(db, card, history_at=start.isoformat())

        def turn(event_id, seconds):
            seen = []

            def decide(packet):
                seen.append(packet["dynamic_turn"])
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                        "id": event_id}

            loop.wake_character(
                db, decide, max_events=1, split_cache=True,
                event={"id": event_id, "kind": "incoming",
                       "at": (start + timedelta(seconds=seconds)).isoformat(),
                       "text": "A photo of the tree."})
            return seen[0]

        first = turn("tree-photo", 0)
        self.assertEqual(first["scene_time"]["now_where_you_are"],
                         "2026-12-24T18:27:46-08:00")
        self.assertEqual(first["scene_time"]["weekday"], "Thursday")
        self.assertEqual(first["scene_time"]["date"], "2026-12-24")
        self.assertEqual(first["scene_time"]["time"], "6:27 PM")
        self.assertEqual(first["scene_time"]["timezone"], "America/Los_Angeles")
        self.assertEqual(first["scene_time"]["part_of_day"], "evening")
        self.assertIn("depict an earlier moment", first["reply_guidance"]["clock"])

        rapid = turn("desk-photo", 38)
        self.assertEqual(rapid["scene_time"]["time"], "6:28 PM")
        self.assertEqual(rapid["scene_time"]["part_of_day"], "evening")
        self.assertEqual(rapid["scene_time"]["since_someone_last_spoke"], "moments")

    def test_unknown_card_timezone_fails_loudly_instead_of_dropping_the_clock(self):
        from scripts import golem_time
        with self.assertRaisesRegex(ValueError, "unknown timezone"):
            golem_time.local_clock(
                datetime(2026, 12, 25, tzinfo=timezone.utc), "Not/A_Zone")

    def test_remember_entry_repaired_through_real_wake(self):
        # Alias keys and unknown keys in a remember entry are repaired by the
        # loop; the memory lands with canonical fields.
        self.turn("mem1", remember=[{"memory_id": "m1", "type": "footnote",
                                     "text": "Met a stranger at the market.", "tags": ["market"],
                                     "junk": True}])
        with loop.transaction(self.db) as connection:
            row = connection.execute(
                "SELECT summary FROM recall_cards WHERE id='m1'").fetchone()
            self.assertIsNotNone(row, "memory was stored")
            self.assertEqual(row["summary"], "Met a stranger at the market.")
            cues = connection.execute(
                "SELECT cue FROM memory_cues WHERE memory_id='m1'").fetchall()
            self.assertIn("market", [c["cue"] for c in cues])

    def test_invalid_goal_rolls_back_and_replayed_decision_counts_once(self):
        with self.assertRaisesRegex(ValueError, "objective"):
            self.turn("try", {
                "perform": {"choice": "pursued", "evidence": "Rehearsed."},
                "typo": {"status": "completed", "evidence": "Finished."},
            })
        decision = {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "try", "goal_events": {"perform": {"choice": "pursued", "evidence": "Rehearsed."}}}
        loop.wake_character(self.db, lambda _: decision)
        with loop.transaction(self.db) as connection:
            config = loop.runtime_config(connection)
            self.assertEqual(config["goal_evidence"]["perform"]["choices"], {"pursued": 1})
            self.assertFalse(loop.resolve(connection, decision, config["history"], None)["resolved"])


class TestEventEntryRepair(unittest.TestCase):
    """Tolerant structural repair of goal_events/motivation_events entries,
    mirroring the Rust host's repair mode: aliases mapped, unknown keys
    dropped, strength coerced; semantics still validated strictly afterwards."""

    def _request(self):
        return {"at": "2026-12-20T10:00:00+00:00", "event": {"id": "e1"},
                "motivations": {"belonging": {"strength": 50}},
                "current_goals": {"perform": {"objective": "Play in public"}}}

    def test_motivation_entry_repaired_from_aliases_and_dropped_keys(self):
        from scripts import goal_evolution
        config = {}
        goal_evolution.record_motivation_events(config, self._request(), {
            "belonging": {"evidence": "she texted first", "why": "it mattered", "level": 72.5, "junk": True},
        })
        change = config["motivation_changes"]["belonging"]
        self.assertEqual(change["reason"], "it mattered")
        self.assertEqual(change["strength"], 72)  # float coerced half-even, clamped 0..100
        self.assertNotIn("junk", change)
        self.assertEqual(config["motivation_evidence"]["belonging"]["evidence"], "she texted first")

    def test_motivation_entry_missing_meaning_still_raises(self):
        from scripts import goal_evolution
        with self.assertRaisesRegex(ValueError, "evidence"):
            goal_evolution.record_motivation_events(config := {}, self._request(),
                                                   {"belonging": {"whatever": "x"}})

    def test_goal_entry_repaired_and_new_goal_still_needs_objective(self):
        from scripts import goal_evolution
        config = {}
        goal_evolution.record_goal_events(config, self._request(), {
            "perform": {"note": "venue booked", "target": "Play in public at the café", "mystery": 1},
        })
        change = config["goal_changes"]["perform"]
        self.assertEqual(change["objective"], "Play in public at the café")
        self.assertNotIn("mystery", change)
        with self.assertRaisesRegex(ValueError, "objective"):
            goal_evolution.record_goal_events({}, self._request(), {
                "brand_new": {"evidence": "felt like it", "status": "active"},
            })


class TestRememberEntryRepair(unittest.TestCase):
    """remember entries get the same tolerant structural repair as goal and
    motivation events (mirrors the Rust host): aliases mapped, unknown keys
    dropped, missing meaning still a specific error."""

    def _resolve_remember(self, remember):
        from scripts.golem_loop_modules import lifecycle
        import inspect
        # drive just the remember validation block via resolve on a minimal
        # staged request is heavy; call the repair helper directly and then the
        # resolve path through a real wake below in the integration test.
        from scripts import goal_evolution
        valid = {"id", "kind", "summary", "reason", "cues", "at",
                 "emotional_intensity", "physical_intensity", "remember_by_choice"}
        aliases = {"text": "summary", "content": "summary", "note": "summary",
                   "memory": "summary", "cue": "cues", "tag": "cues", "tags": "cues",
                   "keywords": "cues", "type": "kind", "memory_id": "id", "why": "reason"}
        return goal_evolution._repair_event_entry(remember, valid, aliases)

    def test_remember_aliases_and_dropped_keys(self):
        repaired = self._resolve_remember({"memory_id": "m1", "type": "footnote",
                                             "text": "met a stranger", "tags": ["market"], "extra": 1})
        self.assertEqual(repaired, {"id": "m1", "kind": "footnote", "summary": "met a stranger",
                                    "cues": ["market"]})
