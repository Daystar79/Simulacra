"""Token reduction pass 2: Golem-computed packet facts, static guidance prefix.

Covers: pre-selected pressing body cue, humanized-only scene time, the
openness estimate label, near-empty block collapsing, and the cacheable
static guidance block.
"""

import unittest

from scripts import golem
from scripts.golem_loop_modules import projection


def card(**overrides):
    base = {"name": "Rowan", "canon_adult": True, "age": 30, "biological_sex": "female"}
    base.update(overrides)
    state, _ = golem.overlay_log(base, None)
    state["relational_baselines"] = {"friend": {"emotional_safety": 80}}
    return state


def request_for(state, stimulus, scene_time=None):
    tick = golem.run_golem(state, stimulus, {}, {})
    return {
        "event": {"id": "t1", "kind": "incoming", "at": "2026-12-27T12:00:00+00:00", "text": "hi",
                  "stimulus": stimulus},
        "at": "2026-12-27T12:00:00+00:00",
        "tick": tick,
        "scene_time": scene_time or {"elapsed_seconds": 300, "elapsed": "5 minutes",
                                     "subjective_elapsed": "an hour", "time_scale": 12.0,
                                     "seconds_since_last_incoming": 300,
                                     "since_last_incoming": "5 minutes",
                                     "subjective_since_last_incoming": "an hour"},
        "static_guidance": {"hunger": "H", "body_feedback": "B", "voice_discipline": "V"},
    }


class TestPressingBodyCue(unittest.TestCase):
    def test_golem_preselects_the_strongest_tell(self):
        touch = {"intensity": 60, "quality": "pressure", "region": "left_hand", "contact": "person"}
        ctx = projection.decision_context(request_for(card(), {"elapsed_ms": 0, "senses": {"touch": touch}}))
        self.assertEqual(ctx["body"]["pressing_body_cue"],
                         "What presses on your body hardest right now: pressure in your left hand — strong (60/100).")
        self.assertNotIn("where_you_feel_it", ctx["body"])


class TestSceneTime(unittest.TestCase):
    def test_raw_seconds_and_scale_are_dropped_from_the_packet(self):
        ctx = projection.decision_context(request_for(card(), {"elapsed_ms": 0}))
        scene = ctx["scene_time"]
        for raw in ("elapsed_seconds", "seconds_since_someone_last_spoke", "how_time_is_moving_for_you"):
            self.assertNotIn(raw, scene)
        self.assertEqual(scene["elapsed"], "5 minutes")
        self.assertEqual(scene["how_long_it_felt"], "an hour")
        self.assertEqual(scene["since_someone_last_spoke"], "5 minutes")
        self.assertEqual(scene["how_long_that_felt"], "an hour")


class TestOpennessEstimate(unittest.TestCase):
    def test_intimacy_is_labeled_as_estimate_only_when_not_host_supplied(self):
        state = card()
        ctx = projection.decision_context(request_for(state, {"elapsed_ms": 0, "caller_or_target": "friend"}))
        vector = ctx["relational_vectors"]["friend"]
        self.assertTrue(vector["openness_is_estimate"])
        self.assertGreater(vector["intimacy"], 0)
        explicit = projection.decision_context(request_for(
            state, {"elapsed_ms": 0, "caller_or_target": "friend", "willingness_to_be_seen": 42}))
        vector = explicit["relational_vectors"]["friend"]
        self.assertFalse(vector["openness_is_estimate"])
        self.assertEqual(vector["intimacy"], 42)


class TestBlockCollapsing(unittest.TestCase):
    def test_single_competing_drive_is_omitted(self):
        req = request_for(card(), {"elapsed_ms": 0})
        snapshot = req["tick"]["psychosomatic_snapshot"]
        snapshot["priority_arbitration"]["competing_drives"] = [{"plain": "only", "salience": 10}]
        self.assertNotIn("competing_drives", projection.decision_context(req))
        snapshot["priority_arbitration"]["competing_drives"] = [{"plain": "one", "salience": 10},
                                                                 {"plain": "two", "salience": 8}]
        self.assertIn("competing_drives", projection.decision_context(req))


class TestStaticGuidancePrefix(unittest.TestCase):
    def test_static_guidance_lives_in_the_cacheable_prefix(self):
        req = request_for(card(), {"elapsed_ms": 0})
        split = projection.prompt_cache_split(req)
        self.assertIn("static_guidance", split["static_prefix"])
        self.assertNotIn("static_guidance", split["dynamic_turn"])
        self.assertEqual(split["static_prefix"]["static_guidance"],
                         {"hunger": "H", "body_feedback": "B", "voice_discipline": "V"})
        again = projection.prompt_cache_split(request_for(card(), {"elapsed_ms": 0}))
        self.assertEqual(split["prefix_hash"], again["prefix_hash"])


if __name__ == "__main__":
    unittest.main()
