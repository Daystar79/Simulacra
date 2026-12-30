"""Expanded somatic engine: sensitive regions, thermal state, pleasure
sub-channels, and somatic discomfort channels."""

import unittest

from scripts import golem


def card(**overrides):
    base = {"name": "Rowan"}
    base.update(overrides)
    state, _ = golem.overlay_log(base, None)
    return state


class TestAnatomicalRegions(unittest.TestCase):
    def test_dedicated_sensitive_regions_register_locally(self):
        scene = {"elapsed_ms": 0, "somatic_map": {
            "breast": {"sensitivity": 60}, "neck": {"warmth": 55},
            "lip": {"tingling": 70}, "palm": {"pressure": 50}, "back": {"ache": 65},
        }}
        mapped = golem.run_golem(card(), scene, {}, {})["psychosomatic_snapshot"]["autonomic_state"]["somatic_map"]
        for region, sensation in (("breast", "sensitivity"), ("neck", "warmth"), ("lip", "tingling"),
                                  ("palm", "pressure"), ("back", "ache")):
            self.assertEqual(mapped[region][sensation], {"breast": 60, "neck": 55, "lip": 70, "palm": 50, "back": 65}[
                region])

    def test_skin_and_whole_body_remain_diffuse_layer(self):
        scene = {"elapsed_ms": 0, "somatic_map": {"skin": {"warmth": 40}, "whole_body": {"tingling": 30}}}
        mapped = golem.run_golem(card(), scene, {}, {})["psychosomatic_snapshot"]["autonomic_state"]["somatic_map"]
        self.assertEqual(mapped["skin"]["warmth"], 40)
        self.assertEqual(mapped["whole_body"]["tingling"], 30)

    def test_plural_region_names_degrade_with_warning(self):
        tick = golem.run_golem(card(), {"elapsed_ms": 0, "somatic_map": {"hands": {"warmth": 50}}}, {}, {})
        mapped = tick["psychosomatic_snapshot"]["autonomic_state"]["somatic_map"]
        self.assertNotIn("hands", mapped)
        self.assertTrue(any("hands" in w for w in tick["golem_meta"]["stimulus_warnings"]))

    def test_legacy_tactile_contact_reports_unlocalized_skin_contact(self):
        tick = golem.run_golem(card(canon_adult=True, age=30, biological_sex="female"),
                               {"elapsed_ms": 0, "tactile_contact": 60}, {}, {})
        mapped = tick["psychosomatic_snapshot"]["autonomic_state"]["somatic_map"]
        self.assertEqual(mapped, {"skin": {"contact": 60}})
        auto = tick["psychosomatic_snapshot"]["autonomic_state"]
        self.assertEqual(auto["sexual_arousal"], 0)

    def test_active_touch_trace_populates_tactile_contact_instead_of_zeroing_it(self):
        state = card(canon_adult=True, age=30, biological_sex="female")
        touch = {"intensity": 60, "quality": "pressure", "region": "left_hand", "contact": "person"}
        tick = golem.run_golem(state, {"elapsed_ms": 0, "senses": {"touch": touch}}, {}, {})
        self.assertEqual(tick["next_history"]["tactile_contact"], 60)
        mapped = tick["psychosomatic_snapshot"]["autonomic_state"]["somatic_map"]
        self.assertEqual(mapped, {"left_hand": {"pressure": 60}})
        later = golem.run_golem(state, {"elapsed_ms": 0}, history=tick["next_history"])
        self.assertGreater(later["next_history"]["tactile_contact"], 0)

    def test_gentle_touch_triggers_local_response_and_oxytocin_only_when_context_supports_it(self):
        state = card(canon_adult=True, age=30, biological_sex="female")
        state["relational_baselines"] = {"friend": {"emotional_safety": 80}}
        touch = {"intensity": 6, "quality": "pressure", "region": "left_hand",
                 "contact": "person", "sustained": True}
        event = {"event_at": "2026-12-18T12:00:00+00:00", "event_label": "touch",
                 "caller_or_target": "friend", "senses": {"touch": touch}}
        initial = golem.run_golem(state, event)
        snapshot = initial["psychosomatic_snapshot"]["autonomic_state"]
        self.assertEqual(snapshot["somatic_map"], {
            "left_hand": {"pressure": 6, "warmth": 2, "easing tension": 2},
        })
        self.assertGreater(snapshot["endocrine_state"]["oxytocin"], 15)
        self.assertGreater(initial["next_history"]["hormone_targets"]["oxytocin"], 15)
        self.assertEqual(snapshot["sexual_arousal"], 0)
        same = golem.run_golem(state, event, history=initial["next_history"])
        self.assertEqual(same["next_history"]["hormones"]["oxytocin"], initial["next_history"]["hormones"]["oxytocin"])

        neutral_cases = (
            {**event, "caller_or_target": "stranger"},
            {**event, "threat_level": 60},
            {**event, "senses": {"touch": {**touch, "contact": "object"}}},
            {**event, "senses": {"touch": {**touch, "quality": "vibration", "intensity": 60}}},
        )
        for sample in neutral_cases:
            response = golem.run_golem(state, sample)["psychosomatic_snapshot"]["autonomic_state"]
            self.assertIn("left_hand", response["somatic_map"])
            self.assertNotIn("warmth", response["somatic_map"]["left_hand"])
            self.assertEqual(response["endocrine_state"]["oxytocin"], 15)


class TestThermalState(unittest.TestCase):
    def test_positive_contact_delta_warms_body(self):
        auto = golem.run_golem(card(), {"elapsed_ms": 0, "thermal_contact": 40}, {}, {})[
            "psychosomatic_snapshot"]["autonomic_state"]
        self.assertGreater(auto["body_temperature"], 50)
        self.assertIn("warmth", auto["somatic_map"].get("skin", {}))

    def test_negative_contact_delta_chills_body(self):
        auto = golem.run_golem(card(), {"elapsed_ms": 0, "thermal_contact": -40}, {}, {})[
            "psychosomatic_snapshot"]["autonomic_state"]
        self.assertLess(auto["body_temperature"], 50)
        self.assertIn("chill", auto["somatic_map"].get("skin", {}))

    def test_temperature_relaxes_toward_neutral(self):
        state = card()
        warm = golem.run_golem(state, {"elapsed_ms": 0, "thermal_contact": 40}, {}, {})
        temp = warm["next_history"]["body_temperature"]
        cooled = golem.run_golem(state, {"elapsed_ms": 30 * 60_000}, {},
                                 {"body_temperature": temp})
        self.assertLess(cooled["next_history"]["body_temperature"], temp)
        self.assertGreaterEqual(cooled["next_history"]["body_temperature"], 50)

    def test_invalid_thermal_delta_degrades_with_warning(self):
        tick = golem.run_golem(card(), {"elapsed_ms": 0, "thermal_contact": 150}, {}, {})
        self.assertEqual(tick["psychosomatic_snapshot"]["autonomic_state"]["body_temperature"], 50)
        self.assertTrue(any("thermal_contact" in w for w in tick["golem_meta"]["stimulus_warnings"]))
        tick = golem.run_golem(card(), {"elapsed_ms": 0, "thermal_contact": 1.5}, {}, {})
        self.assertTrue(any("thermal_contact" in w for w in tick["golem_meta"]["stimulus_warnings"]))


class TestPleasureSubchannels(unittest.TestCase):
    def test_subchannels_recorded_and_decay(self):
        state = card()
        tick = golem.run_golem(state, {"elapsed_ms": 0, "social_comfort": 70,
                                       "playful_stimulation": 60, "visceral_comfort": 80}, {}, {})
        auto = tick["psychosomatic_snapshot"]["autonomic_state"]
        self.assertEqual((auto["social_comfort"], auto["playful_stimulation"], auto["visceral_comfort"]),
                         (70, 60, 80))
        later = golem.run_golem(state, {"elapsed_ms": 4 * 60_000}, {},
                                {key: auto[key] for key in ("social_comfort", "playful_stimulation", "visceral_comfort")})
        self.assertLess(later["psychosomatic_snapshot"]["autonomic_state"]["social_comfort"], 70)

    def test_comfort_never_spikes_sexual_channels(self):
        tick = golem.run_golem(card(canon_adult=True, age=30, biological_sex="female"),
                               {"elapsed_ms": 0, "social_comfort": 100, "visceral_comfort": 100}, {}, {})
        auto = tick["psychosomatic_snapshot"]["autonomic_state"]
        self.assertEqual(auto["sexual_pleasure"], 0)
        self.assertEqual(auto["sexual_arousal"], 0)


class TestSomaticDiscomfort(unittest.TestCase):
    def test_discomfort_channels_are_body_state_not_emotion(self):
        tick = golem.run_golem(card(), {"elapsed_ms": 0, "headache": 80,
                                       "ocular_fatigue": 60, "musculoskeletal_soreness": 70}, {}, {})
        auto = tick["psychosomatic_snapshot"]["autonomic_state"]
        self.assertEqual((auto["headache"], auto["ocular_fatigue"], auto["musculoskeletal_soreness"]), (80, 60, 70))
        self.assertEqual(auto["emotional_distress"], 0)
        self.assertGreater(auto["stress"], 0)  # reacts only as physical load
        self.assertEqual(auto["somatic_map"]["head"]["ache"], 80)
        self.assertEqual(auto["somatic_map"]["eye"]["strain"], 60)
        self.assertEqual(auto["somatic_map"]["back"]["soreness"], 70)

    def test_discomfort_decays_with_own_half_life(self):
        state = card()
        tick = golem.run_golem(state, {"elapsed_ms": 0, "headache": 80}, {}, {})
        level = tick["next_history"]["headache"]
        later = golem.run_golem(state, {"elapsed_ms": 40 * 60_000}, {}, {"headache": level})
        self.assertLess(later["next_history"]["headache"], level)


if __name__ == "__main__":
    unittest.main()
