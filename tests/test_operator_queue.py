"""Operator queue: stale pending events can be parked, retried, and cleared."""
import json
import sqlite3
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem_loop as loop
from golem_loop_modules import lifecycle, operator_queue

CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


class OperatorQueueTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Mira\ncharacter_id: mira\n")
        self.db = root / "state.db"
        at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
        loop.initialize_character(self.db, card, character_id="mira", history_at=at)
        self.event = {"id": "hand", "kind": "incoming", "at": at,
                      "stimulus": {"senses": {"touch": {"intensity": 6, "region": "left_hand",
                                                        "quality": "pressure", "contact": "person"}}}}
        self.good = {"id": "hand", "character_id": "mira", "reply": "Hello.", "body_check": CHECK}

    def _advance_to_pending(self):
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            loop.enqueue(conn, self.event, config["history"], datetime.now(timezone.utc))
            result = loop.advance(conn, config, datetime.now(timezone.utc))
        self.assertEqual(result["status"], "pending")

    def test_pending_blocks_advance(self):
        self._advance_to_pending()
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            result = loop.advance(conn, config, datetime.now(timezone.utc))
            self.assertEqual(result["status"], "waiting_for_host")

    def test_parked_pending_does_not_block(self):
        self._advance_to_pending()
        with loop.transaction(self.db) as conn:
            operator_queue.record_failure(conn, "hand", "resolve", "boom", "job-1", park_limit=1)
            self.assertTrue(operator_queue.is_parked(conn, "hand"))
            config = loop.runtime_config(conn)
            # Parked pending event should not block advance
            self.assertFalse(lifecycle.has_unparked_pending(conn))
            result = loop.advance(conn, config, datetime.now(timezone.utc))
            self.assertNotEqual(result["status"], "waiting_for_host")

    def test_wake_status_reports_parked_pending_as_not_ready(self):
        self._advance_to_pending()
        with loop.transaction(self.db) as conn:
            operator_queue.record_failure(conn, "hand", "resolve", "boom", "job-1", park_limit=1)
            config = loop.runtime_config(conn)
            status = loop.wake_status(conn, config, datetime.now(timezone.utc))
            # Parked event should not trigger pending_decision wake
            self.assertNotEqual(status.get("reason"), "pending_decision")

    def test_retry_unparks(self):
        self._advance_to_pending()
        with loop.transaction(self.db) as conn:
            operator_queue.record_failure(conn, "hand", "resolve", "boom", "job-1", park_limit=1)
            self.assertTrue(operator_queue.is_parked(conn, "hand"))
            result = operator_queue.retry_event(conn, "hand", "tester", "manual retry")
            self.assertTrue(result["ok"])
            self.assertFalse(operator_queue.is_parked(conn, "hand"))
            self.assertTrue(lifecycle.has_unparked_pending(conn))

    def test_clear_parked(self):
        self._advance_to_pending()
        with loop.transaction(self.db) as conn:
            operator_queue.record_failure(conn, "hand", "resolve", "boom", "job-1", park_limit=1)
            result = operator_queue.clear_parked(conn, "hand", "tester", "manual clear")
            self.assertEqual(result["cleared"], 1)
            self.assertFalse(operator_queue.is_parked(conn, "hand"))

    def test_resolve_success_clears_queue_entry(self):
        self._advance_to_pending()
        with loop.transaction(self.db) as conn:
            operator_queue.record_failure(conn, "hand", "resolve", "boom", "job-1", park_limit=5)
        result = loop.wake_character(self.db, lambda _: self.good, max_events=1)
        self.assertTrue(result["events"][0]["resolved"])
        with loop.transaction(self.db) as conn:
            snap = operator_queue.snapshot(conn)
            self.assertEqual(len(snap["entries"]), 0)

    def test_resolve_failure_records_in_queue(self):
        self._advance_to_pending()
        bad = {"id": "hand", "character_id": "wrong", "reply": "Hi", "body_check": CHECK}
        with self.assertRaises(ValueError):
            loop.wake_character(self.db, lambda _: bad, max_events=1)
        with loop.transaction(self.db) as conn:
            snap = operator_queue.snapshot(conn)
            self.assertEqual(len(snap["entries"]), 1)
            self.assertEqual(snap["entries"][0]["event_id"], "hand")
            self.assertEqual(snap["entries"][0]["failures"], 1)
            self.assertFalse(snap["entries"][0]["parked"])

    def test_park_limit_parks_after_n_failures(self):
        self._advance_to_pending()
        with loop.transaction(self.db) as conn:
            for i in range(3):
                operator_queue.record_failure(conn, "hand", "resolve", f"boom-{i}", f"job-{i}", park_limit=3)
            snap = operator_queue.snapshot(conn)
            self.assertEqual(snap["entries"][0]["failures"], 3)
            self.assertTrue(snap["entries"][0]["parked"])

    def test_cli_operator_commands(self):
        import io
        from contextlib import redirect_stdout

        self._advance_to_pending()
        db_str = str(self.db)

        def run_cli(*args):
            buf = io.StringIO()
            with redirect_stdout(buf):
                loop.main(["--db", db_str, *args])
            return json.loads(buf.getvalue())

        with loop.transaction(self.db) as conn:
            operator_queue.record_failure(conn, "hand", "resolve", "boom", "job-1", park_limit=1)

        result = run_cli("operator-queue")
        self.assertEqual(len(result["entries"]), 1)
        self.assertTrue(result["entries"][0]["parked"])

        result = run_cli("operator-retry", "hand", "--actor", "tester", "--reason", "test retry")
        self.assertTrue(result["ok"])

        result = run_cli("operator-queue")
        self.assertFalse(result["entries"][0]["parked"])

        result = run_cli("operator-clear", "--event-id", "hand", "--actor", "tester", "--reason", "test clear")
        self.assertEqual(result["cleared"], 1)


if __name__ == "__main__":
    unittest.main()
