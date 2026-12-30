"""Memory consolidation honesty and dual-store reconciliation."""
import json
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem_loop as loop
from scripts.golem_loop_modules.db import reconcile_memory_stores, load_durable

CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


class ReconciliationTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Mira\ncharacter_id: mira\n")
        self.db = root / "state.db"
        at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
        loop.initialize_character(self.db, card, character_id="mira", history_at=at)

    def _wake_with_memory(self, event_id, mem_id, summary):
        event = {"id": event_id, "kind": "incoming", "at": datetime.now(timezone.utc).isoformat(),
                 "stimulus": {"senses": {}}}
        decision = {"id": event_id, "character_id": "mira", "body_check": CHECK,
                    "remember": {"id": mem_id, "summary": summary, "cues": ["test"], "reason": "Testing"}}
        loop.wake_character(self.db, lambda _: decision, event=event, max_events=1)

    def test_in_sync_after_normal_operation(self):
        self._wake_with_memory("e1", "mem:test1", "A memory")
        loop.flush_memory_log.__wrapped__ if hasattr(loop.flush_memory_log, "__wrapped__") else None
        with loop.transaction(self.db) as conn:
            result = reconcile_memory_stores(conn)
            self.assertTrue(result["in_sync"])
            self.assertEqual(result["repaired"], 0)

    def test_divergence_detected_and_repaired(self):
        self._wake_with_memory("e1", "mem:test1", "A memory")
        with loop.transaction(self.db) as conn:
            loop.flush_memory_log(conn)
            durable = load_durable(conn)
            durable.get("memories", {}).clear()
            from scripts.golem_loop_modules.db import save_durable
            save_durable(conn, durable)
            result = reconcile_memory_stores(conn)
            self.assertGreater(result["missing_in_durable"], 0)
            self.assertGreater(result["repaired"], 0)
            result2 = reconcile_memory_stores(conn)
            self.assertTrue(result2["in_sync"])

    def test_cli_reconcile_stores(self):
        import io
        from contextlib import redirect_stdout
        self._wake_with_memory("e1", "mem:cli1", "CLI memory")
        buf = io.StringIO()
        with redirect_stdout(buf):
            loop.main(["--db", str(self.db), "reconcile-stores"])
        result = json.loads(buf.getvalue())
        self.assertIn("in_sync", result)
        self.assertIn("table_entries", result)


if __name__ == "__main__":
    unittest.main()
