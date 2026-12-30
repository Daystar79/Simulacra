import json
import sqlite3
import tempfile
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path

import yaml

from scripts import golem_loop as loop


class TestDreams(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        self.db, self.log, card = (root / name for name in ("state.db", "log.yaml", "card.yaml"))
        card.write_text("name: Mira\nage: 12\n")
        self.log.write_text("memories:\n  detailed:\n    - {id: ferry, summary: An old ferry, cues: [water]}\n")
        self.start = datetime.now(timezone.utc) - timedelta(days=2)
        loop.initialize_character(self.db, card, log=self.log, history_at=self.start.isoformat())

    def turn(self, name, minute, decision=None, *, kind="world", split=False, **fields):
        packet = []
        def decide(req):
            req = req["dynamic_turn"] if split else req
            packet.append(req)
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": req["event"]["id"], **(decision or {})}
        result = loop.wake_character(self.db, decide, split_cache=split, max_events=1,
                                     event={"id": name, "at": (self.start + timedelta(minutes=minute)).isoformat(),
                                            "kind": kind, **fields})
        return packet, result

    def memories(self):
        with sqlite3.connect(self.db) as conn:
            return conn.execute("SELECT kind, summary FROM memories").fetchall()

    def test_tuck_in_commits_the_character_sleep_choice_with_its_reply(self):
        awake, _ = self.turn("goodnight", 0, {"reply": "Thanks. I want to finish this chapter first."},
                             kind="incoming", text="Can I tuck you in?")
        self.assertIn("whether the character stays awake", awake[0]["reply_guidance"]["stance"])
        decision = {"reply": "*She falls asleep.*"}
        with self.assertRaisesRegex(ValueError, "timed sleeping activity"):
            self.turn("tuck-in", 5, decision, kind="incoming", text="I tuck you in.")
        with loop.transaction(self.db) as connection:
            self.assertEqual(loop.runtime_config(connection)["history"]["activity"], "awake")
            self.assertEqual(loop.pending_request(connection)["event"]["id"], "tuck-in")
        decision["activity"] = {"op": "start", "id": "bedtime", "kind": "sleep", "state": "sleeping",
                                "duration_seconds": 1800}
        _, resolved = self.turn("tuck-in", 5, decision, kind="incoming", text="I tuck you in.")
        self.assertEqual(resolved["events"][0]["reply"], decision["reply"])
        sleeping, _ = self.turn("night", 15)
        self.assertEqual(sleeping[0]["body"]["activity"], "sleeping")
        due, _ = self.turn("morning", 35)
        self.assertEqual(due[0]["event"]["id"], "activity:bedtime:due:1")
        awake, _ = self.turn("after", 36)
        self.assertEqual(awake[0]["body"]["activity"], "awake")

    def test_private_dream_until_waking_and_typed_recall(self):
        self.turn("talk", 0, kind="incoming", text="Who will look after the orchard?", relationship_target="Ari")
        self.turn("bed", 5, stimulus={"activity": "sleeping"})
        short, _ = self.turn("short", 10)
        self.assertNotIn("dream_opportunity", short[0])
        dream = {"scene": "A silent room full of paper trees.", "fragment": "A paper orchard.",
                 "cues": ["paper"], "mood": {"wonder": 34}}
        sleeping, _ = self.turn("night", 80, {"dream": dream}, split=True)
        offer = sleeping[0]["dream_opportunity"]
        self.assertEqual(offer["where_you_are_in_sleep"], "You're in the dreaming part of sleep.")
        self.assertEqual(offer["conversation"]["speaker"], "Ari")
        self.assertEqual(offer["memory"]["summary"], "An old ferry")
        self.assertEqual(self.memories(), [])
        again, _ = self.turn("still-asleep", 82)
        self.assertNotIn("dream_opportunity", again[0])
        self.assertNotIn("waking_dream", again[0])
        waking, _ = self.turn("awake", 85, stimulus={"activity": "awake"})
        self.assertEqual(waking[0]["waking_dream"]["fragment"], dream["fragment"])
        self.assertEqual(waking[0]["emotions"]["wonder"], 34)
        self.assertNotIn(dream["scene"], json.dumps(waking[0]))
        self.assertEqual(self.memories(), [("dream", "Dream fragment: A paper orchard.")])
        with loop.transaction(self.db) as connection:
            durable = loop.load_durable(connection)
        self.assertEqual(durable["memories"]["dream"][0]["id"], "dream:night")
        retry, _ = self.turn("awake", 85, stimulus={"activity": "awake"})
        self.assertFalse(retry)
        revisit, _ = self.turn("tomorrow", 1500, kind="incoming", text="Do you have any paper?")
        self.assertNotIn("waking_dream", revisit[0])
        recalled = next(m for m in revisit[0]["recalled_memories"] if m["id"] == "dream:night")
        self.assertIn("dreamed", recalled["how_it_comes_back"])
        self.assertEqual(len(self.memories()), 1)

    def test_sleep_activity_can_end_with_only_a_mood(self):
        self.turn("bed", 0, {"activity": {"op": "start", "kind": "nap", "state": "sleeping",
                                         "id": "nap", "duration_seconds": 30 * 60}})
        def wake(req):
            self.assertIn("quieter part of sleep", req["dream_opportunity"]["where_you_are_in_sleep"])
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": req["event"]["id"], "dream": {"scene": "Hidden room", "mood": {"unease": 20}},
                    "activity": {"op": "complete", "id": "nap"}}
        loop.wake_character(self.db, wake, max_events=1)
        after, _ = self.turn("after", 31)
        self.assertEqual(after[0]["waking_dream"]["mood"], {"unease": 20})
        self.assertNotIn("Hidden room", json.dumps(after[0]))
        self.assertEqual(self.memories(), [])
        later, _ = self.turn("later", 32)
        self.assertNotIn("waking_dream", later[0])

    def test_scheduled_sleep_completes_when_host_returns_only_a_dream(self):
        self.turn("bed", 0, {"activity": {"op": "start", "kind": "nap", "state": "sleeping",
                                         "id": "nap", "duration_seconds": 30 * 60}})
        def decide(req):
            self.assertIn("planned end has arrived", req["activity"]["where_it_stands"])
            self.assertIn("Process this due event", req["goal_guidance"])
            return {"id": req["event"]["id"], "dream": {"scene": "An empty harbor", "mood": {"wonder": 30}}}
        loop.wake_character(self.db, decide, max_events=1)
        with loop.transaction(self.db) as connection:
            state = loop.runtime_config(connection)["history"]
            self.assertEqual(state["activity"], "awake")
            self.assertEqual(state["last_wake_event_id"], "activity:nap:due:1")
            self.assertEqual(connection.execute("SELECT status FROM activities").fetchone()[0], "completed")
        after, _ = self.turn("after", 31)
        self.assertEqual(after[0]["waking_dream"]["mood"], {"wonder": 30})

    def test_existing_trace_surfaces_on_due_wake_and_survives_an_extension(self):
        self.turn("bed", 0, {"activity": {"op": "start", "kind": "nap", "state": "sleeping",
                                          "id": "nap", "duration_seconds": 1800}})
        scene = "A long walk over a paper bridge."
        self.turn("dream", 25, {"dream": {"scene": scene, "fragment": "A paper bridge.",
                                          "cues": ["paper"], "mood": {"wonder": 30}}})

        def decide(request, minute):
            self.assertEqual(request["body"]["activity"], "sleeping")
            self.assertNotIn("dream_opportunity", request)
            self.assertNotIn(scene, json.dumps(request))
            self.assertEqual(request["waking_dream"], {
                "at": (self.start + timedelta(minutes=minute)).isoformat(),
                "fragment": "A paper bridge.", "mood": {"wonder": 30},
            })
            return {"id": request["event"]["id"], "body_check": {
                "ate": False, "slept": False, "sensation": "none", "peaked": False,
            }}

        def extend(request):
            return {**decide(request, 30), "activity": {"op": "extend", "id": "nap", "duration_seconds": 600}}

        loop.wake_character(self.db, extend, max_events=1)
        self.assertEqual(self.memories(), [])
        loop.wake_character(self.db, lambda request: decide(request, 40), max_events=1)
        after, _ = self.turn("after", 40)
        self.assertEqual(after[0]["body"]["activity"], "awake")
        self.assertEqual(after[0]["emotions"]["wonder"], 30)
        self.assertNotIn("waking_dream", after[0])
        self.assertEqual(self.memories(), [("dream", "Dream fragment: A paper bridge.")])

    def test_explicit_wake_cancels_scheduled_sleep_end(self):
        for index, source in enumerate(("event", "experience", "event_and_interrupt")):
            with self.subTest(source=source):
                minute = index * 60
                nap = f"nap-{index}"
                wake = f"wake-{index}"
                self.turn(f"bed-{index}", minute, {"activity": {
                    "op": "start", "kind": "nap", "state": "sleeping", "id": nap, "duration_seconds": 1800,
                }})
                wake_stimulus = {"activity": "awake"}
                if source == "event":
                    self.turn(wake, minute + 10, stimulus=wake_stimulus)
                elif source == "experience":
                    self.turn(wake, minute + 10, {"experience": {"stimulus": wake_stimulus}})
                else:
                    self.turn(wake, minute + 10, {"activity": {"op": "interrupt", "id": nap}},
                              stimulus=wake_stimulus)
                with loop.transaction(self.db) as connection:
                    history = loop.runtime_config(connection)["history"]
                    self.assertEqual(history["activity"], "awake")
                    self.assertEqual(history["last_wake_event_id"], wake)
                    self.assertEqual(history["last_wake_at"], (self.start + timedelta(minutes=minute + 10)).isoformat())
                    activity = connection.execute("SELECT status, end_event_id FROM activities WHERE id=?", (nap,))
                    self.assertEqual(tuple(activity.fetchone()), ("interrupted", wake))
                    due = connection.execute("SELECT status FROM events WHERE id=?", (f"activity:{nap}:due:1",))
                    self.assertEqual(due.fetchone()[0], "cancelled")
                after, _ = self.turn(f"after-{index}", minute + 35)
                self.assertEqual(after[0]["event"]["id"], f"after-{index}")
                self.assertEqual(after[0]["body"]["activity"], "awake")

    def test_untimed_sleep_and_legacy_completion_stay_compatible(self):
        self.turn("untimed-bed", 0, {"experience": {"stimulus": {"activity": "sleeping"}}})
        asleep, _ = self.turn("asleep", 10)
        self.assertEqual(asleep[0]["body"]["activity"], "sleeping")
        awake, _ = self.turn("manual-wake", 15, stimulus={"activity": "awake"})
        self.assertEqual(awake[0]["body"]["activity"], "awake")
        self.turn("bed", 30, {"activity": {"op": "start", "kind": "nap", "state": "sleeping",
                                        "id": "nap", "duration_seconds": 1800}})

        def finish(request):
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"], "activity": {"op": "complete", "id": "nap", "state": "sleeping"}}

        loop.wake_character(self.db, finish, max_events=1)
        with loop.transaction(self.db) as connection:
            self.assertEqual(loop.runtime_config(connection)["history"]["activity"], "awake")

    def test_idle_hobby_and_scheduled_sleep_share_one_profile(self):
        def prepare_idle(minute):
            at = self.start + timedelta(minutes=minute)
            with loop.transaction(self.db) as connection:
                config = loop.runtime_config(connection)
                config["idle_at"] = at.timestamp()
                loop.advance(connection, config, at)

        def read(request):
            self.assertEqual(request["event"]["what_this_turn_is"], "This is your own time. Nobody new has arrived, and the moment is yours to spend or leave quiet.")
            self.assertEqual(request["body"]["activity"], "awake")
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"], "activity": {
                "op": "start", "id": "book", "kind": "reading", "state": "resting", "duration_seconds": 1200,
            }}

        def finish_reading(request):
            self.assertEqual(request["activity"]["id"], "book")
            self.assertEqual(request["body"]["activity"], "resting")
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"], "activity": {"op": "complete", "id": "book"},
                    "outcome": "Leaves a bookmark at chapter 4."}

        prepare_idle(0)
        loop.wake_character(self.db, read, max_events=1)
        loop.wake_character(self.db, finish_reading, max_events=1)
        self.turn("bed", 30, {"activity": {"op": "start", "id": "overnight", "kind": "sleep",
                                          "state": "sleeping", "duration_seconds": 8 * 3600}})

        def wake(request):
            self.assertEqual(request["activity"]["id"], "overnight")
            self.assertEqual(request["body"]["activity"], "sleeping")
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"]}

        loop.wake_character(self.db, wake, max_events=1)
        prepare_idle(511)

        def morning(request):
            self.assertEqual(request["event"]["what_this_turn_is"], "This is your own time. Nobody new has arrived, and the moment is yours to spend or leave quiet.")
            self.assertEqual(request["body"]["activity"], "awake")
            self.assertNotIn("activity", request)
            # The wake event ID is ledger bookkeeping; the time since waking is hers.
            self.assertNotIn("last_wake_event_id", request["maintenance_needs"])
            self.assertIn("read a book", request["goal_guidance"])
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"]}

        loop.wake_character(self.db, morning, max_events=1)

    def test_interrupted_hobby_cannot_resume_during_scheduled_sleep(self):
        self.turn("book", 0, {"activity": {"op": "start", "id": "book", "kind": "reading",
                                          "state": "resting", "duration_seconds": 1800}})
        self.turn("bookmark", 5, {"activity": {"op": "interrupt", "id": "book"}})
        self.turn("bed", 10, {"activity": {"op": "start", "id": "nap", "kind": "nap",
                                          "state": "sleeping", "duration_seconds": 1800}})
        resume = {"activity": {"op": "resume", "id": "book", "duration_seconds": 1800}}
        with self.assertRaisesRegex(ValueError, "Another activity is already active"):
            self.turn("try-to-read", 20, resume)
        self.turn("try-to-read", 20)
        waking, _ = self.turn("after-nap", 41)
        self.assertEqual(waking[0]["event"]["activity_that_came_due"], "nap")
        self.turn("after-nap", 41, resume)
        with loop.transaction(self.db) as connection:
            active = connection.execute("SELECT id FROM activities WHERE status='active'").fetchall()
            self.assertEqual([row["id"] for row in active], ["book"])

    def test_missed_wake_is_recovered_without_replaying_resolved_event(self):
        self.turn("bed", 0, {"activity": {"op": "start", "kind": "nap", "state": "sleeping",
                                         "id": "nap", "duration_seconds": 30 * 60}})
        # Reproduce a stored profile from before due sleep auto-completed.
        original = "activity:nap:due:1"
        with loop.transaction(self.db) as connection:
            config = loop.runtime_config(connection)
            loop.advance(connection, config, self.start + timedelta(minutes=30))
            connection.execute("UPDATE events SET status='resolved', decision=? WHERE id=?",
                               (json.dumps({"id": original}), original))
        seen = []
        def decide(request):
            seen.append(request["event"]["id"])
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"]}
        loop.wake_character(self.db, decide, max_events=1)
        self.assertEqual(seen, ["activity:nap:due:2"])
        with loop.transaction(self.db) as connection:
            self.assertEqual(loop.runtime_config(connection)["history"]["activity"], "awake")
            rows = connection.execute("SELECT id, status FROM events WHERE id LIKE 'activity:%' ORDER BY id")
            self.assertEqual([tuple(row) for row in rows], [(original, "resolved"), (seen[0], "resolved")])
            activity = connection.execute("SELECT status, end_event_id FROM activities WHERE id='nap'").fetchone()
            self.assertEqual(tuple(activity), ("completed", seen[0]))

    def test_sparse_sleep_and_forgotten_dream(self):
        with self.assertRaisesRegex(ValueError, "sleep opportunity"):
            self.turn("day", 0, {"dream": {"scene": "Impossible while awake"}})
        self.turn("day", 0)
        self.turn("bed", 500, stimulus={"activity": "sleeping"})
        waking, _ = self.turn("wake", 575, {"dream": {"scene": "A quiet garden"}}, stimulus={"activity": "awake"})
        self.assertIn("dreaming part", waking[0]["dream_opportunity"]["where_you_are_in_sleep"])
        after, _ = self.turn("morning", 576)
        self.assertNotIn("waking_dream", after[0])
        self.assertNotIn("A quiet garden", json.dumps(after[0]))
        self.assertEqual(self.memories(), [])
