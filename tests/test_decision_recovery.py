"""Malformed model output must leave the pending turn safe to resume."""
import json
import sqlite3
import unittest
from argparse import Namespace
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import Mock, patch

from scripts import golem, golem_loop as loop
from golem_loop_modules import lifecycle
from golem_loop_modules.decision_packet import PacketError

CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


class PacketTests(unittest.TestCase):
    def test_combined_repairs_preserve_text_and_choices(self):
        raw = r'''[Think]discard[/Think]
        ```json
        {event_id:"hand" response:{action:"wait", [think]discard[/think]
          does:"Pauses.", feels:"Warm." dialogue:"Hi<think>hidden</think>, \"A,}\"!"
          experience:{body_check:{ate:"False", slept:false, sensation:"felt", peaked:false,},
                      social_comfort:3,},},}
        ```'''
        self.assertEqual(loop.parse_decision_packet(raw), {
            "id": "hand", "action": "wait",
            "presentation": {"does": "Pauses.", "feels": "Warm.", "says": 'Hi, "A,}"!'},
            "body_check": {**CHECK, "sensation": "felt", "peaked": False},
            "experience": {"stimulus": {"social_comfort": 3}},
        })

    def test_signed_effect_and_no_mutation(self):
        original = {"id": "e", "ate": "true", "slept": "false", "sensation": "none",
                    "food_intake": 20}
        result = loop.parse_decision_packet(original)
        self.assertEqual(result["experience"]["stimulus"]["food_intake"], original["food_intake"])
        self.assertEqual(original["ate"], "true")
        self.assertNotIn("experience", original)

    def test_ambiguous_packets(self):
        for raw in ('{"id":"e","id":"e"}', '{"id":"e","event_id":"other"}',
                    '{"reply":"one","says":"two"}', '{"decision":{},"action":"go"}',
                    '{"id":"e"} {"id":"f"}', '{"id":"e", "reply":}', '{"id":"e"',
                    '{"id":"e[think]x[/think]1"}', '{"a[think]x[/think]ction":"go"}',
                    '{"reply":"a[think]","id":"bad","reply":"[/think]b"}',
                    '{"pain":NaN}', '{"pain":1e999}', '{"choices":[{},{}]}'):
            with self.subTest(raw=raw), self.assertRaises(PacketError):
                loop.parse_decision_packet(raw)


class RetryTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Mira\n")
        self.db = root / "state.db"
        at = (datetime.now(timezone.utc) - timedelta(seconds=2)).isoformat()
        loop.initialize_character(self.db, card, history_at=at)
        self.event = {"id": "hand", "kind": "incoming", "at": at,
                      "stimulus": {"senses": {"touch": {"intensity": 6, "region": "left_hand",
                                                        "quality": "pressure", "contact": "person"}}}}
        self.good = {"id": "hand", "reply": "Hello.", "body_check": CHECK}

    def wake(self, decide, regenerate, **kwargs):
        return loop.wake_character(self.db, decide, event=self.event, max_events=1,
                                   regenerate=regenerate, **kwargs)

    def test_same_touch_one_tick_one_commit(self):
        def decide(request):
            self.assertEqual(request["body"]["where_you_feel_it"]["left hand"]["pressure"], 6)
            request.clear()
            return '[Think]secret[/Think]{"id":"hand","reply":'

        def retry(request, correction):
            self.assertNotIn("secret", correction)
            self.assertEqual(request["body"]["where_you_feel_it"]["left hand"]["pressure"], 6)
            with sqlite3.connect(self.db, timeout=0) as conn:
                conn.execute("BEGIN IMMEDIATE")
            return '{event_id:"hand" dialogue:"Hello.",ate:false slept:"false" sensation:"none" peaked:false,}'

        with patch.object(lifecycle, "body_tick", wraps=lifecycle.body_tick) as tick:
            result = self.wake(decide, retry)
            self.assertEqual(result["events"][0]["reply"], "Hello.")
            self.assertEqual(tick.call_count, 1)
        self.assertFalse(self.wake(self.fail, self.fail)["events"][0]["resolved"])
        with sqlite3.connect(self.db) as conn:
            conn.row_factory = sqlite3.Row
            self.assertEqual(loop.runtime_config(conn)["body_check_stats"]["turns"], 1)

    def test_rollback_before_correction(self):
        def retry(request, correction):
            self.assertIn("body_check", correction)
            with sqlite3.connect(self.db) as conn:
                conn.row_factory = sqlite3.Row
                self.assertEqual(conn.execute("SELECT count(*) FROM activities").fetchone()[0], 0)
            return self.good

        bad = {"id": "hand", "activity": {"op": "start", "id": "nap", "kind": "sleep",
                                         "state": "sleeping", "duration_seconds": 600}}
        self.assertTrue(self.wake(lambda _: bad, retry)["events"][0]["resolved"])

    def test_exhaustion_and_resume(self):
        retry = Mock(return_value={"id": "hand", "bodyCheck": {**CHECK, "ate": "maybe"}})
        with self.assertRaises(PacketError):
            self.wake(lambda _: "broken", retry, max_retries=2)
        self.assertEqual(retry.call_count, 2)
        with sqlite3.connect(self.db) as conn:
            conn.row_factory = sqlite3.Row
            self.assertEqual(loop.pending_request(conn)["event"]["id"], "hand")
        result = loop.wake_character(self.db, lambda _: self.good, max_events=1)
        self.assertTrue(result["events"][0]["resolved"])

    def test_foreign_id_and_provider_errors_are_never_retried(self):
        with self.assertRaisesRegex(ValueError, "pending event ID"):
            self.wake(lambda _: {**self.good, "id": "other"}, self.fail)
        with self.assertRaises(TimeoutError):
            self.wake(Mock(side_effect=TimeoutError), self.fail)

    def fail(self, *_a, **_kw):
        raise AssertionError("retry must not be called")


class NeedDeferralRetryTests(unittest.TestCase):
    """Malformed need deferrals on idle turns must trigger regeneration, not crash."""

    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Mira\ncharacter_id: mira\n")
        self.db = root / "state.db"
        self.start = datetime.now(timezone.utc) - timedelta(minutes=5)
        loop.initialize_character(self.db, card, character_id="mira",
                                  history_at=self.start.isoformat())
        # Push hunger past the pressing threshold so idle turns carry pressing_needs.
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            config["history"]["hunger"] = 65
            conn.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        # Advance past the behavior deadline to produce an idle behavior_timer event.
        at = self.start + timedelta(seconds=4000)
        with loop.transaction(self.db) as conn:
            loop.advance(conn, loop.runtime_config(conn), at)

    def _good(self, request):
        deferral = [{"need": item["need"], "reason": "She chooses to wait."}
                    for item in request.get("pressing_needs", [])]
        return {"id": request["event"]["id"], "character_id": "mira",
                "body_check": CHECK, "behavior": {"choice": "inactive"},
                "need_deferral": deferral}

    def test_malformed_deferral_triggers_regeneration(self):
        """A deferral with an empty reason must call regenerate, not raise ValueError."""
        calls = []

        def decide(request):
            return {"id": request["event"]["id"], "character_id": "mira", "body_check": CHECK,
                    "behavior": {"choice": "inactive"},
                    "need_deferral": [{"need": "hunger", "reason": ""}]}

        def regenerate(request, correction):
            calls.append(correction)
            self.assertIn("nonempty reason", correction)
            return self._good(request)

        result = loop.wake_character(self.db, decide, max_events=1, regenerate=regenerate)
        self.assertTrue(result["events"][0]["resolved"])
        self.assertEqual(len(calls), 1)

    def test_unknown_need_in_deferral_triggers_regeneration(self):
        def decide(request):
            return {"id": request["event"]["id"], "character_id": "mira", "body_check": CHECK,
                    "behavior": {"choice": "inactive"},
                    "need_deferral": [{"need": "boredom", "reason": "Not a real need."}]}

        def regenerate(request, correction):
            self.assertIn("pressing need", correction)
            return self._good(request)

        result = loop.wake_character(self.db, decide, max_events=1, regenerate=regenerate)
        self.assertTrue(result["events"][0]["resolved"])

    def test_unmet_pressing_need_triggers_regeneration(self):
        """No deferral and no addressing activity → regeneration fires with need names."""
        def decide(request):
            return {"id": request["event"]["id"], "character_id": "mira", "body_check": CHECK,
                    "behavior": {"choice": "inactive"}}

        def regenerate(request, correction):
            self.assertIn("hunger", correction)
            return self._good(request)

        result = loop.wake_character(self.db, decide, max_events=1, regenerate=regenerate)
        self.assertTrue(result["events"][0]["resolved"])

    def test_valid_deferral_resolves_without_regeneration(self):
        def decide(request):
            return self._good(request)

        result = loop.wake_character(self.db, decide, max_events=1,
                                     regenerate=lambda *_: self.fail())
        self.assertTrue(result["events"][0]["resolved"])

    def fail(self, *_a, **_kw):
        raise AssertionError("retry must not be called")


class TurnSchemaTests(unittest.TestCase):
    """Turn-specific schemas are derived from the resolver rules in lifecycle."""

    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Mira\n")
        self.db = root / "state.db"
        self.start = datetime.now(timezone.utc) - timedelta(minutes=5)
        loop.initialize_character(self.db, card, character_id="mira",
                                  history_at=self.start.isoformat())
        with loop.transaction(self.db) as conn:
            from scripts.golem_loop_modules import behavior
            behavior.configure(conn, loop.runtime_config(conn),
                               {"interval_seconds": 30, "capabilities": ["read", "write"],
                                "contacts": {}}, self.start)

    def _idle_request(self, hunger=None):
        if hunger is not None:
            with loop.transaction(self.db) as conn:
                config = loop.runtime_config(conn)
                config["history"]["hunger"] = hunger
                conn.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        at = self.start + timedelta(seconds=4000)
        with loop.transaction(self.db) as conn:
            loop.advance(conn, loop.runtime_config(conn), at)
            return loop.pending_request(conn)

    def test_idle_timer_schema_forbids_speech_and_offers_pressing_needs(self):
        request = self._idle_request(hunger=65)
        schema = lifecycle.turn_schema(request)
        self.assertEqual(schema["required"], ["id", "body_check"])
        self.assertEqual(schema["properties"]["id"]["const"], request["event"]["id"])
        self.assertNotIn("says", schema["properties"]["presentation"]["properties"])
        required_any = {tuple(sorted(branch["required"])) for branch in schema["anyOf"]}
        self.assertIn(("behavior",), required_any)
        self.assertIn(("need_deferral",), required_any)
        deferral = schema["properties"]["need_deferral"]
        self.assertEqual(deferral["oneOf"][0]["properties"]["need"]["enum"], ["hunger"])
        self.assertEqual(deferral["oneOf"][0]["properties"]["reason"]["minLength"], 1)

    def test_incoming_turn_schema_allows_spoken_presentation(self):
        event = {"id": "hi", "kind": "incoming", "text": "Hello.",
                 "at": (self.start + timedelta(seconds=1)).isoformat()}
        seen = []
        loop.wake_character(self.db, lambda req: seen.append(req) or {
            "id": "hi", "character_id": "mira", "body_check": CHECK, "reply": "Hi."},
            event=event, max_events=1)
        schema = lifecycle.turn_schema(seen[0])
        self.assertIn("says", schema["properties"]["presentation"]["properties"])
        self.assertIn({"required": ["presentation"]}, schema["anyOf"])

    def test_activity_due_schema_narrows_ops_and_id(self):
        def start_work(request):
            return {"id": request["event"]["id"], "character_id": "mira", "body_check": CHECK,
                    "behavior": {"choice": "select", "branch": "write"},
                    "activity": {"op": "start", "id": "write-verse", "kind": "writing",
                                 "state": "awake", "duration_seconds": 30,
                                 "data": {"topic": "verse"}}}

        self._idle_request()
        loop.wake_character(self.db, start_work, max_events=1)
        due = self.start + timedelta(seconds=4100)
        with loop.transaction(self.db) as conn:
            loop.advance(conn, loop.runtime_config(conn), due)
            request = loop.pending_request(conn)
        self.assertEqual(request["event"]["activity_due"], "write-verse")
        schema = lifecycle.turn_schema(request)
        activity = schema["properties"]["activity"]
        self.assertEqual(activity["properties"]["op"]["enum"],
                         ["complete", "interrupt", "extend", "resume"])
        self.assertEqual(activity["properties"]["id"]["const"], "write-verse")


class PacketOnlyContinuityTests(unittest.TestCase):
    """The prepared packet alone carries continuity: no chat history or host notes."""

    def test_recall_and_identity_survive_restart_in_the_packet_alone(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Mira\n")
        db = root / "state.db"
        start = datetime.now(timezone.utc) - timedelta(minutes=5)
        loop.initialize_character(db, card, character_id="mira", history_at=start.isoformat())
        event = {"id": "sky", "kind": "incoming", "text": "Look at the stars.",
                 "at": (start + timedelta(seconds=1)).isoformat()}

        def decide(request):
            return {"id": "sky", "character_id": "mira", "body_check": CHECK,
                    "reply": "I memorize the pattern.",
                    "remember": {"kind": "detailed", "summary": "The constellation Mira learned.",
                                 "details": "Seven stars in a ladle.", "cues": ["stars"]}}

        loop.wake_character(db, decide, event=event, max_events=1)

        # Fresh connection, no history argument: only the packet speaks.
        later = {"id": "later", "kind": "incoming", "text": "Do you remember the stars?",
                 "at": (start + timedelta(seconds=60)).isoformat()}
        seen = []
        loop.wake_character(db, lambda req: seen.append(req) or {
            "id": "later", "character_id": "mira", "body_check": CHECK, "reply": "Yes."},
            event=later, max_events=1)
        packet = seen[0]
        self.assertIn("identity_anchor", packet)
        memories = packet.get("recalled_memories") or []
        self.assertTrue(any("constellation" in json.dumps(m) for m in memories))


class MetricsTests(unittest.TestCase):
    """behavior-metrics counts rejections and separates silence from failure."""

    def test_silence_is_counted_apart_from_failure(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        card = root / "card.yaml"
        card.write_text("name: Mira\n")
        db = root / "state.db"
        start = datetime.now(timezone.utc) - timedelta(minutes=5)
        loop.initialize_character(db, card, character_id="mira", history_at=start.isoformat())
        from scripts.golem_loop_modules import behavior
        with loop.transaction(db) as conn:
            behavior.configure(conn, loop.runtime_config(conn),
                               {"interval_seconds": 30, "capabilities": ["read"], "contacts": {}},
                               start)
        at = start + timedelta(seconds=4000)
        with loop.transaction(db) as conn:
            loop.advance(conn, loop.runtime_config(conn), at)
        loop.wake_character(db, lambda req: {
            "id": req["event"]["id"], "character_id": "mira", "body_check": CHECK,
            "behavior": {"choice": "inactive", "reason": "Quiet is a real choice."}}, max_events=1)
        metrics = loop.execute(db, Namespace(command="behavior-metrics"))
        self.assertEqual(metrics["timer_evaluations"], 1)
        self.assertEqual(metrics["silent_evaluations"], 1)
        self.assertEqual(metrics["failed_evaluations"], 0)
        self.assertIsInstance(metrics["rejections_by_gate"], dict)
        self.assertEqual(metrics["opportunities_offered"], 0)
