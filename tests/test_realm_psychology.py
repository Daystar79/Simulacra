"""The Realms produce psychology; the body stays disconnected from them.

These tests pin the restoration's contract: the same stimulus must not give
everyone the same impulse and drives, a card must beat its Realm default, and
nothing in the psychology layer may move a body number or a
word of output_vector.feels.
"""
import json
import re
import unittest

from scripts import golem
from scripts.golem_loop_modules.cache import build_identity_anchor
from scripts.golem_loop_modules.projection import decision_context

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
        # No Realm somatic cues differentiate them, either (ruling 8).
        for snap in snaps.values():
            self.assertNotIn("expression", snap)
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
        self.assertNotIn("scan eyes for approval", json.dumps(snap))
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
                # Removing the somatic cues didn't disturb this, and an old
                # host still passing the catalog changes nothing at all.
                legacy = golem.run_golem(state, dict(stimulus),
                                         {"realms": {"IV": {"moderate": ["custom tell"]}}},
                                         history={})
                self.assertEqual(json.dumps(on, sort_keys=True),
                                 json.dumps(legacy, sort_keys=True))

    def test_no_turn_carries_somatic_expression_defaults(self):
        # Ruling 8. Quiet, threatened, relieved, reactive, latent-hit: the
        # body map is the only body in the packet, every time.
        state = synthetic("Realm III — Identity",
                          transformation_weights={"latent_anchors": {"Realm_VI": 20}})
        stimuli = (QUIET, THREAT, RELIEF, {"elapsed_ms": 0, "threat_level": 95},
                   {"elapsed_ms": 0, "threat_level": 40, "realm_hits": {"VI": 80}})
        for stimulus in stimuli:
            with self.subTest(stimulus=stimulus):
                snap = snapshot(state, stimulus)
                self.assertNotIn("expression", snap)
                self.assertIn("psychology", snap)  # she still has an inner life
                packet = json.dumps(snap)
                for tell in ("scan eyes for approval", "hollow chest",
                             "plaster-cast smile", "vocal_behavior"):
                    self.assertNotIn(tell, packet)
                # A mask fracture shows measured body cues or nothing.
                tell = snap["social_mask"]["fracture_tell"]
                self.assertTrue(tell == "none" or tell in snap["output_vector"]["feels"]
                                or all(part in snap["output_vector"]["feels"]
                                       for part in tell.split("; ")))

    def test_latent_hit_colors_the_turn_without_hijacking_identity(self):
        state = synthetic("Realm III — Identity",
                          transformation_weights={"latent_anchors": {"Realm_VI": 20}})
        snap = snapshot(state, {"elapsed_ms": 0, "threat_level": 40, "realm_hits": {"VI": 80}})
        self.assertEqual(snap["psychology"]["realm"], "III")
        self.assertEqual(snap["psychology"]["latent_activated"]["realm"], "VI")
        self.assertNotIn("expression", snap)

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
        # The argument stays so old calls don't break, but a supplied
        # somatic catalog can't smuggle its tells back into the packet.
        state = synthetic("Realm III — Identity")
        supplied = {"realms": {"III": {"name": "Identity", "zone": "Chest",
                                      "moderate": ["custom tell"], "vocal_behavior": {"moderate": "custom voice"}}}}
        snap = golem.run_golem(state, dict(THREAT), supplied, history={})["psychosomatic_snapshot"]
        self.assertNotIn("expression", snap)
        self.assertNotIn("custom tell", json.dumps(snap))
        self.assertNotIn("custom voice", json.dumps(snap))
        self.assertIn("psychology", snap)

    def test_compact_packet_carries_psychology_to_a_small_model(self):
        state = synthetic("Realm IV — Will")
        tick = golem.run_golem(state, dict(THREAT), history={})
        context = decision_context({"tick": tick, "event": {"id": "syn-1", "kind": "incoming"},
                                    "at": "2026-12-21T09:00:00-08:00", "character": {}})
        # The snapshot knows the mode; the packet a model renders from
        # doesn't get it, as a field or anywhere else.
        self.assertEqual(tick["psychosomatic_snapshot"]["psychology"]["mode"], "looping")
        self.assertNotIn("mode", context["psychology"])
        self.assertIn("pull", context["psychology"]["pull_in_front"])
        self.assertNotIn("expression", context)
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
        for field in ("impulse", "impulse_plain", "off_page_available_shape_pulls", "possible_signs", "outward", "waiting_note"):
            self.assertNotIn(field, psych)
        self.assertEqual(psych["answering"]["side"], "none")
        self.assertEqual(psych["pressure"], "low")
        self.assertTrue(psych["quiet_state"])
        self.assertEqual(psych["available_transitions"], ["looping", "passage"])
        self.assertNotIn("expression", snap)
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
                # Pulls only, whole and in catalog order. A person doesn't
                # know the Gate she stands before (ruling 1) or that she
                # carries a Remnant (ruling 7), so catalog shape names
                # never reach the packet in a form she could speak.
                self.assertEqual(psych["off_page_available_shape_pulls"],
                                 [sh["pull"] for sh in catalog[key]["looping"]["shapes"]])
                self.assertTrue(all(isinstance(pull, str)
                                    for pull in psych["off_page_available_shape_pulls"]))
                packet = json.dumps(psych)
                for shape in catalog[key]["looping"]["shapes"]:
                    # The identifier itself, as a value. Ordinary words like
                    # "splitting" may still occur inside a mechanism.
                    self.assertNotIn(json.dumps(shape["name"]), packet)
                # Nothing chosen, inferred, ranked, stored, or edged.
                for field in ("chosen_shape", "inferred_shape", "shape", "shape_name",
                              "next_shape", "shape_transition", "available_shapes"):
                    self.assertNotIn(field, psych)
                self.assertIn("unnamed by you", psych["shapes_note"])
        # Opposite shapes really do ride together in VI.
        vi = snapshot(synthetic("Realm VI — Compassion"), THREAT)["psychology"]
        pulls = " ".join(vi["off_page_available_shape_pulls"])
        for mechanism in ("flooding", "arm's length", "dissolving"):
            self.assertIn(mechanism, pulls)
        self.assertEqual(vi["impulse"], "control_the_temperature")

    def test_remainder_note_names_no_contents_and_tracks_no_quantity(self):
        # Ruling 3: the exile isn't a shape and isn't VI's. Every Realm's
        # packet carries the same Wheel-level note, and a synthetic person
        # with no card contents gets no invented ones.
        notes = set()
        for focus in ("Realm III — Identity", "Realm VI — Compassion", "Realm X — Return"):
            for stimulus in (THREAT, RELIEF, QUIET):
                psych = snapshot(synthetic(focus), stimulus)["psychology"]
                notes.add(psych["selection_remainder"])
                for field in ("exiled_self", "exile", "remainder_contents",
                              "remainder_quantity", "well_depth", "accrual"):
                    self.assertNotIn(field, psych)
        self.assertEqual(len(notes), 1)
        note = notes.pop()
        self.assertIn("Selection has a remainder", note)
        self.assertIn("names none", note)
        self.assertIn("shallow well in a new person is correct", note)

    def test_quiet_keeps_its_own_words_in_every_realm(self):
        # Rulings 2 and 4: quiet is a chosen moment, dormant means low
        # pressure within one, and quiet never borrows the Remnant's
        # vocabulary. IV was the case Rob ruled on; the sweep found the
        # same loan in I, III, VI, VII, VIII, IX, and X.
        from scripts.golem_psychology import realm_psychology_catalog
        realms = realm_psychology_catalog()["realms"]
        banned = ("banked", "ash gone cold", "unwitnessed", "coats simply swapped",
                  "managed at a careful distance", "pose held", "filing done",
                  "padded phrases", "busyness humming", "idle", "nobody home",
                  "doesn't say which", "doesn't settle")
        for key, profile in realms.items():
            with self.subTest(realm=key):
                quiet = profile["quiet_state"].lower()
                for term in banned:
                    self.assertNotIn(term, quiet)
        self.assertIn("hearth", realms["IV"]["quiet_state"])
        self.assertIn("seed still warm", realms["IV"]["quiet_state"])
        self.assertIn("still includes the wanting", realms["IV"]["quiet_state"])
        self.assertIn("flat ground", realms["V"]["quiet_state"])
        # The fire dies passively in the loop, not by secret tending.
        fire = realms["IV"]["looping"]["shapes"][0]
        self.assertEqual(fire["name"], "letting_the_fire_die")
        self.assertIn("one reasonable evening at a time", fire["pull"])
        self.assertIn("nobody smothered", fire["pull"].lower())
        for term in ("tended in private", "guarded", "kept down"):
            self.assertNotIn(term, fire["pull"])

    def test_threshold_fear_stays_full_price_and_waiting_has_no_timer(self):
        # Ruling 6: hundreds of matches don't discount the fear, and a
        # door's expiry is a possibility nobody announces.
        state = synthetic("Realm IX — Threshold Fear")
        active = snapshot(state, THREAT)["psychology"]
        self.assertIn("Some doors expire", active["waiting_note"])
        self.assertIn("fear is always there", active["waiting_note"])
        self.assertIn("doesn't make it easier", active["waiting_note"])
        quiet = snapshot(state, QUIET)["psychology"]
        self.assertNotIn("waiting_note", quiet)  # no edge, no expiry pressure
        for psych in (active, quiet):
            for field in ("mastery", "crossings", "fear_discount", "door_expires_at",
                          "expiry", "countdown", "delay_cost"):
                self.assertNotIn(field, psych)
        # The same edge faced again with the same body history lands at the
        # same price. Nothing in the tick learns to discount trembling.
        first = golem.run_golem(state, dict(THREAT), history={})
        again = golem.run_golem(state, dict(THREAT), history={})
        self.assertEqual(first["psychosomatic_snapshot"]["autonomic_state"],
                         again["psychosomatic_snapshot"]["autonomic_state"])

    def test_agency_note_and_relief_split_ride_in_every_active_packet(self):
        for stimulus in (THREAT, RELIEF, QUIET):
            psych = snapshot(synthetic("Realm VI — Compassion"), stimulus)["psychology"]
            self.assertIn("not identity or instructions", psych["agency_note"])
            self.assertIn("follow, resist, or reshape", psych["agency_note"])
            self.assertIn("not facts to enact", psych["agency_note"])
            self.assertIn("not a chosen action", psych["agency_note"])
            # The note can't name the machinery it keeps off the page.
            self.assertIn("don't diagnose yourself", psych["agency_note"])
            for label in ("Realm", "Gate", "Remnant", "looping", "passage", "dormant"):
                self.assertNotIn(label, psych["agency_note"])
            self.assertIn("no fixed sharpness", psych["agency_note"])
        for stimulus in (THREAT, RELIEF):
            psych = snapshot(synthetic("Realm VI — Compassion"), stimulus)["psychology"]
            self.assertTrue(psych["relief_in_the_loop"])
            self.assertNotEqual(psych["relief_in_the_loop"], psych["relief_on_passage"])
            self.assertIn("the old way pays out too", psych["relief_caution"])
        # outward is a possibility in the block, never her rationalization.
        snap = snapshot(synthetic("Realm VI — Compassion"), THREAT)
        self.assertNotEqual(snap["subconscious_bias"]["conscious_rationalization"],
                            snap["psychology"]["outward"])

    def test_catalog_language_offers_pulls_not_orders(self):
        from scripts.golem_psychology import realm_psychology_catalog
        realms = realm_psychology_catalog()["realms"]
        # Coincidence is a loop product in V, never part of the lens, and the
        # solitary flat ground lives only in quiet.
        self.assertNotIn("coincidence", realms["V"]["perceptual_lens"].lower())
        self.assertIn("coincidences", realms["V"]["relief_in_the_loop"])
        self.assertIn("flat ground", realms["V"]["quiet_state"])
        # I's quiet is an ordinary stretch, not an unwitnessed day; VI keeps
        # be-needed inside the heat shape; IX protects the untested step.
        self.assertIn("ordinary stretch", realms["I"]["quiet_state"])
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


class TestModelPacketMachinery(unittest.TestCase):
    """What the model renders from, after Rob's strict reading of ruling 7.

    Identifiers stay in the stored snapshot, where arbitration, telemetry,
    and residue depend on them. The compact packet gets plain pulls once.
    """

    def packet(self, focus="Realm III — Identity", stimulus=THREAT, **extra):
        tick = golem.run_golem(synthetic(focus), dict(stimulus), history={})
        request = {"tick": tick, "event": {"id": "syn-packet", "kind": "incoming"},
                   "at": "2026-12-21T09:00:00-08:00", "character": {}, **extra}
        return tick, decision_context(request)

    def test_psychology_ships_once_and_the_tier_names_the_flat_fields(self):
        _, packet = self.packet()
        situational = packet["packet_tiers"]["situational"]
        self.assertNotIn("psychology", situational)
        self.assertNotIn("competing_drives", situational)
        self.assertEqual(situational["fields"],
                         ["leading_pull", "psychology", "competing_drives"])
        # The block itself, not just its key, occurs once in the real output.
        rendered = json.dumps(packet, ensure_ascii=False)
        self.assertEqual(rendered.count(packet["psychology"]["what_stays_hard"]), 1)
        self.assertEqual(rendered.count(packet["psychology"]["how_to_hold_this"]), 1)

    def test_dormant_turn_presents_no_winner_and_history_does_not_move(self):
        tick, packet = self.packet(stimulus=QUIET)
        self.assertEqual(tick["psychosomatic_snapshot"]["psychology"]["mode"], "dormant")
        self.assertNotIn("mode", packet["psychology"])
        self.assertIn("Neither has happened", packet["psychology"]["if_something_starts"])
        self.assertNotIn("leading_pull", packet)
        self.assertNotIn("winning_drive", json.dumps(packet))
        self.assertEqual(packet["arbitration_status"], "no_pull_claimed")
        self.assertNotIn("leading_pull", packet["packet_tiers"]["situational"].get("fields", []))
        self.assertTrue(all("band_weight" not in d for d in packet["competing_drives"]))
        # The stored tie-break winner is untouched, because telemetry and
        # residue read it. Body and history never did, and they still don't.
        self.assertTrue(tick["psychosomatic_snapshot"]["priority_arbitration"]["winning_drive"])
        off = golem.run_golem(synthetic("Realm III — Identity"), dict(QUIET), {},
                              history={}, realm_psychology={})
        self.assertEqual(tick["next_history"], off["next_history"])
        self.assertEqual(
            json.dumps(tick["psychosomatic_snapshot"]["autonomic_state"], sort_keys=True),
            json.dumps(off["psychosomatic_snapshot"]["autonomic_state"], sort_keys=True))

    def test_answering_name_is_empty_without_a_card_name(self):
        for stimulus, side in ((THREAT, "wound"), (RELIEF, "gift")):
            with self.subTest(side=side):
                _, packet = self.packet(stimulus=stimulus)
                answering = packet["psychology"]["answering"]
                self.assertEqual(answering, {"side": side, "name": "", "from_card": False})
                self.assertNotEqual(answering["name"], packet["psychology"]["what_stays_hard"])

    def test_no_catalog_identifier_reaches_a_real_model_packet(self):
        from scripts.golem_psychology import realm_psychology_catalog
        realms = realm_psychology_catalog()["realms"]
        identifiers = set()
        for profile in realms.values():
            for mode in ("looping", "passage"):
                identifiers.add(profile[mode]["impulse"])
                identifiers.update(d["name"] for d in profile[mode]["drives"])
            identifiers.update(sh["name"] for sh in profile["looping"]["shapes"])
        identifiers.update(("no_realm_pull_claimed", "reframe_and_deflect",
                            "lean_in_and_steer", "warm_presence_and_intake",
                            "self_protection", "winning_drive", "drive_name"))
        residue = {"event_id": "old", "chosen": "She left the ledger.",
                   "available_because": ("winning_drive=keep_everyone_unrefusing; "
                                         "arbitration=arbitrated; regime=deliberative"),
                   "consequence": "reply sent", "winning_drive": "keep_everyone_unrefusing"}
        focuses = [f"Realm {key} — {profile['name']}" for key, profile in realms.items()]
        for focus in focuses:
            for stimulus in (THREAT, RELIEF, QUIET, {"elapsed_ms": 0, "threat_level": 95}):
                with self.subTest(focus=focus, stimulus=stimulus):
                    _, packet = self.packet(focus, stimulus, decision_residue=dict(residue))
                    rendered = json.dumps(packet, ensure_ascii=False)
                    # Underscored identifiers can't occur innocently, so
                    # any substring is a leak. Single ordinary words like
                    # "prepare" can live inside a mechanism; those leak only
                    # as a whole JSON value or a telemetry assignment.
                    leaked = sorted(
                        name for name in identifiers if name and (
                            name in rendered if "_" in name
                            else json.dumps(name) in rendered or f"={name}" in rendered))
                    self.assertEqual(leaked, [])
                    self.assertTrue(all(d["plain"] for d in packet["competing_drives"]))
        # Shape names don't hide in prose either. Ordinary mechanism words
        # may remain, but the catalog's noun labels shouldn't be on offer.
        pulls = " ".join(sh["pull"].lower() for p in realms.values()
                         for sh in p["looping"]["shapes"])
        for label in ("the hunter", "one shape is ash", "the pendulum", "the pose",
                      "routine as noise", "the identity the carrying built",
                      "consulting the inventory", "one shape is vigilance"):
            self.assertNotIn(label, pulls)


    def test_no_realm_or_mode_reaches_a_real_model_packet(self):
        # Rob's stricter reading of ruling 7: she doesn't know the Gate she
        # stands before or that she carries a Remnant, so the packet doesn't
        # hand the model a classification and then ask a note to talk it out
        # of using one. These synthetic packets carry no authored prose, so
        # any machinery word in the real output is the tick's, and the scan
        # can be strict without censoring a person.
        from scripts.golem_psychology import realm_psychology_catalog
        realms = realm_psychology_catalog()["realms"]
        residue = {"event_id": "old", "chosen": "She left the ledger.",
                   "available_because": ("winning_drive=keep_everyone_unrefusing; "
                                         "realm=III; mode=looping; "
                                         "bias_state=DEFENSIVE_ACTIVE; "
                                         "arbitration=arbitrated; she was tired"),
                   "consequence": "reply sent", "winning_drive": "keep_everyone_unrefusing",
                   "realm": "III", "realm_name": "Identity", "mode": "looping",
                   "bias_state": "DEFENSIVE_ACTIVE"}
        banned_key_tokens = {"realm", "gate", "looping", "passage", "dormant"}
        banned_keys = {"mode", "bias_state", "active_focus", "latent_anchors",
                       "latent_activated", "available_transitions", "state"}
        whole_values = (set(realms) | {p["name"] for p in realms.values()}
                        | {"looping", "passage", "dormant", "DORMANT",
                           "DEFENSIVE_ACTIVE", "GENERATIVE_ACTIVE"})
        # Capitalized names and machinery nouns can't occur innocently in a
        # packet with no authored prose. Ordinary English stays legal: will,
        # form, presence, return, and shape all live inside mechanisms in
        # lower case, and the scan doesn't touch them. Structure and whole
        # values catch the rest, so a name doesn't need a substring ban that
        # would also ban the language.
        phrases = [re.compile(r"\b" + re.escape(name) + r"\b")
                   for name in (["Realm", "Gate", "Remnant", "Remnants"]
                                + [p["name"] for p in realms.values()]
                                + [p["gate"] for p in realms.values()])]
        phrases += [re.compile(pat) for pat in
                    (r"\bloop(s|ing)?\b", r"\bpassage\b", r"\bdormant\b",
                     r"DEFENSIVE_ACTIVE|GENERATIVE_ACTIVE|\bDORMANT\b")]
        stimuli = (THREAT, RELIEF, QUIET, {"elapsed_ms": 0, "threat_level": 95},
                   {"elapsed_ms": 0, "threat_level": 40, "realm_hits": {"VI": 80}})
        for key, profile in realms.items():
            card = {"name": "Synthetic",
                    "active_focus": f"Realm {key} — {profile['name']}",
                    "latent_anchors": ["Realm VI — Compassion", {"realm": "IX", "weight": 15}],
                    "transformation_weights": {"latent_anchors": {"Realm_VI": 20}}}
            state, _ = golem.overlay_log(card, None)
            for stimulus in stimuli:
                with self.subTest(realm=key, stimulus=stimulus):
                    tick = golem.run_golem(state, dict(stimulus), history={})
                    packet = decision_context({
                        "tick": tick, "event": {"id": "syn-packet", "kind": "incoming"},
                        "at": "2026-12-21T09:00:00-08:00", "character": {},
                        "identity_anchor": build_identity_anchor(card, state),
                        "decision_residue": dict(residue)})
                    leaks = []
                    def walk(value, path=""):
                        if isinstance(value, dict):
                            for name, item in value.items():
                                if (name in banned_keys
                                        or banned_key_tokens & set(name.split("_"))):
                                    leaks.append(f"key {path}.{name}")
                                walk(item, f"{path}.{name}")
                        elif isinstance(value, list):
                            for index, item in enumerate(value):
                                walk(item, f"{path}[{index}]")
                        elif isinstance(value, str):
                            if value.strip() in whole_values:
                                leaks.append(f"value {path}={value!r}")
                            for phrase in phrases:
                                if phrase.search(value):
                                    leaks.append(f"{phrase.pattern} in {path}: {value[:80]!r}")
                    walk(packet)
                    self.assertEqual(leaks, [])
                    # The machinery didn't vanish; it moved where it belongs.
                    snapshot = tick["psychosomatic_snapshot"]
                    self.assertEqual(snapshot["psychology"]["realm"], key)
                    self.assertIn(snapshot["psychology"]["mode"],
                                  ("looping", "passage", "dormant"))
                    # Residue keeps what she chose and why, in her words.
                    self.assertEqual(packet["decision_residue"]["chosen"],
                                     "She left the ledger.")
                    self.assertIn("she was tired",
                                  packet["decision_residue"]["available_because"])

    def test_latent_routes_keep_their_substance_without_their_numbers(self):
        card = {"name": "Synthetic", "active_focus": "Realm III — Identity",
                "latent_anchors": ["Realm VI — Compassion"],
                "transformation_weights": {"latent_anchors": {"Realm_VI": 20}}}
        state, _ = golem.overlay_log(card, None)
        tick = golem.run_golem(state, {"elapsed_ms": 0, "threat_level": 40,
                                       "realm_hits": {"VI": 80}}, history={})
        packet = decision_context({
            "tick": tick, "event": {"id": "syn", "kind": "incoming"},
            "at": "2026-12-21T09:00:00-08:00", "character": {},
            "identity_anchor": build_identity_anchor(card, state)})
        anchor = packet["identity_anchor"]
        self.assertNotIn("active_focus", anchor)
        self.assertNotIn("latent_anchors", anchor)
        self.assertEqual(anchor["other_routes_you_know"], [{
            "where_attention_goes": "Attention goes first to who else is real in the scene, and whether there's room for both truths.",
            "what_stays_hard": "Real contact asks for neither person to disappear into the other or fill the whole room."}])
        # A hit elsewhere still colors the turn, as attention and a pull.
        stirred = packet["psychology"]["also_stirred"]
        self.assertIn("who else is real", stirred["where_attention_also_goes"])
        self.assertIn("pull", stirred["pull"])
        self.assertEqual(tick["psychosomatic_snapshot"]["psychology"]["latent_activated"]["realm"], "VI")
        # Numbers-only cards keep their weight, which is real information
        # about how strong the route is.
        packet = decision_context({
            "tick": tick, "event": {"id": "syn", "kind": "incoming"},
            "at": "2026-12-21T09:00:00-08:00", "character": {},
            "identity_anchor": build_identity_anchor({"name": "Synthetic"}, state)})
        self.assertEqual(packet["identity_anchor"]["other_routes_you_know"][0]["weight"], 20)

    def test_her_own_history_is_not_scrubbed(self):
        # The line this fix draws: machinery the tick adds goes, prose she
        # lived stays. A woman who learned this language in her life keeps it.
        _, packet = self.packet(
            identity_anchor={"name": "Synthetic", "active_focus": "Realm III — Identity",
                             "cognitive_bias": "She calls it her Realm III loop, because the book did.",
                             "latent_anchors": ["the road her mother taught her"]},
            recalled_memories=[{"id": "m1", "kind": "episode",
                                "summary": "She read the Gate of Direction chapter and argued with it."}],
            recent=[{"id": "e1", "kind": "incoming", "at": "2026-12-21T08:00:00-08:00",
                     "status": "resolved",
                     "reply": "Don't tell me I'm looping. I know what a Remnant is."}])
        self.assertNotIn("active_focus", packet["identity_anchor"])
        self.assertIn("Realm III loop", packet["identity_anchor"]["cognitive_bias"])
        self.assertEqual(packet["identity_anchor"]["other_routes_you_know"],
                         ["the road her mother taught her"])
        self.assertIn("Gate of Direction", packet["recalled_memories"][0]["summary"])
        self.assertIn("Remnant", packet["recent"][0]["reply"])

    def test_active_turn_leads_with_a_plain_pull_and_urges_survive(self):
        tick, packet = self.packet()
        self.assertIn(packet["leading_pull"],
                      [d["plain"] for d in packet["competing_drives"]])
        self.assertTrue(tick["psychosomatic_snapshot"]["priority_arbitration"]["winning_drive"])
        # A host-supplied urge is plain words, not machinery, so it ships.
        _, urged = self.packet(stimulus={**THREAT, "urge": {"action": "reach for a hug",
                                                            "strength": 90}})
        self.assertEqual(urged.get("urge_plain"), "reach for a hug")


if __name__ == "__main__":
    unittest.main()
