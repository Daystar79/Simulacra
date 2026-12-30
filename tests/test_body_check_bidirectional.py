"""body_check verification is symmetric: both false and true claims are checked."""
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem_loop as loop
from golem_loop_modules.decision_packet import PacketError

CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


class BidirectionalBodyCheckTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Mira\ncharacter_id: mira\n")
        self.db = root / "state.db"
        at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
        loop.initialize_character(self.db, card, character_id="mira", history_at=at)
        self.event = {"id": "e1", "kind": "incoming", "at": datetime.now(timezone.utc).isoformat(),
                      "stimulus": {"senses": {}}}

    def _wake(self, decision):
        return loop.wake_character(self.db, lambda _: decision, event=self.event, max_events=1)

    def test_ate_true_without_food_rejected(self):
        decision = {"id": "e1", "character_id": "mira", "body_check": {**CHECK, "ate": True}}
        with self.assertRaises(PacketError):
            self._wake(decision)

    def test_sensation_none_with_bodily_stimulus_documented_not_rejected(self):
        """Per the documented verification contract, sensation="none" with a bodily
        stimulus is NOT rejected — the body tick integrates stimulus independently."""
        event = {"id": "e2", "kind": "incoming", "at": datetime.now(timezone.utc).isoformat(),
                 "stimulus": {"senses": {"touch": {"intensity": 5, "region": "hand", "quality": "pressure", "contact": "person"}}}}
        decision = {"id": "e2", "character_id": "mira", "body_check": CHECK,
                    "experience": {"stimulus": {"tactile_contact": 5}}}
        result = loop.wake_character(self.db, lambda _: decision, event=event, max_events=1)
        self.assertTrue(result["events"][0]["resolved"])

    def test_sensation_felt_without_stimulus_still_rejected(self):
        decision = {"id": "e3", "character_id": "mira",
                    "body_check": {**CHECK, "sensation": "felt", "peaked": False}}
        event = {"id": "e3", "kind": "incoming", "at": datetime.now(timezone.utc).isoformat(),
                 "stimulus": {"senses": {}}}
        with self.assertRaises(PacketError):
            loop.wake_character(self.db, lambda _: decision, event=event, max_events=1)

    def test_valid_all_false_passes(self):
        decision = {"id": "e4", "character_id": "mira", "body_check": CHECK}
        event = {"id": "e4", "kind": "incoming", "at": datetime.now(timezone.utc).isoformat(),
                 "stimulus": {"senses": {}}}
        result = loop.wake_character(self.db, lambda _: decision, event=event, max_events=1)
        self.assertTrue(result["events"][0]["resolved"])

    def test_sensory_source_provenance_exists(self):
        """The body_tick provenance parameter distinguishes host vs framework stimulus."""
        import inspect
        from scripts.golem_loop_modules import lifecycle
        sig = inspect.signature(lifecycle.body_tick)
        self.assertIn("sensory_source", sig.parameters)
        self.assertEqual(sig.parameters["sensory_source"].default, "world_event")

    def test_peaked_true_without_recorded_peak_rejected(self):
        decision = {"id": "e5", "character_id": "mira", "body_check": {**CHECK, "peaked": True}}
        event = {"id": "e5", "kind": "incoming", "at": datetime.now(timezone.utc).isoformat(),
                 "stimulus": {"senses": {}}}
        with self.assertRaises(PacketError):
            loop.wake_character(self.db, lambda _: decision, event=event, max_events=1)


class PeakedRecordedTests(unittest.TestCase):
    """A turn whose body records a peak must be attested with peaked: true."""

    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Rowan\nage: 30\ncanon_adult: true\n")
        self.db = root / "state.db"
        at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
        loop.initialize_character(self.db, card, character_id="rowan", history_at=at)

    def _event(self, ident):
        return {"id": ident, "kind": "incoming", "at": datetime.now(timezone.utc).isoformat(),
                "stimulus": {"senses": {}}}

    def test_recorded_peak_with_peaked_false_rejected(self):
        decision = {"id": "p1", "character_id": "rowan",
                    "body_check": {**CHECK, "peaked": False},
                    "experience": {"stimulus": {"sexual_pleasure": 90}}}
        with self.assertRaises(PacketError):
            loop.wake_character(self.db, lambda _: decision, event=self._event("p1"), max_events=1)

    def test_recorded_peak_with_peaked_true_resolves_and_is_counted(self):
        decision = {"id": "p2", "character_id": "rowan",
                    "body_check": {**CHECK, "peaked": True},
                    "experience": {"stimulus": {"sexual_pleasure": 90}}}
        result = loop.wake_character(self.db, lambda _: decision, event=self._event("p2"), max_events=1)
        event = result["events"][0]
        self.assertTrue(event["resolved"])
        self.assertTrue(event["body_response"]["after"]["orgasm"])
        self.assertEqual(event["body_check_stats"]["peaked"], 1)


if __name__ == "__main__":
    unittest.main()
