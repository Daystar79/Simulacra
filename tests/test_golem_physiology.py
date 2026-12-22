"""Adult physiology fidelity: summation, transfer, tactile input, resolution."""

import unittest

import yaml

from scripts import golem


def adult(**card):
    state, _ = golem.overlay_log({"age": 32, "canon_adult": True, **card}, None)
    return state


class TestPhysiologyFidelity(unittest.TestCase):
    def setUp(self):
        self.realms = yaml.safe_load(golem.REALM_DATA_PATH.read_text())

    def tick(self, history=None, minutes=0, **stimulus):
        stimulus.setdefault("elapsed_ms", 0)
        if minutes:
            stimulus.pop("elapsed_ms")
            stimulus["elapsed_ms"] = minutes * 60_000
        result = golem.run_golem(adult(), stimulus, self.realms, history or {})
        return result["next_history"], result["psychosomatic_snapshot"]["autonomic_state"]

    def test_inhibitory_inputs_summate_sub_additively(self):
        # The combiner itself keeps a single input exact and saturates pairs.
        self.assertEqual(golem.combine_levels(50), 50)
        self.assertEqual(golem.combine_levels(40, 40), 64)
        self.assertLess(golem.combine_levels(60, 60), 92)
        # In the body, moderate parallel inhibitors add up instead of the
        # strongest one max-gating the rest away.
        disgust, _ = self.tick(appraisal={"disgust": 40})
        unease, _ = self.tick(appraisal={"unease": 40})
        both, _ = self.tick(appraisal={"disgust": 40, "unease": 40})
        self.assertGreater(both["sexual_inhibition"], max(disgust["sexual_inhibition"],
                                                          unease["sexual_inhibition"]))

    def test_excitation_transfer_only_in_appetitive_context(self):
        # Any arousal from strenuous exertion stays purely non-sexual when no
        # attraction appraisal is present.
        plain, _ = self.tick(exertion=90)
        self.assertEqual(plain["sexual_excitation"], 0)
        # The same exertion amplifies the response to an attraction cue.
        drawn, _ = self.tick(exertion=90, appraisal={"attraction": 60})
        calm, _ = self.tick(appraisal={"attraction": 60})
        self.assertGreater(drawn["sexual_excitation"], calm["sexual_excitation"])

    def test_tactile_pleasure_excites_without_attraction(self):
        # Direct stimulation produces a genital response on its own; half the
        # reported pleasure by default.
        history, body = self.tick(sexual_pleasure=60)
        self.assertEqual(history["sexual_excitation"], 30)
        self.assertGreater(body["sexual_arousal"], 0)
        # An explicit host-supplied arousal reading is authoritative and is
        # not inflated on top of the tactile estimate.
        history, _ = self.tick(sexual_pleasure=60, sexual_arousal=60)
        self.assertEqual(history["sexual_excitation"], 60)

    def test_resolution_phase_clears_excitation_faster(self):
        peak_state = adult()
        settling = {"sexual_excitation": 80, "sexual_drive": 50}
        recovering = dict(settling, orgasm_recovery_minutes_left=8,
                          orgasm_recovery_duration=10)
        for history in (settling, recovering):
            result = golem.run_golem(peak_state, {"elapsed_ms": (6) * 60_000},
                                     self.realms, history)
            history.update(result["next_history"])
        self.assertAlmostEqual(settling["sexual_excitation"], 80 * 2 ** -0.5)
        self.assertLess(recovering["sexual_excitation"], settling["sexual_excitation"])

    def test_sleep_excitation_scales_with_drive(self):
        low, _ = self.tick({"sexual_drive": 10, "minutes_asleep": 75},
                           activity="sleeping", minutes=75)
        high, _ = self.tick({"sexual_drive": 90, "minutes_asleep": 75},
                            activity="sleeping", minutes=75)
        self.assertGreater(high["sexual_excitation"], 0)
        self.assertGreater(high["sexual_excitation"], low["sexual_excitation"])

    def test_post_coital_somnolence_scales_with_peak_intensity(self):
        before, before_body = self.tick(sexual_pleasure=0)
        _, gentle = self.tick(before, sexual_pleasure=85)
        _, intense = self.tick(before, sexual_pleasure=100)
        self.assertTrue(gentle["orgasm"] and intense["orgasm"])
        self.assertGreater(intense["fatigue"], gentle["fatigue"])
        self.assertGreaterEqual(intense["fatigue"] - before_body["fatigue"], 11)


if __name__ == "__main__":
    unittest.main()


class TestStressAndEnduranceFidelity(unittest.TestCase):
    def setUp(self):
        self.realms = yaml.safe_load(golem.REALM_DATA_PATH.read_text())
        self.state, _ = golem.overlay_log({"age": 32, "canon_adult": True}, None)

    def history(self, **stimulus):
        result = golem.run_golem(self.state, stimulus, self.realms, stimulus.pop("history", {}) or {})
        return result["next_history"], result["psychosomatic_snapshot"]["autonomic_state"]

    def test_cortisol_clears_over_roughly_an_hour(self):
        # A strong stressor raises cortisol well above baseline.
        crisis = {"elapsed_ms": (20) * 60_000, "threat_level": 80}
        peak, _ = self.history(**dict(crisis))
        self.assertGreater(peak["cortisol"], 35)
        # From an identical raised level, an hour of calm closes about three
        # quarters of the gap to the calm target and another 45 minutes
        # halves it again: a 45-minute decay half-life, not the pre-fidelity
        # 20-minute constant.
        calm_45 = golem.run_golem(self.state, {"elapsed_ms": (45) * 60_000},
                                  self.realms, {"cortisol": 60.0})["next_history"]
        calm_90 = golem.run_golem(self.state, {"elapsed_ms": (90) * 60_000},
                                  self.realms, {"cortisol": 60.0})["next_history"]
        self.assertLess(calm_45["cortisol"], 50)
        self.assertLess(calm_90["cortisol"], calm_45["cortisol"])
        # Each 45 calm minutes halves the remaining distance to the calm
        # target: 2 ** (elapsed / half_life) with half_life 45.
        self.assertAlmostEqual(3 * (60 - calm_45["cortisol"]),
                               2 * (60 - calm_90["cortisol"]), delta=3)
        card = dict(self.state)
        card["physiology_calibration"] = {"cortisol_decay_half_life_minutes": 0}
        self.assertRaises(ValueError, golem.overlay_log, card, None)

    def test_busy_and_quiet_replays_converge(self):
        # Fix 3 acceptance check: physiology integrates over the clock, not
        # the event count. The same simulated hour, replayed as a busy scene
        # (twelve five-minute turns) and a quiet one (a single hourly tick),
        # must land on the same body.
        realms = yaml.safe_load(golem.REALM_DATA_PATH.read_text())
        state, _ = golem.overlay_log({"name": "Rowan", "age": 30, "canon_adult": True}, None)
        start = {"hunger": 20.0, "last_fatigue": 15.0, "sleep_debt": 30.0,
                 "physical_pleasure": 50, "cortisol": 55.0}

        def replay(minutes, history):
            return golem.run_golem(state, {"elapsed_ms": minutes * 60_000}, realms, history)["next_history"]

        busy = dict(start)
        for _ in range(12):
            busy = replay(5, busy)
        quiet = replay(60, dict(start))
        for key in ("hunger", "last_fatigue", "sleep_debt", "physical_pleasure", "cortisol"):
            self.assertAlmostEqual(busy[key], quiet[key], delta=0.5, msg=key)

    def test_a_full_day_without_sleep_is_exhausting(self):
        half = golem.run_golem(self.state, {"elapsed_ms": (12 * 60) * 60_000}, self.realms, {})
        clock = golem.run_golem(self.state, {"elapsed_ms": (12 * 60) * 60_000}, self.realms,
                                half["next_history"])
        day = clock["next_history"]
        body = clock["psychosomatic_snapshot"]["autonomic_state"]
        self.assertGreaterEqual(day["sleep_debt"], 60)
        # Exhaustion registers well before collapse: a 24-hour stretch is
        # already substantially impairing.
        self.assertGreater(body["exhaustion"], 30)
        # A normal active day leaves exhaustion alone.
        usual = golem.run_golem(self.state, {"elapsed_ms": (16 * 60) * 60_000}, self.realms, {})
        self.assertEqual(usual["psychosomatic_snapshot"]["autonomic_state"]["exhaustion"], 0)

    def test_named_complex_emotions_persist_on_authored_half_lives(self):
        history = {"felt_emotions": {"jealousy": 80, "affection": 90, "flibbertigibbet": 80}}
        result = golem.run_golem(adult(), {"elapsed_ms": 30 * 60_000}, self.realms, history)
        felt = result["next_history"]["felt_emotions"]
        # Jealousy half-life is ~30 scene minutes: 80 -> 40 after 30 minutes.
        self.assertAlmostEqual(felt["jealousy"], 40, delta=1)
        # Affection lasts about a scene day: nearly intact after half an hour.
        self.assertAlmostEqual(felt["affection"], 88.7, delta=0.5)
        # Unknown names keep the 10-second default half-life and vanish.
        self.assertNotIn("flibbertigibbet", felt)
        # Named feelings surface in the affective mix and can lead it.
        emotions = result["psychosomatic_snapshot"]["affective_state"]["emotions"]
        self.assertIn("jealousy", emotions)
        self.assertIn("affection", emotions)

    def test_moderate_threat_clips_excitation_below_ceiling(self):
        resting = golem.run_golem(self.state, {"elapsed_ms": 0, "sexual_arousal": 80},
                                  self.realms, {})
        self.assertEqual(resting["psychosomatic_snapshot"]["autonomic_state"]["sexual_arousal"], 80)
        # The same carried arousal under a moderate threat (50) is clipped by
        # the shock ceiling (default multiplier 1.5) instead of passing 100.
        wary = golem.run_golem(self.state, {"elapsed_ms": 0, "threat_level": 50},
                               self.realms, resting["next_history"])
        response = wary["psychosomatic_snapshot"]["autonomic_state"]
        carried = wary["next_history"]["sexual_excitation"]
        self.assertLess(carried, 80)
        self.assertLessEqual(carried, 1.5 * (100 - 50))
        self.assertLess(response["sexual_arousal"], resting["psychosomatic_snapshot"]["autonomic_state"]["sexual_arousal"])


class TestFiveSenses(unittest.TestCase):
    def test_all_channels_have_independent_traces_and_neutral_physiology(self):
        state, _ = golem.overlay_log({"age": 30, "sensory_sensitivity": {"smell": 50}}, None)
        senses = {
            "sight": {"intensity": 60, "quality": "motion"},
            "hearing": {"intensity": 60, "quality": "rhythm"},
            "smell": {"intensity": 60, "quality": "earthy"},
            "taste": {"intensity": 60, "quality": "bitter"},
            "touch": {"intensity": 60, "quality": "texture"},
        }
        baseline = golem.run_golem(state, {})
        noticed = golem.run_golem(state, {"senses": senses})
        self.assertEqual(set(noticed["golem_meta"]["senses"]), set(senses))
        self.assertEqual(noticed["golem_meta"]["senses"]["smell"]["intensity"], 30)
        self.assertIn("Taste (bitter): 60/100", noticed["golem_meta"]["emitted_cues"])
        self.assertEqual(baseline["psychosomatic_snapshot"]["affective_state"],
                         noticed["psychosomatic_snapshot"]["affective_state"])
        history = noticed["next_history"]
        later = golem.run_golem(state, {"elapsed_ms": 20_000}, history=history)["golem_meta"]["senses"]
        self.assertNotIn("sight", later)
        self.assertNotIn("hearing", later)
        self.assertGreater(later["taste"]["intensity"], later["touch"]["intensity"])

    def test_sustained_input_adapts_and_sleep_attenuates_detection(self):
        state, _ = golem.overlay_log({}, None)
        sound = {"hearing": {"intensity": 80, "quality": "rumble", "sustained": True}}
        arrival = golem.run_golem(state, {"event_label": "first", "senses": sound})
        history = arrival["next_history"]
        later = golem.run_golem(state, {"event_label": "repeat", "senses": sound, "elapsed_ms": 30_000}, history=history)
        self.assertEqual(later["golem_meta"]["senses"]["hearing"]["intensity"], 50)
        origin = later["golem_meta"]["senses"]["hearing"]["provenance"]
        self.assertEqual(origin, {"source": "standalone", "event_id": "first"})
        legacy = {"senses": {"hearing": {key: value for key, value in history["senses"]["hearing"].items()
                                          if key != "provenance"}}}
        carried = golem.run_golem(state, {"elapsed_ms": 1000}, history=legacy)
        self.assertNotIn("provenance", carried["golem_meta"]["senses"]["hearing"])
        with self.assertRaisesRegex(ValueError, "documented observation"):
            golem.run_golem(state, {"senses": {"hearing": {"intensity": 50, "provenance": origin}}})
        asleep = golem.run_golem(
            state, {"activity": "sleeping", "senses": {"sight": {"intensity": 100}}}, history=later["next_history"])
        self.assertNotIn("sight", asleep["golem_meta"]["senses"])
        self.assertLess(asleep["golem_meta"]["senses"]["hearing"]["intensity"], 50)
        cleared = golem.run_golem(state, {"senses": {"hearing": {"intensity": 0}}}, history=later["next_history"])
        self.assertNotIn("senses", cleared["next_history"])
        with self.assertRaisesRegex(ValueError, "quality"):
            golem.run_golem(state, {"senses": {"smell": {"intensity": 50, "quality": "umami"}}})

    def test_food_aroma_contributes_to_flavor_without_merging_ambient_smell(self):
        state, _ = golem.overlay_log({}, None)
        muted, _ = golem.overlay_log({"sensory_sensitivity": {"smell": 0}}, None)
        observations = {"senses": {
            "taste": {"intensity": 40, "quality": "bitter", "aroma": {"intensity": 80, "quality": "smoky"}},
            "smell": {"intensity": 100, "quality": "floral", "sustained": True},
        }}
        normal = golem.run_golem(state, observations)
        muted_result = golem.run_golem(muted, observations)
        flavor = normal["golem_meta"]["flavor"]
        self.assertEqual(flavor["aroma_quality"], "smoky")
        self.assertEqual(normal["golem_meta"]["senses"]["smell"]["quality"], "floral")
        self.assertEqual(normal["golem_meta"]["senses"]["taste"], muted_result["golem_meta"]["senses"]["taste"])
        self.assertEqual(muted_result["golem_meta"]["flavor"]["aroma_intensity"], 0)
        self.assertGreater(flavor["intensity"], muted_result["golem_meta"]["flavor"]["intensity"])

        history = normal["next_history"]
        later = golem.run_golem(state, {"elapsed_ms": 18_000}, history=history)
        self.assertEqual(later["golem_meta"]["flavor"]["aroma_intensity"], 40)
        fresh = golem.run_golem(state, {"senses": {"taste": {"intensity": 30, "quality": "salty"}}}, history=history)
        self.assertNotIn("flavor", fresh["golem_meta"])
        self.assertIn("smell", fresh["golem_meta"]["senses"])
        with self.assertRaisesRegex(ValueError, "senses.taste.aroma"):
            golem.run_golem(state, {"senses": {"taste": {"intensity": 0, "aroma": {"intensity": True}}}})


class TestHormoneRegulation(unittest.TestCase):
    """The seven regulatory hormones: dynamics and their behavioral gates."""

    def setUp(self):
        self.realms = yaml.safe_load(golem.REALM_DATA_PATH.read_text())
        self.state, _ = golem.overlay_log({"age": 32, "canon_adult": True}, None)

    def tick(self, history=None, **stimulus):
        stimulus.setdefault("elapsed_ms", 0)
        result = golem.run_golem(self.state, stimulus, self.realms, history or {})
        return result["next_history"], result["psychosomatic_snapshot"]

    def test_snapshot_exposes_all_endocrine_fields(self):
        _, snapshot = self.tick()
        endocrine = snapshot["autonomic_state"]["endocrine_state"]
        for name in ("estradiol", "testosterone", "cortisol", "adrenaline", "dopamine",
                     "serotonin", "oxytocin", "vasopressin", "endorphins", "melatonin"):
            self.assertIn(name, endocrine)
            self.assertGreaterEqual(endocrine[name], 0)
            self.assertLessEqual(endocrine[name], 100)
        # run_golem schema-validates the snapshot, so the fields above are
        # also schema-required; history carries the fractional levels.
        history, _ = self.tick()
        self.assertEqual(set(history["hormones"]),
                         {"adrenaline", "dopamine", "serotonin", "oxytocin",
                          "vasopressin", "endorphins", "melatonin"})

    def test_adrenaline_can_amplify_pressure_and_clears(self):
        history = {"hormones": {"adrenaline": 80.0}}
        _, excited = self.tick(history, threat_level=10)
        self.assertFalse(excited["autonomic_state"]["autonomic_surge"])
        self.assertEqual(excited["autonomic_state"]["pressure_band"], "open")
        _, snapshot = self.tick(history, threat_level=70)
        self.assertTrue(snapshot["autonomic_state"]["autonomic_surge"])
        self.assertEqual(snapshot["autonomic_state"]["cognitive_regime"], "reactive")
        # Under calm conditions the same spike decays on the decay half-life.
        calm, _ = self.tick({"hormones": {"adrenaline": 80.0}},
                              elapsed_ms=60 * 60_000)
        self.assertLess(calm["hormones"]["adrenaline"], 20)

    def test_bodily_overload_can_brace_without_activating_a_defensive_stance(self):
        _, snapshot = self.tick(physical_pain=100, threat_level=10)
        self.assertEqual(snapshot["autonomic_state"]["cognitive_regime"], "reactive")
        self.assertEqual(snapshot["autonomic_state"]["involuntary_response"], "brace")
        self.assertEqual(snapshot["subconscious_bias"]["bias_state"], "DORMANT")
        self.assertEqual(snapshot["subconscious_bias"]["defense_posture"], "none")
        self.assertEqual(snapshot["psychology"]["mode"], "dormant")

    def test_timestamped_threat_starts_at_arrival_and_cortisol_follows_sustained_load(self):
        def tick(at, history=None, **stimulus):
            return golem.run_golem(self.state, {"event_at": at, **stimulus},
                                   self.realms, history)["next_history"]

        baseline = tick("2026-12-14T10:00:00+00:00")
        shock = {"threat_level": 100, "social_pressure": 100, "exertion": 100}
        immediate = tick("2026-12-14T10:00:00+00:00", baseline, **shock)
        after_gap = tick("2026-12-14T12:00:00+00:00", baseline, **shock)
        quiet = tick("2026-12-14T12:00:00+00:00", baseline)
        self.assertEqual(after_gap["cortisol"], quiet["cortisol"])
        self.assertAlmostEqual(after_gap["hormones"]["adrenaline"], immediate["hormones"]["adrenaline"])
        self.assertGreater(after_gap["hormones"]["adrenaline"], quiet["hormones"]["adrenaline"])

        repeated = tick("2026-12-14T12:00:00+00:00", after_gap, **shock)
        self.assertEqual(repeated["hormones"]["adrenaline"], after_gap["hormones"]["adrenaline"])
        sustained = tick("2026-12-14T12:15:00+00:00", repeated, **shock)
        self.assertGreater(sustained["cortisol"], repeated["cortisol"])
        resolved = tick("2026-12-14T12:15:00+00:00", sustained, exertion=0)
        recovered = tick("2026-12-14T13:00:00+00:00", resolved, exertion=0)
        self.assertLess(recovered["cortisol"], sustained["cortisol"])
        self.assertLess(recovered["hormones"]["adrenaline"], sustained["hormones"]["adrenaline"])

    def test_timestamped_comfort_and_exertion_only_change_slow_targets_at_arrival(self):
        start = "2026-12-14T10:00:00+00:00"
        at = "2026-12-14T10:45:00+00:00"
        # Older profiles already have a timestamp and hormone levels, but no targets.
        legacy = {**self.tick()[0], "last_event_at": start}
        def tick(value, history, **stimulus):
            return golem.run_golem(self.state, {"event_at": value, **stimulus},
                                   self.realms, history)["next_history"]

        quiet = tick(at, legacy)
        change = {"social_comfort": 90, "exertion": 80}
        active = tick(at, legacy, **change)
        continued = tick("2026-12-14T11:00:00+00:00", active, **change)
        for name in ("oxytocin", "endorphins", "serotonin"):
            self.assertEqual(active["hormones"][name], quiet["hormones"][name])
            self.assertGreater(active["hormone_targets"][name], quiet["hormone_targets"][name])
            self.assertGreater(continued["hormones"][name], active["hormones"][name])

    def test_oxytocin_rises_with_social_comfort_and_calms_stress(self):
        _, plain = self.tick(emotional_distress=60)
        _, comforted = self.tick({"hormones": {"oxytocin": 75.0}}, emotional_distress=60)
        self.assertGreater(comforted["autonomic_state"]["endocrine_state"]["oxytocin"], 70)
        self.assertLess(comforted["autonomic_state"]["stress"],
                        plain["autonomic_state"]["stress"])

    def test_serotonin_raises_the_reactive_gate(self):
        # The same distress lands near stress 72: below the surge ceiling, so
        # only the serotonin-adjusted bypass gate decides the regime.
        stimulus = {"threat_level": 10, "social_pressure": 20, "emotional_distress": 60}
        _, low = self.tick({"hormones": {"serotonin": 5.0}}, **stimulus)
        _, high = self.tick({"hormones": {"serotonin": 95.0}}, **stimulus)
        self.assertEqual(low["autonomic_state"]["cognitive_regime"], "reactive")
        self.assertEqual(high["autonomic_state"]["cognitive_regime"], "deliberative")

    def test_dopamine_lifts_pursuit_above_resting(self):
        stimulus = {"appraisal": {"interest": 10}}
        base, base_snap = self.tick({}, **stimulus)
        boosted, boosted_snap = self.tick({"hormones": {"dopamine": 80.0}}, **stimulus)
        self.assertGreater(boosted["hormones"]["dopamine"], base["hormones"]["dopamine"])
        self.assertGreater(boosted_snap["affective_state"]["initiative"],
                           base_snap["affective_state"]["initiative"])

    def test_new_orgasm_pulses_dopamine_and_recovery_does_not_repeat_it(self):
        baseline, _ = self.tick()
        peak, snapshot = self.tick(baseline, sexual_pleasure=100)
        self.assertTrue(snapshot["autonomic_state"]["orgasm"])
        self.assertGreater(peak["hormones"]["dopamine"], baseline["hormones"]["dopamine"])
        repeated, snapshot = self.tick(peak, sexual_pleasure=100)
        self.assertFalse(snapshot["autonomic_state"]["orgasm"])
        self.assertEqual(repeated["hormones"]["dopamine"], peak["hormones"]["dopamine"])
        recovered, _ = self.tick(repeated, elapsed_ms=15 * 60_000)
        self.assertAlmostEqual(recovered["hormones"]["dopamine"],
                               (baseline["hormones"]["dopamine"] + peak["hormones"]["dopamine"]) / 2)

        self.state, _ = golem.overlay_log({"age": 17, "canon_adult": False}, None)
        gated, snapshot = self.tick(baseline, sexual_pleasure=100)
        self.assertFalse(snapshot["autonomic_state"]["orgasm"])
        self.assertEqual(gated["hormones"]["dopamine"], baseline["hormones"]["dopamine"])

    def test_completed_meal_triggers_dopamine_with_optional_fresh_enjoyment(self):
        baseline, _ = self.tick()
        full = {**baseline, "hunger": 0}
        hungry = {**baseline, "hunger": 50}
        meal = {"food_intake": 30, "visceral_comfort": 60}
        rested, _ = self.tick(full, food_intake=30)
        fed, _ = self.tick(hungry, food_intake=30)
        enjoyed, _ = self.tick(hungry, **meal)
        after_gap, _ = self.tick(hungry, elapsed_ms=2 * 60 * 60_000, **meal)
        self.assertEqual(after_gap["hormones"]["dopamine"], enjoyed["hormones"]["dopamine"])
        comfort_only, _ = self.tick(hungry, visceral_comfort=80)
        carried_comfort, _ = self.tick({**hungry, "visceral_comfort": 80}, food_intake=30)
        self.assertEqual(comfort_only["hormones"]["dopamine"], baseline["hormones"]["dopamine"])
        self.assertEqual(carried_comfort["hormones"]["dopamine"], fed["hormones"]["dopamine"])
        self.assertGreater(rested["hormones"]["dopamine"], baseline["hormones"]["dopamine"])
        self.assertGreater(fed["hormones"]["dopamine"], rested["hormones"]["dopamine"])
        self.assertGreater(enjoyed["hormones"]["dopamine"], fed["hormones"]["dopamine"])

    def test_vasopressin_amplifies_defensive_drive(self):
        stimulus = {"threat_level": 60}
        _, low = self.tick({"hormones": {"vasopressin": 0.0}}, **stimulus)
        _, high = self.tick({"hormones": {"vasopressin": 60.0}}, **stimulus)

        def defensive(drives):
            # No card wound is named here, so the Realm's looping pull is
            # the defensive drive vasopressin has to amplify.
            return max(d["salience"] for d in drives if d.get("pull") in ("looping", "card"))

        low_drives = low["priority_arbitration"]["competing_drives"]
        high_drives = high["priority_arbitration"]["competing_drives"]
        self.assertGreater(defensive(high_drives), defensive(low_drives))

    def test_endorphins_dull_physical_load(self):
        _, dulled = self.tick({"hormones": {"endorphins": 80.0}}, physical_pain=80)
        _, raw = self.tick({"hormones": {"endorphins": 0.0}}, physical_pain=80)
        self.assertLess(dulled["autonomic_state"]["stress"],
                        raw["autonomic_state"]["stress"])

    def test_melatonin_adds_exhaustion_load(self):
        _, sleepy = self.tick({"hormones": {"melatonin": 80.0}})
        _, rested = self.tick({"hormones": {"melatonin": 0.0}})
        self.assertGreater(sleepy["autonomic_state"]["stress"],
                           rested["autonomic_state"]["stress"])
        # Sleep debt itself drives melatonin up over time.
        _, snapshot = self.tick({"sleep_debt": 90.0}, elapsed_ms=60 * 60_000)
        self.assertGreater(snapshot["autonomic_state"]["endocrine_state"]["melatonin"], 30)

    def test_hormone_half_lives_are_validated(self):
        for bad in ({"melatonin_half_life_minutes": 0},
                    {"dopamine_half_life_minutes": -1},
                    {"adrenaline_decay_half_life_minutes": 1.0}):
            card = {"age": 32, "canon_adult": True, "physiology_calibration": bad}
            with self.assertRaises(ValueError):
                golem.overlay_log(card, None)
