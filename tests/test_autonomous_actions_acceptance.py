"""Acceptance tests for the Autonomous Actions architectural intent.

Covers the section-13 criteria that tests/test_endogenous_behavior.py does not
already exercise. Each test asserts durable state transitions (events rows,
activities rows, runtime config), not generated prose.
"""
import json
import unittest
from argparse import Namespace
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem_loop as loop
from scripts.golem_loop_modules import learning

BODY_CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


class TestAutonomousActionsAcceptance(unittest.TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.start = datetime.now(timezone.utc) - timedelta(minutes=5)
        self.card = self.root / "card.yaml"
        self.card.write_text("name: Mira\n", encoding="utf-8")
        self.db = self.root / "mira.sqlite3"
        loop.initialize_character(self.db, self.card, character_id="mira", history_at=self.start.isoformat())
        self.configure()

    def configure(self, **overrides):
        settings = {"interval_seconds": 3600, "capabilities": ["read", "write"], "contacts": {}}
        with loop.transaction(self.db) as conn:
            from scripts.golem_loop_modules import behavior
            behavior.configure(conn, loop.runtime_config(conn), {**settings, **overrides}, self.start)

    def operation(self, command, **kwargs):
        return loop.execute(self.db, Namespace(command=command, **kwargs))

    def resolve(self, request, **decision):
        return {"id": request["event"]["id"], "character_id": "mira", "body_check": BODY_CHECK, **decision}

    def event(self, ident, seconds, **values):
        return {"id": ident, "kind": "world", "at": (self.start + timedelta(seconds=seconds)).isoformat(), **values}

    def turn(self, event, decide, **kwargs):
        return loop.wake_character(self.db, lambda req: self.resolve(req, **decide(req)),
                                   event=event, max_events=1, **kwargs)["events"][0]

    def active_activity_id(self):
        with loop.transaction(self.db) as conn:
            row = conn.execute("SELECT id FROM activities WHERE status='active'").fetchone()
            return row["id"] if row else None

    def last_decision(self, character_db=None):
        with loop.transaction(character_db or self.db) as conn:
            row = conn.execute(
                "SELECT decision FROM events WHERE status='resolved' ORDER BY rowid DESC LIMIT 1").fetchone()
            return json.loads(row["decision"])

    def decision_for(self, event_id):
        with loop.transaction(self.db) as conn:
            row = conn.execute(
                "SELECT decision FROM events WHERE id=? AND status='resolved'", (event_id,)).fetchone()
            return json.loads(row["decision"])

    def test_returning_user_does_not_auto_override_ongoing_activity(self):
        self.configure(interval_seconds=30)
        # The due idle timer is processed first; the character starts work.
        loop.wake_character(self.db, lambda req: self.resolve(req, **{
            "behavior": {"choice": "select", "branch": "write"},
            "activity": {"op": "start", "id": "write-verse", "kind": "writing", "state": "awake",
                         "duration_seconds": 300, "data": {"topic": "verse"}},
        }), event=self.event("wake", 40, kind="incoming", text="Morning."), max_events=1)
        self.assertEqual(self.active_activity_id(), "write-verse")

        # The user returns mid-activity; the character may keep working and
        # simply appraise the interruption alongside the ongoing activity.
        result = self.turn(self.event("return", 60, kind="incoming", text="Still there?"),
                           lambda _: {"reply": "Give me a minute with this."})
        self.assertEqual(result["reply"], "Give me a minute with this.")
        self.assertEqual(self.active_activity_id(), "write-verse")

        # Drain the queued return message; the activity is still untouched.
        self.turn(self.event("return2", 80, kind="incoming", text="Back again."), lambda _: {"reply": "Soon."})

        def drain(request):
            if str(request["event"].get("id", "")).startswith("idle:"):
                return {"behavior": {"choice": "inactive"}}
            return {"reply": "Soon."}

        loop.wake_character(self.db, lambda req: self.resolve(req, **drain(req)), max_events=1)
        self.assertEqual(self.active_activity_id(), "write-verse")

        due = self.start + timedelta(seconds=450)
        with loop.transaction(self.db) as conn:
            loop.advance(conn, loop.runtime_config(conn), due)
            request = loop.pending_request(conn)
            self.assertEqual(request["event"]["activity_due"], "write-verse")
            loop.resolve(conn, self.resolve(request, activity={"op": "complete", "id": "write-verse"}),
                         request["tick"]["next_history"], due)
        self.assertIsNone(self.active_activity_id())

    def test_equivalent_conditions_diverge_by_identity_and_history(self):
        other_card = self.root / "nova.yaml"
        other_card.write_text("name: Nova\ngoals:\n  sketch: {objective: Sketch the harbor}\n", encoding="utf-8")
        other_db = self.root / "nova.sqlite3"
        loop.initialize_character(other_db, other_card, character_id="nova", history_at=self.start.isoformat())
        with loop.transaction(other_db) as conn:
            from scripts.golem_loop_modules import behavior
            behavior.configure(conn, loop.runtime_config(conn),
                               {"interval_seconds": 30, "capabilities": ["read", "write"], "contacts": {}},
                               self.start)

        # Identical timer conditions, different characters: each records its
        # own choice in its own database.
        self.configure(interval_seconds=30)
        self.turn(self.event("mira-timer", 40, kind="incoming", text="..."), lambda _: {
            "behavior": {"choice": "select", "branch": "write", "reason": "She wants to draft."}})
        loop.wake_character(other_db, lambda req: {
            "id": req["event"]["id"], "character_id": "nova", "body_check": BODY_CHECK,
            "behavior": {"choice": "inactive", "reason": "He would rather watch the harbor."},
        }, event={"id": "nova-timer", "kind": "incoming", "text": "...",
                  "at": (self.start + timedelta(seconds=40)).isoformat()}, max_events=1)

        self.assertEqual(self.last_decision()["behavior"]["branch"], "write")
        self.assertEqual(self.last_decision(other_db)["behavior"]["choice"], "inactive")

    def test_disappointing_experience_lowers_the_stored_forecast(self):
        config = {"history": {"activity": "awake"},
                  "expectations": {"verse": {"benefit": 80, "cost": 10}}}
        dimensions = {"situation": "autonomous", "context": {"branch": "write"}}
        learning.record_contextual_expectation(config, "verse", dimensions, {"benefit": 80, "cost": 10}, 1000.0)
        # The experience disappoints: much lower benefit, much higher cost.
        learning.record_contextual_expectation(config, "verse", dimensions, {"benefit": 10, "cost": 80}, 2000.0)
        forecast = learning.contextual_forecast(config, "verse", dimensions, at=3000.0)
        self.assertLess(forecast["benefit"], 80)
        self.assertGreater(forecast["cost"], 10)
        self.assertAlmostEqual(forecast["benefit"], 62.5)
        self.assertAlmostEqual(forecast["cost"], 27.5)

    def test_activity_and_reading_progress_survive_restart(self):
        self.configure(interval_seconds=30)
        book_file = self.root / "verse.txt"
        book_file.write_text(" ".join(f"word{i}" for i in range(500)), encoding="utf-8")
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            config["reading"] = {"books": {"verse": {"id": "verse", "title": "Collected Verse",
                                                     "path": str(book_file), "chunk_words": 50}},
                                 "progress": {"verse": {"next_chunk": 2, "finished": False}},
                                 "library_root": str(self.root)}
            conn.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))

        self.turn(self.event("read", 40, kind="incoming", text="Quiet morning."), lambda _: {
            "behavior": {"choice": "select", "branch": "read"},
            "activity": {"op": "start", "id": "reading", "kind": "reading", "state": "awake",
                         "duration_seconds": 120, "data": {"book": "verse"}},
        })
        self.assertEqual(self.active_activity_id(), "reading")

        # Simulate a runtime restart: a brand-new connection sees the same
        # active activity and the same book position (not restarted at 0).
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            row = conn.execute("SELECT id, status FROM activities WHERE id='reading'").fetchone()
            self.assertEqual(row["status"], "active")
            from scripts.golem_loop_modules import reading
            shelf = reading.shelf_payload(config)["books"]
            self.assertEqual(shelf[0]["next_chunk"], 2)
            self.assertFalse(shelf[0]["finished"])

    def test_abandon_one_activity_for_another(self):
        self.configure(interval_seconds=30)
        loop.wake_character(self.db, lambda req: self.resolve(req, **{
            "behavior": {"choice": "select", "branch": "write"},
            "activity": {"op": "start", "id": "write-verse", "kind": "writing", "state": "awake",
                         "duration_seconds": 300, "data": {"topic": "verse"}},
        }), event=self.event("start-work", 40, kind="incoming", text="Morning."), max_events=1)
        self.assertEqual(self.active_activity_id(), "write-verse")
        # On the next turn the character abandons the draft for a book.
        loop.wake_character(self.db, lambda req: self.resolve(req, **{
            "behavior": {"choice": "select", "branch": "read", "reason": "The book wins."},
            "activity": {"op": "interrupt", "id": "write-verse"},
        }), max_events=1)
        with loop.transaction(self.db) as conn:
            row = conn.execute("SELECT status FROM activities WHERE id='write-verse'").fetchone()
            self.assertEqual(row["status"], "interrupted")
            timer = conn.execute(
                "SELECT decision FROM events WHERE status='resolved' "
                "AND json_extract(input,'$.trigger')='behavior_timer'").fetchone()
            decision = json.loads(timer["decision"])
        self.assertEqual(decision["behavior"]["branch"], "read")
        self.assertEqual(decision["activity"]["op"], "interrupt")

    def test_choice_against_the_leading_pull_is_accepted_and_persisted(self):
        self.configure(interval_seconds=30)
        seen = []

        def decide(request):
            seen.append(request)
            # The packet exposes the leading pull; the character may still
            # choose otherwise. Motivation informs, it does not determine.
            return {"behavior": {"choice": "inactive", "reason": "She chooses the quiet anyway."}}

        result = self.turn(self.event("pull", 40, kind="incoming", text="Morning."), decide)
        self.assertTrue(result["resolved"])
        self.assertNotIn("reply", result)
        self.assertEqual(self.last_decision()["behavior"]["choice"], "inactive")
        # The packet carried drive/psychology context for the turn.
        packet = seen[0]
        self.assertTrue(any(k in packet for k in ("leading_pull", "psychology", "behavior_context")))


if __name__ == "__main__":
    unittest.main()


class EngagementPrecedenceTests(unittest.TestCase):
    """An overdue behavior timer must never preempt or swallow a user message."""

    def test_user_message_is_answered_before_overdue_timer_fires(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        start = datetime.now(timezone.utc) - timedelta(minutes=5)
        card = root / "card.yaml"
        card.write_text("name: Mira\n")
        db = root / "mira.sqlite3"
        loop.initialize_character(db, card, character_id="mira", history_at=start.isoformat())
        from scripts.golem_loop_modules import behavior
        with loop.transaction(db) as conn:
            behavior.configure(conn, loop.runtime_config(conn),
                               {"interval_seconds": 30, "capabilities": ["read"], "contacts": {}}, start)

        def ev(i, s, text):
            return {"id": i, "kind": "incoming", "text": text,
                    "at": (start + timedelta(seconds=s)).isoformat()}

        loop.wake_character(db, lambda req: {
            "id": req["event"]["id"], "character_id": "mira", "body_check": BODY_CHECK,
            "reply": "Morning!"}, event=ev("m1", 10, "Morning."), max_events=1)

        # Timer is overdue (due at +30); the user sends another message at +40.
        from scripts.golem_loop_modules import lifecycle
        with loop.transaction(db) as conn:
            config = loop.runtime_config(conn)
            loop.advance(conn, config, start + timedelta(seconds=40))
            lifecycle.enqueue(conn, ev("m2", 40, "Still there?"), config["history"],
                              start + timedelta(seconds=40))
            loop.advance(conn, loop.runtime_config(conn), start + timedelta(seconds=40))
            request = loop.pending_request(conn)
        self.assertEqual(request["event"]["id"], "m2", "user message must come first")
        self.assertNotEqual(request["event"].get("trigger"), "behavior_timer")

        seen = []
        loop.wake_character(db, lambda req: seen.append(req) or {
            "id": req["event"]["id"], "character_id": "mira", "body_check": BODY_CHECK,
            "reply": "Still here."}, max_events=1)
        self.assertEqual(seen[0]["event"]["id"], "m2")

        # Only now may the coalesced timer turn fire.
        with loop.transaction(db) as conn:
            loop.advance(conn, loop.runtime_config(conn), start + timedelta(seconds=41))
            request = loop.pending_request(conn)
        self.assertEqual(request["event"].get("trigger"), "behavior_timer")

    def test_autonomous_turn_waits_for_an_idle_wake(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        start = datetime.now(timezone.utc) - timedelta(minutes=5)
        card = root / "card.yaml"
        card.write_text("name: Mira\n")
        db = root / "mira.sqlite3"
        loop.initialize_character(db, card, character_id="mira", history_at=start.isoformat())
        from scripts.golem_loop_modules import behavior
        with loop.transaction(db) as conn:
            behavior.configure(conn, loop.runtime_config(conn),
                               {"interval_seconds": 30, "capabilities": ["read"], "contacts": {}}, start)

        def ev(i, s, text):
            return {"id": i, "kind": "incoming", "text": text,
                    "at": (start + timedelta(seconds=s)).isoformat()}

        # Timer overdue (due +30); user message at +40; one wake with room for
        # several events must answer the user and NOT fire the timer.
        out = loop.wake_character(db, lambda req: {
            "id": req["event"]["id"], "character_id": "mira", "body_check": BODY_CHECK,
            "reply": "Here."}, event=ev("m1", 40, "Still there?"), max_events=8)
        self.assertEqual([e["id"] for e in out["events"]], ["m1"])
        self.assertEqual(out["events"][0]["reply"], "Here.")

        # The overdue timer fires on the next (idle) wake.
        seen = []
        loop.wake_character(db, lambda req: seen.append(req["event"]) or {
            "id": req["event"]["id"], "character_id": "mira", "body_check": BODY_CHECK,
            "behavior": {"choice": "inactive"}}, max_events=8)
        self.assertEqual(len(seen), 1)
        self.assertTrue(seen[0]["id"].startswith("idle:"))
