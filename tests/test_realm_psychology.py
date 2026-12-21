"""The Realms produce psychology; the body stays disconnected from them.

These tests pin the restoration's contract: the same stimulus must not give
everyone the same impulse and drives, a card must beat its Realm default, and
nothing in the psychology or expression layer may move a body number or a
word of output_vector.feels.
"""
import json
import unittest

from scripts import golem
from scripts.golem_loop_modules.cache import build_identity_anchor
from scripts.golem_loop_modules.projection import decision_context
from scripts.golem_psychology import select_expression_cues, realm_expression_catalog

THREAT = {"elapsed_ms": 0, "threat_level": 45, "appraisal": {"unease": 50}}
RELIEF = {"elapsed_ms": 0, "threat_level": 0, "social_pressure": 0, "appraisal": {"relief": 60}}
QUIET = {"elapsed_ms": 0, "threat_level": 0, "social_pressure": 0}


def synthetic(focus, **card):
    state, _ = golem.overlay_log({"name": "Synthetic", "active_focus": focus, **card}, None)
    return state


def snapshot(state, stimulus, **kwargs):
    return golem.run_golem(state, dict(stimulus), history={}, **kwargs)["psychosomatic_snapshot"]


class TestRealmPsychology(unittest.TestCase):
    def test_same_stimulus_gives_three_realms_three_psychologies(self):
        snaps = {focus: snapshot(synthetic(focus), THREAT)
                 for focus in ("Realm III — Identity", "Realm IV — Will", "Realm VI — Compassion")}
        impulses = {s["affective_state"]["impulse"] for s in snaps.values()}
        self.assertEqual(len(impulses), 3)
        self.assertNotIn("reframe_and_deflect", impulses)
        drive_sets = [set(d["drive_name"] for d in s["priority_arbitration"]["competing_drives"])
                      for s in snaps.values()]
        self.assertFalse(drive_sets[0] & drive_sets[1] & drive_sets[2])
        for drives in drive_sets:
            self.assertNotIn("warm_presence_and_intake", drives)
            self.assertFalse(any(name.endswith("_containment") for name in drives))
        warps = {s["subconscious_bias"]["perceptual_warp"] for s in snaps.values()}
        self.assertEqual(len(warps), 3)
        self.assertFalse(any(w.startswith("Filters stimulus through") for w in warps))
        cue_sets = [set(s["expression"]["cues"]) for s in snaps.values()]
        self.assertTrue(all(cue_sets))
        self.assertFalse(cue_sets[0] & cue_sets[1])
        self.assertFalse(cue_sets[0] & cue_sets[2])
        # Same body, different people: sensation does not follow the Realm.
        self.assertEqual(len({s["output_vector"]["feels"] for s in snaps.values()}), 1)

    def test_threat_loops_and_relief_passes_in_the_same_realm(self):
        state = synthetic("Realm III — Identity")
        threat, relief = snapshot(state, THREAT), snapshot(state, RELIEF)
        self.assertEqual(threat["psychology"]["mode"], "looping")
        self.assertEqual(relief["psychology"]["mode"], "passage")
        self.assertEqual(threat["psychology"]["realm"], relief["psychology"]["realm"])
        self.assertEqual(threat["affective_state"]["impulse"], "seek_direction_outside")
        self.assertEqual(relief["affective_state"]["impulse"], "follow_what_moves")
        self.assertEqual(threat["psychology"]["answering"]["side"], "wound")
        self.assertEqual(relief["psychology"]["answering"]["side"], "gift")
        # Both pulls stay on the table; pressure only decides which leads.
        for snap, leading in ((threat, "looping"), (relief, "passage")):
            drives = snap["priority_arbitration"]["competing_drives"]
            self.assertEqual({d["pull"] for d in drives}, {"looping", "passage"})
            self.assertEqual(drives[0]["pull"], leading)

    def test_card_contradicting_its_realm_default_wins(self):
        # A dominant, stonewalling Identity with a named wound is not the
        # Realm's accommodating default, and the packet must say so.
        state = synthetic(
            "Realm III — Identity",
            cognitive_bias="Closed Account — keeps the file shut",
            cognitive_gift="The Ledger",
            defense_posture_default="brace_stonewall",
            voice={"conversational_stance": "dominant"},
            subconscious_visceral_truth="An entry is missing.",
            conscious_rationalization="I want an accurate count.")
        snap = snapshot(state, THREAT)
        self.assertEqual(snap["psychology"]["answering"],
                         {"side": "wound", "name": "Closed Account", "from_card": True})
        self.assertEqual(snap["psychology"]["defense_posture"], "brace_stonewall")
        self.assertEqual(snap["priority_arbitration"]["winning_drive"],
                         "deflect_and_protect_closed_file")
        self.assertEqual(snap["subconscious_bias"]["subconscious_visceral_truth"], "An entry is missing.")
        self.assertEqual(snap["subconscious_bias"]["conscious_rationalization"], "I want an accurate count.")
        self.assertNotIn("scan eyes for approval", snap["expression"]["cues"])
        self.assertIn("Closed Account", snap["subconscious_bias"]["perceptual_warp"])

    def test_sensation_is_byte_identical_with_the_layer_on_or_off(self):
        state = synthetic("Realm IV — Will", cognitive_bias="The Hearth")
        for stimulus in (THREAT, RELIEF, QUIET, {"elapsed_ms": 0, "threat_level": 80}):
            with self.subTest(stimulus=stimulus):
                on = golem.run_golem(state, dict(stimulus), history={})
                off = golem.run_golem(state, dict(stimulus), {}, history={}, realm_psychology={})
                for key in ("autonomic_state", "output_vector"):
                    self.assertEqual(
                        json.dumps(on["psychosomatic_snapshot"][key], sort_keys=True),
                        json.dumps(off["psychosomatic_snapshot"][key], sort_keys=True))
                self.assertEqual(on["next_history"], off["next_history"])
                self.assertNotIn("psychology", off["psychosomatic_snapshot"])

    def test_quiet_turn_has_no_expression_cue_and_release_tier_emits(self):
        state = synthetic("Realm III — Identity")
        quiet = snapshot(state, QUIET)
        self.assertEqual(quiet["expression"]["cues"], [])
        self.assertEqual(quiet["expression"]["vocal_behavior"], "")
        self.assertIn("psychology", quiet)  # she still has an inner life
        relief = snapshot(state, RELIEF)
        self.assertEqual(relief["expression"]["tier"], "release")
        self.assertTrue(relief["expression"]["cues"])
        self.assertIn("plain statements", relief["expression"]["vocal_behavior"])

    def test_latent_hit_colors_the_turn_without_hijacking_identity(self):
        state = synthetic("Realm III — Identity",
                          transformation_weights={"latent_anchors": {"Realm_VI": 20}})
        snap = snapshot(state, {"elapsed_ms": 0, "threat_level": 40, "realm_hits": {"VI": 80}})
        self.assertEqual(snap["psychology"]["realm"], "III")
        self.assertEqual(snap["psychology"]["latent_activated"]["realm"], "VI")
        self.assertEqual(snap["expression"]["realm"], "VI")

    def test_expression_selection_honors_exclusions_rotation_and_seed(self):
        catalog = realm_expression_catalog()
        first = select_expression_cues(catalog, "III", "moderate", [], "syn:1:0", set())
        self.assertEqual(first, select_expression_cues(catalog, "III", "moderate", [], "syn:1:0", set()))
        excluded = select_expression_cues(catalog, "III", "moderate", [], "syn:1:0", set(first))
        self.assertFalse(set(first) & set(excluded))
        rotated = select_expression_cues(catalog, "III", "moderate", first, "syn:1:2", set())
        self.assertFalse(set(first) & set(rotated))

    def test_reactive_bypass_still_belongs_to_the_body(self):
        snap = snapshot(synthetic("Realm VI — Compassion"), {"elapsed_ms": 0, "threat_level": 80})
        self.assertEqual(snap["autonomic_state"]["cognitive_regime"], "reactive")
        self.assertEqual(snap["affective_state"]["impulse"], "brace")
        self.assertEqual(snap["psychology"]["mode"], "looping")

    def test_identity_anchor_carries_latent_anchors(self):
        card = {"name": "Synthetic", "latent_anchors": ["Realm VI — Compassion"]}
        state = synthetic("Realm III — Identity",
                          transformation_weights={"latent_anchors": {"Realm_VI": 20}})
        self.assertEqual(build_identity_anchor(card, state)["latent_anchors"],
                         ["Realm VI — Compassion"])
        # A card with only numbers still hands the packet its coping routes.
        self.assertEqual(build_identity_anchor({"name": "Synthetic"}, state)["latent_anchors"],
                         [{"realm": "VI", "weight": 20}])

    def test_older_hosts_passing_realm_data_keep_working(self):
        state = synthetic("Realm III — Identity")
        supplied = {"realms": {"III": {"name": "Identity", "zone": "Chest",
                                      "moderate": ["custom tell"], "vocal_behavior": {"moderate": "custom voice"}}}}
        snap = golem.run_golem(state, dict(THREAT), supplied, history={})["psychosomatic_snapshot"]
        self.assertEqual(snap["expression"]["cues"], ["custom tell"])
        self.assertIn("psychology", snap)

    def test_compact_packet_carries_psychology_to_a_small_model(self):
        state = synthetic("Realm IV — Will")
        tick = golem.run_golem(state, dict(THREAT), history={})
        context = decision_context({"tick": tick, "event": {"id": "syn-1", "kind": "incoming"},
                                    "at": "2026-12-21T09:00:00-08:00", "character": {}})
        self.assertEqual(context["psychology"]["mode"], "looping")
        self.assertIn("pull", context["psychology"]["impulse_plain"])
        self.assertTrue(context["expression"]["cues"])
        self.assertTrue(all(d.get("plain") for d in context["competing_drives"]))

    def test_catalog_covers_all_ten_realms_in_plain_language(self):
        from scripts.golem_psychology import realm_psychology_catalog
        realms = realm_psychology_catalog()["realms"]
        self.assertEqual(list(realms), ["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"])
        for profile in realms.values():
            self.assertTrue(profile["quiet_state"])
            self.assertNotEqual(profile["relief_in_the_loop"], profile["relief_on_passage"])
            self.assertGreaterEqual(len(profile["looping"]["shapes"]), 4)
            for mode in ("looping", "passage"):
                self.assertEqual(len(profile[mode]["drives"]), 2)
                self.assertIn("pull", profile[mode]["impulse_plain"])
                self.assertTrue(profile[mode]["outward"])
                self.assertTrue(profile[mode]["possible_signs"])
        impulses = {p[m]["impulse"] for p in realms.values() for m in ("looping", "passage")}
        self.assertEqual(len(impulses), 20)

    def test_dormant_quiet_claims_no_pull_and_no_answering_side(self):
        snap = snapshot(synthetic("Realm III — Identity", cognitive_bias="The Hearth",
                                  cognitive_gift="The Open Eye"), QUIET)
        psych = snap["psychology"]
        self.assertEqual(psych["mode"], "dormant")
        self.assertEqual(snap["affective_state"]["impulse"], "no_realm_pull_claimed")
        for field in ("impulse", "impulse_plain", "available_shapes", "possible_signs", "outward"):
            self.assertNotIn(field, psych)
        self.assertEqual(psych["answering"]["side"], "none")
        self.assertEqual(psych["pressure"], "low")
        self.assertTrue(psych["quiet_state"])
        self.assertEqual(psych["available_transitions"], ["looping", "passage"])
        self.assertEqual(snap["expression"]["cues"], [])
        # Both pulls stay available and low; quiet isn't a contest, and the
        # warp names neither wound nor gift as answering.
        drives = snap["priority_arbitration"]["competing_drives"]
        self.assertEqual({d["pull"] for d in drives}, {"looping", "passage"})
        self.assertTrue(all(d["salience"] <= 28 for d in drives))
        warp = snap["subconscious_bias"]["perceptual_warp"]
        self.assertNotIn("The Hearth", warp)
        self.assertNotIn("The Open Eye", warp)

    def test_looping_lists_every_shape_and_code_chooses_none(self):
        from scripts.golem_psychology import realm_psychology_catalog
        catalog = realm_psychology_catalog()["realms"]
        for key, focus in (("III", "Realm III — Identity"), ("VI", "Realm VI — Compassion"),
                           ("IV", "Realm IV — Will")):
            with self.subTest(realm=key):
                psych = snapshot(synthetic(focus), THREAT)["psychology"]
                listed = [shape["name"] for shape in psych["available_shapes"]]
                self.assertEqual(listed, [sh["name"] for sh in catalog[key]["looping"]["shapes"]])
                # No salience, rank, or chosen flag: shapes aren't arbitrated.
                for shape in psych["available_shapes"]:
                    self.assertEqual(set(shape), {"name", "pull"})
                self.assertNotIn("chosen_shape", psych)
        # Opposite shapes really do ride together in VI.
        vi = snapshot(synthetic("Realm VI — Compassion"), THREAT)["psychology"]
        names = {shape["name"] for shape in vi["available_shapes"]}
        self.assertTrue({"flood_with_heat", "manage_at_arms_length", "dissolve"} <= names)
        self.assertEqual(vi["impulse"], "control_the_temperature")

    def test_agency_note_and_relief_split_ride_in_every_active_packet(self):
        for stimulus in (THREAT, RELIEF, QUIET):
            psych = snapshot(synthetic("Realm VI — Compassion"), stimulus)["psychology"]
            self.assertIn("not identity or instructions", psych["agency_note"])
            self.assertIn("follow, resist, or reshape", psych["agency_note"])
            self.assertIn("not facts to enact", psych["agency_note"])
            self.assertIn("not a chosen action", psych["agency_note"])
        for stimulus in (THREAT, RELIEF):
            psych = snapshot(synthetic("Realm VI — Compassion"), stimulus)["psychology"]
            self.assertTrue(psych["relief_in_the_loop"])
            self.assertNotEqual(psych["relief_in_the_loop"], psych["relief_on_passage"])
            self.assertIn("loops pay out too", psych["relief_caution"])
        # outward is a possibility in the block, never her rationalization.
        snap = snapshot(synthetic("Realm VI — Compassion"), THREAT)
        self.assertNotEqual(snap["subconscious_bias"]["conscious_rationalization"],
                            snap["psychology"]["outward"])
        self.assertIn("initial-state defaults", snap["expression"]["note"].lower())
        self.assertIn("not necessarily habits this person ever adopted", snap["expression"]["note"])

    def test_catalog_language_offers_pulls_not_orders(self):
        from scripts.golem_psychology import realm_psychology_catalog
        realms = realm_psychology_catalog()["realms"]
        # Coincidence is a loop product in V, never part of the lens, and the
        # solitary flat ground lives only in quiet.
        self.assertNotIn("coincidence", realms["V"]["perceptual_lens"].lower())
        self.assertIn("coincidences", realms["V"]["relief_in_the_loop"])
        self.assertIn("flat ground", realms["V"]["quiet_state"])
        # I's unwitnessed day is quiet, not a sign; VI keeps be-needed inside
        # the heat shape; IX protects the untested step.
        self.assertIn("unwitnessed", realms["I"]["quiet_state"])
        self.assertFalse(any("unwitnessed" in sign for sign in realms["I"]["looping"]["possible_signs"]))
        self.assertFalse(any("needed" in d["name"] for d in realms["VI"]["looping"]["drives"]))
        self.assertEqual([d["name"] for d in realms["IX"]["looping"]["drives"]],
                         ["protect_untested_potential", "make_unknown_known"])
        strings = []
        def collect(value):
            if isinstance(value, str):
                strings.append(value)
            elif isinstance(value, dict):
                [collect(v) for v in value.values()]
            elif isinstance(value, list):
                [collect(v) for v in value]
        collect(realms)
        for banned in ("You want", "You show", "You read", "you take it to mean"):
            self.assertFalse([t for t in strings if banned in t], banned)


if __name__ == "__main__":
    unittest.main()
