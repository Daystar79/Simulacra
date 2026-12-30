"""Rejection telemetry: gate rejections and annulments are recorded and queryable."""
import json
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem_loop as loop
from scripts.golem_loop_modules import residue
from golem_loop_modules.decision_packet import PacketError

CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


class RejectionTelemetryTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Mira\ncharacter_id: mira\n")
        self.db = root / "state.db"
        at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
        loop.initialize_character(self.db, card, character_id="mira", history_at=at)

    def test_record_and_summarize(self):
        with loop.transaction(self.db) as conn:
            residue.record_rejection(conn, "e1", "packet_gate", "bad body_check")
            residue.record_rejection(conn, "e2", "behavior_gate", "blocked", "choice=eat")
            residue.record_rejection(conn, "e3", "packet_gate", "bad reply")
            summary = residue.rejection_summary(conn)
            self.assertEqual(summary["total_rejections"], 3)
            self.assertGreaterEqual(len(summary["by_gate"]), 2)
            gates = {g["gate"] for g in summary["by_gate"]}
            self.assertIn("packet_gate", gates)
            self.assertIn("behavior_gate", gates)

    def test_packet_error_recorded_in_wake(self):
        event = {"id": "e1", "kind": "incoming", "at": datetime.now(timezone.utc).isoformat(),
                 "stimulus": {"senses": {}}}
        bad = {"id": "e1", "character_id": "mira"}
        with self.assertRaises(PacketError):
            loop.wake_character(self.db, lambda _: bad, event=event, max_events=1)
        with loop.transaction(self.db) as conn:
            summary = residue.rejection_summary(conn)
            self.assertGreaterEqual(summary["total_rejections"], 1)
            gates = {g["gate"] for g in summary["by_gate"]}
            self.assertIn("packet_gate", gates)

    def test_cli_rejection_summary(self):
        import io
        from contextlib import redirect_stdout
        with loop.transaction(self.db) as conn:
            residue.record_rejection(conn, "e1", "test_gate", "test reason")
        buf = io.StringIO()
        with redirect_stdout(buf):
            loop.main(["--db", str(self.db), "rejection-summary"])
        result = json.loads(buf.getvalue())
        self.assertEqual(result["total_rejections"], 1)
        self.assertEqual(result["by_gate"][0]["gate"], "test_gate")

    def test_status_includes_rejection_summary(self):
        import io
        from contextlib import redirect_stdout
        buf = io.StringIO()
        with redirect_stdout(buf):
            loop.main(["--db", str(self.db), "status"])
        result = json.loads(buf.getvalue())
        self.assertIn("rejection_summary", result)


if __name__ == "__main__":
    unittest.main()
