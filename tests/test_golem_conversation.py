"""Regression tests for memory and conversational intent at the Golem runtime."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))

import golem  # noqa: E402


class TestGolemConversation(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        self.log = self.directory / "log.yaml"
        self.log.write_text("revision: 1\nmemories: {detailed: [], footnote: []}\nhistory: []\n")
        self.history = {}

    def tick(self, stimulus):
        card = golem.load_character(ROOT / "Characters/_template.yaml", None)
        state, _ = golem.overlay_log(card, self.log)
        result = golem.run_golem(state, stimulus, history=self.history)
        self.history = result["next_history"]
        return result

    def cli(self, stimulus, *args):
        result = subprocess.run(
            [
                sys.executable, "scripts/run.py", "golem",
                "--card", "Characters/_template.yaml", "--log", str(self.log),
                "--stimulus", json.dumps(stimulus), *args,
            ],
            cwd=ROOT, check=True, capture_output=True, text=True,
        )
        return json.loads(result.stdout)

    def test_spontaneous_urge_and_deliberate_restraint(self):
        with self.log.open("a") as stream:
            stream.write("relational_baselines: {friend: {emotional_safety: 80}}\n")
        stimulus = {
            "urge": {"action": "reach for a hug", "strength": 100},
            "caller_or_target": "friend", "willingness_to_be_seen": 80,
            "willingness_to_pursue": 85, "appraisal": {"delight": 90},
        }
        snapshot = self.tick(stimulus)["psychosomatic_snapshot"]
        self.assertEqual(snapshot["priority_arbitration"]["arbitration_status"], "impulse_override")
        self.assertEqual(snapshot["affective_state"]["primary_emotion"], "joy")
        self.assertEqual(snapshot["affective_state"]["initiative"], 85)
        self.assertEqual(snapshot["relational_vectors"]["friend"]["intimacy"], 80)
        deliberate = self.tick({**stimulus, "time_pressure": "deliberate"})["psychosomatic_snapshot"]
        self.assertEqual(deliberate["affective_state"]["impulse"], "reach for a hug")
        self.assertEqual(deliberate["priority_arbitration"]["arbitration_status"], "arbitrated")
        later = self.tick({"caller_or_target": "stranger", "willingness_to_be_seen": 100,
                           "appraisal": {"interest": 90}})["psychosomatic_snapshot"]
        self.assertNotEqual(later["affective_state"]["impulse"], "reach for a hug")
        stranger = later["relational_vectors"]["stranger"]
        self.assertEqual([stranger[key] for key in ("intimacy", "emotional_safety", "respect_competence")], [0, 0, 0])
        self.assertEqual(later["affective_state"]["emotions"]["interest"], 90)

    def test_concurrent_feelings_survive_decay_and_selective_revision(self):
        mix = {"pride": 80, "grief": 68, "gratitude": 54, "envy": 12}
        first = self.tick({"emotions": mix, "elapsed_ms": 0})
        emotions = first["psychosomatic_snapshot"]["affective_state"]["emotions"]
        self.assertEqual({name: emotions[name] for name in mix}, mix)
        later = self.tick({"emotions": {"pride": 0, "envy": 3}, "elapsed_ms": 10000})
        emotions = later["psychosomatic_snapshot"]["affective_state"]["emotions"]
        self.assertNotIn("pride", emotions)
        # Grief (1-day) and gratitude (authored ~3-hour half-life) barely decay in
        # 10 s; envy was selectively revised to 3.
        self.assertEqual([emotions[k] for k in ("grief", "gratitude", "envy")], [68, 54, 3])

    def test_full_body_localization_and_diffuse_discomfort(self):
        sites = {"scalp": {"tingle": 8}, "throat": {"tightness": 10}, "upper_back": {"ache": 11},
                 "abdomen": {"pressure": 14}, "left_hip": {"stiffness": 22},
                 "left_palm": {"warmth": 45, "pressure": 25}, "right_toe": {"cold": 12}}
        stimulus = {"somatic_map": sites, "noise_exposure": 70}
        body = self.tick(stimulus)["psychosomatic_snapshot"]["autonomic_state"]
        for site, sensations in sites.items():
            self.assertEqual(body["somatic_map"][site], sensations)
        self.assertEqual(body["somatic_map"]["ear"]["noise discomfort"], 70)
        self.assertEqual(len(body["primary_somatic_zones"]), 6)
        later = self.tick({})["psychosomatic_snapshot"]["autonomic_state"]["somatic_map"]
        self.assertNotIn("left_palm", later)
        self.assertIn("ear", later)

    def test_approved_low_pressure_memory_survives_reload_without_pressure_commit(self):
        memory = self.directory / "memory.json"
        memory.write_text(json.dumps({
            "id": "unusual-rhythms", "kind": "footnote",
            "summary": "A guest likes unusual rhythms.",
            "reason": "It gave her a way to connect.", "cues": ["Music"],
        }))
        result = self.cli({}, "--remember", str(memory), "--commit")
        self.assertTrue(result["golem_meta"]["memory_saved"])
        self.assertFalse(result["golem_meta"]["committed_to_log"])
        self.assertFalse(self.cli({}, "--remember", str(memory))["golem_meta"]["memory_saved"])

        self.assertNotIn("recalled_memories", self.tick({"memory_cues": ["weather"]}))
        recalled = self.tick({"memory_cues": [" music "]})["recalled_memories"]
        self.assertEqual(recalled, [{
            "id": "unusual-rhythms", "summary": "A guest likes unusual rhythms.", "kind": "footnote",
        }])
        log = yaml.safe_load(self.log.read_text())
        self.assertEqual(log["revision"], 2)
        self.assertEqual(log["history"], [])

    def test_curiosity_uses_carried_interest_and_yields_to_pushback(self):
        self.tick({"elapsed_ms": 0, "appraisal": {"interest": 90}})
        stimulus = {"elapsed_ms": 0, "conversation": {"open_topic": "music"}}
        curious = self.tick(stimulus)
        autonomic = curious["psychosomatic_snapshot"]["autonomic_state"]
        self.assertGreaterEqual(autonomic["arousal"], 40)
        self.assertEqual(autonomic["sexual_arousal"], 0)
        self.assertEqual(curious["conversation_intent"], {"intent": "ask", "topic": "music"})
        self.assertNotIn("conversation_intent", self.tick(stimulus))
        stimulus["conversation"]["open_topic"] = "rhythm"
        stimulus["conversation"]["conflict"] = "boundary"
        self.assertEqual(self.tick(stimulus)["conversation_intent"], {
            "intent": "push_back", "conflict": "boundary", "delivery": "deliberate",
        })
        del stimulus["conversation"]["conflict"]
        stimulus["threat_level"] = 90
        self.assertNotIn("conversation_intent", self.tick(stimulus))

    def test_event_clock_orders_ticks_and_applies_idle_decay(self):
        first = self.tick({"event_at": "2026-11-18T21:49:00-08:00", "appraisal": {"interest": 90, "unease": 80}})
        self.assertEqual(first["golem_meta"]["elapsed_ms"], 0)
        second = self.tick({"event_at": "2026-11-19T05:49:10Z"})
        self.assertEqual(second["next_history"]["event_sequence"], 2)
        self.assertEqual(second["golem_meta"]["elapsed_ms"], 10_000)
        self.assertGreater(second["next_history"]["appraisal_effects"]["interest"], 89)
        half_hour = self.tick({"event_at": "2026-11-19T06:19:00Z"})
        self.assertAlmostEqual(half_hour["next_history"]["appraisal_effects"]["unease"], 40)
        next_day = self.tick({"event_at": "2026-11-20T05:49:00Z"})
        self.assertAlmostEqual(next_day["next_history"]["appraisal_effects"]["interest"], 45)
        saved = dict(self.history)
        with self.assertRaisesRegex(ValueError, "earlier than the last processed event"):
            self.tick({"event_at": "2026-11-20T05:48:59Z"})
        self.assertEqual(self.history, saved)
