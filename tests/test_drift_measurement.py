"""Drift measurement: quantitative drift report from ledger data."""
import json
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem_loop as loop
from scripts.golem_loop_modules import drift

CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


class DriftMeasurementTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Mira\ncharacter_id: mira\n")
        self.db = root / "state.db"
        at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
        loop.initialize_character(self.db, card, character_id="mira", history_at=at)

    def _wake(self, event_id, **decision_extra):
        event = {"id": event_id, "kind": "incoming", "at": datetime.now(timezone.utc).isoformat(),
                 "stimulus": {"senses": {}}}
        decision = {"id": event_id, "character_id": "mira", "body_check": CHECK, **decision_extra}
        return loop.wake_character(self.db, lambda _: decision, event=event, max_events=1)

    def test_empty_ledger(self):
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            report = drift.drift_report(conn, config)
            self.assertEqual(report["status"], "insufficient_data")
            self.assertEqual(report["drift_score"], 0.0)

    def test_stable_character_low_drift(self):
        for i in range(6):
            self._wake(f"e{i}", learning={"topic": "cooking", "observation": f"Note {i}", "sources": []})
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            report = drift.drift_report(conn, config)
            self.assertEqual(report["events_scanned"], 6)
            self.assertLess(report["drift_score"], 0.4)
            self.assertIn(report["status"], ("stable", "mild_drift"))

    def test_topic_shift_increases_drift(self):
        for i in range(3):
            self._wake(f"early{i}", experience={"topic": "cooking"})
        for i in range(3):
            self._wake(f"late{i}", experience={"topic": "combat"})
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            report = drift.drift_report(conn, config)
            self.assertGreater(report["components"]["topic_shift"], 0.5)

    def test_cli_drift_report(self):
        import io
        from contextlib import redirect_stdout
        self._wake("e1", learning={"topic": "test", "observation": "Something", "sources": []})
        buf = io.StringIO()
        with redirect_stdout(buf):
            loop.main(["--db", str(self.db), "drift-report"])
        result = json.loads(buf.getvalue())
        self.assertIn("drift_score", result)
        self.assertIn("status", result)
        self.assertGreaterEqual(result["events_scanned"], 1)


if __name__ == "__main__":
    unittest.main()
