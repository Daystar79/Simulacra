"""Tests for dialogue, plain-speech register enforcement, dynamic voice projection,
rolling drift telemetry, somatic speech cues, and card-aware linting.
"""

from __future__ import annotations

import json
import subprocess
import sys
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
sys.path.insert(0, str(ROOT))

import golem_loop  # noqa: E402
import golem_voice  # noqa: E402
from Framework.linter import audit_file  # noqa: E402


PLAIN_CARD = """\
name: Mara Finch
call_name: Mara
character_id: mara
age: 28
canon_adult: true
active_focus: "Realm II — Form"
voice:
  baseline: "Plain, grounded everyday speech; warm but direct."
  register: plain
  banned_registers: [clinical, systems_tech, corporate_ops]
  allowed_terms: ["wiring", "gauge"]
  conversational_stance: direct
  verbal_defense: "Clips sentences short and pivots back to the practical task."
  generative_stance: "Easy, unhurried back-and-forth with plain concrete stories."
  hard_bans: ["Clinical jargon", "Corporate speak"]
  forbidden_phrases: ["certainly", "my bad"]
  forbidden_openers: ["Of course.", "Actually,"]
  contractions: prefer
  max_words_reactive: 30
  cadence:
    typical_words: [5, 25]
    sentence_style: clipped
  signature_tics: ["Look,", "alright"]
  relational_verbal_shifts:
    Elena: "Drops pleasantries; blunt two-beat replies."
"""

BODY_OK = {"ate": False, "slept": False, "sensation": "none"}


def _make_tick(stress=15, arousal=20, regime="deliberative", involuntary="none",
               bias_state="DORMANT", mask_strain=10, mask_fracture=False, **body_extra):
    return {
        "psychosomatic_snapshot": {
            "autonomic_state": {
                "cognitive_regime": regime,
                "involuntary_response": involuntary,
                "stress": stress,
                "arousal": arousal,
                "autonomic_surge": stress >= 75,
                "somatic_telemetry": {
                    "hrv": 60,
                    "peripheral_perfusion": 50,
                    "muscle_tension": 20,
                    "postural_bracing": 15,
                    "vocal_register": 55,
                    "register_shift": 50,
                    "energy_expenditure": 20,
                },
                **body_extra,
            },
            "affective_state": {
                "primary_emotion": "calm",
                "emotional_intensity": 20,
                "emotions": {"interest": 30},
            },
            "subconscious_bias": {
                "bias_activation_state": bias_state,
            },
            "social_mask": {
                "mask_strain": mask_strain,
                "mask_fracture": mask_fracture,
            },
            "relational_vectors": {},
        }
    }


class TestVoiceUnitEnforcement(unittest.TestCase):
    def test_split_reply_segments_separates_stage_without_splitting_snake_case(self):
        seg = golem_voice.split_reply_segments(
            '*Sets the mug down.* "I checked the cognitive_regime note." _Glances away._'
        )
        self.assertIn("Sets the mug down.", seg["stage"])
        self.assertIn("Glances away.", seg["stage"])
        self.assertIn("cognitive_regime", seg["spoken"])
        self.assertNotIn("Sets the mug down", seg["spoken"])

    def test_plain_register_rejects_technical_dialect_and_allows_plain_speech(self):
        card = {
            "voice": {
                "register": "plain",
                "banned_registers": ["clinical", "systems_tech", "corporate_ops"],
                "allowed_terms": ["gauge"],
            }
        }
        req = {"tick": _make_tick(), "event": {"kind": "incoming", "text": "How are you holding up?"}}

        # Clean plain speech passes
        self.assertIsNone(
            golem_voice.voice_consistency_violation(req, "Tired, honestly. My shoulders ache a bit.", card)
        )
        # Single borderline word in ordinary English passes
        self.assertIsNone(
            golem_voice.voice_consistency_violation(req, "Give me a second to process that.", card)
        )
        # Allowed carve-out passes
        self.assertIsNone(
            golem_voice.voice_consistency_violation(req, "The pressure gauge on the boiler stuck again.", card)
        )
        # High-precision systems jargon rejected
        issue = golem_voice.voice_consistency_violation(
            req, "My bandwidth is low and I need to calibrate my parameters.", card
        )
        self.assertIsNotNone(issue)
        self.assertEqual(issue["code"], "technical_dialect_bleed")

        # Clustered borderline technical terms (>= 2) rejected
        issue = golem_voice.voice_consistency_violation(
            req, "My internal system is hitting a threshold and I cannot process the signal.", card
        )
        self.assertIsNotNone(issue)
        self.assertEqual(issue["code"], "technical_dialect_bleed")

        # Clinical drift rejected
        issue = golem_voice.voice_consistency_violation(
            req, "My nervous system is in dysregulation right now.", card
        )
        self.assertIsNotNone(issue)
        self.assertEqual(issue["code"], "technical_dialect_bleed")

        # Spec/report colon labels and markdown formatting rejected
        issue = golem_voice.voice_consistency_violation(req, "Status: tired and hungry.", card)
        self.assertEqual(issue["code"], "technical_dialect_bleed")
        issue = golem_voice.voice_consistency_violation(req, "- First point\n- Second point", card)
        self.assertEqual(issue["code"], "formatting_leak")

    def test_user_introduced_technical_word_does_not_false_positive(self):
        card = {"voice": {"register": "plain"}}
        req = {
            "tick": _make_tick(),
            "event": {"kind": "incoming", "text": "Did you check the server latency?"},
        }
        self.assertIsNone(
            golem_voice.voice_consistency_violation(
                req, "I don't even know what latency means, the page just froze.", card
            )
        )

    def test_golem_telemetry_bleed_rejected_even_on_technical_card(self):
        card = {"voice": {"register": "technical"}}
        req = {"tick": _make_tick(), "event": {"kind": "incoming", "text": "How do you feel?"}}
        issue = golem_voice.voice_consistency_violation(
            req, "My ocular fatigue and cortisol are high today.", card
        )
        self.assertIsNotNone(issue)
        self.assertEqual(issue["code"], "off_page_matrix")

    def test_card_openers_phrases_contractions_and_reactive_overflow(self):
        card = {
            "voice": {
                "register": "formal",
                "forbidden_openers": ["Of course."],
                "forbidden_phrases": ["my bad"],
                "contractions": "never",
                "max_words_reactive": 20,
            }
        }
        req = {"tick": _make_tick(), "event": {"kind": "incoming", "text": "Ready?"}}
        self.assertEqual(
            golem_voice.voice_consistency_violation(req, "Of course. Let us go.", card)["code"],
            "voice_forbidden_opener",
        )
        self.assertEqual(
            golem_voice.voice_consistency_violation(req, "Sorry, my bad entirely.", card)["code"],
            "voice_forbidden_phrase",
        )
        self.assertEqual(
            golem_voice.voice_consistency_violation(req, "I can't agree to that.", card)["code"],
            "voice_contractions",
        )
        self.assertIsNone(
            golem_voice.voice_consistency_violation(req, "I cannot agree to that.", card)
        )

        reactive_req = {
            "tick": _make_tick(stress=80, arousal=80, regime="reactive", involuntary="brace"),
            "event": {"kind": "incoming", "text": "Drop it."},
        }
        long_speech = " ".join(["word"] * 25)
        self.assertEqual(
            golem_voice.voice_consistency_violation(reactive_req, long_speech, card)["code"],
            "reactive_speech_overflow",
        )
        self.assertIsNone(
            golem_voice.voice_consistency_violation(reactive_req, "Back off. Now.", card)
        )

    def test_voc03_clinical_drift_blocked_under_stress_on_legacy_card(self):
        stressed_req = {
            "tick": _make_tick(stress=50, arousal=45),
            "event": {"kind": "incoming", "text": "Why are you shaking?"},
        }
        issue = golem_voice.voice_consistency_violation(
            stressed_req, "My nervous system is just showing hypervigilance.", card={}
        )
        self.assertIsNotNone(issue)
        self.assertEqual(issue["code"], "technical_dialect_bleed")

    def test_comfort_speech_rejected_only_under_dominant_hostile_emotion(self):
        card = {"voice": {"register": "plain"}}

        def angry_req():
            tick = _make_tick()
            tick["psychosomatic_snapshot"]["affective_state"] = {
                "primary_emotion": "anger", "emotional_intensity": 85,
                "emotions": {"anger": 85, "interest": 20},
            }
            return {"tick": tick, "event": {"kind": "incoming", "text": "I had a bad day."}}

        # Angry character offering therapy-style comfort is host drift.
        issue = golem_voice.voice_consistency_violation(
            angry_req(), "I'm sorry you had a bad day. That sounds really hard.", card
        )
        self.assertIsNotNone(issue)
        self.assertEqual(issue["code"], "affect_incongruent_support")

        # Same words are fine when the character is not hostile: in character.
        calm_req = {"tick": _make_tick(), "event": {"kind": "incoming", "text": "I had a bad day."}}
        self.assertIsNone(
            golem_voice.voice_consistency_violation(
                calm_req, "I'm sorry you had a bad day. That sounds really hard.", card
            )
        )
        warm_tick = _make_tick()
        warm_tick["psychosomatic_snapshot"]["affective_state"] = {
            "primary_emotion": "joy", "emotional_intensity": 80,
            "emotions": {"joy": 80, "affection": 60},
        }
        warm_req = {"tick": warm_tick, "event": {"kind": "incoming", "text": "I had a bad day."}}
        self.assertIsNone(
            golem_voice.voice_consistency_violation(
                warm_req, "That sounds really hard. I'm here for you.", card
            )
        )

        # Below the intensity floor the affect does not dominate; allowed.
        mild_tick = _make_tick()
        mild_tick["psychosomatic_snapshot"]["affective_state"] = {
            "primary_emotion": "anger", "emotional_intensity": 55,
            "emotions": {"anger": 55, "interest": 40},
        }
        mild_req = {"tick": mild_tick, "event": {"kind": "incoming", "text": "I had a bad day."}}
        self.assertIsNone(
            golem_voice.voice_consistency_violation(
                mild_req, "That sounds hard. Have you tried talking to someone?", card
            )
        )

        # Card-level carve-out still wins.
        carve_card = {"voice": {"register": "plain", "allowed_terms": ["that sounds really hard"]}}
        self.assertIsNone(
            golem_voice.voice_consistency_violation(
                angry_req(), "That sounds really hard.", carve_card
            )
        )

    def test_warm_stage_action_rejected_under_dominant_hostile_emotion(self):
        card = {"voice": {"register": "plain"}}
        tick = _make_tick()
        tick["psychosomatic_snapshot"]["affective_state"] = {
            "primary_emotion": "disgust", "emotional_intensity": 78,
            "emotions": {"disgust": 78},
        }
        req = {"tick": tick, "event": {"kind": "incoming", "text": "I had a bad day."}}

        issue = golem_voice.voice_consistency_violation(
            req, '*Smiles warmly.* "Sorry to hear that."', card
        )
        # Comfort speech is caught first; a neutral line with a warm beat is not.
        self.assertEqual(issue["code"], "affect_incongruent_support")
        issue = golem_voice.voice_consistency_violation(req, "*Hugs you.* Get out.", card)
        self.assertIsNotNone(issue)
        self.assertEqual(issue["code"], "action_affect_contradiction")

        # Neutral action under anger passes.
        self.assertIsNone(
            golem_voice.voice_consistency_violation(req, "*Slams the door.* Not my problem.", card)
        )

    def test_named_hostile_emotions_count_for_affect_congruence(self):
        card = {"voice": {"register": "plain"}}
        tick = _make_tick()
        tick["psychosomatic_snapshot"]["affective_state"] = {
            "primary_emotion": "jealousy", "emotional_intensity": 82,
            "emotions": {"jealousy": 82},
        }
        req = {"tick": tick, "event": {"kind": "incoming", "text": "I had a bad day."}}
        issue = golem_voice.voice_consistency_violation(
            req, "I'm sorry you had a bad day. That sounds hard.", card
        )
        self.assertIsNotNone(issue)
        self.assertEqual(issue["code"], "affect_incongruent_support")

    def test_co_resident_id_in_reply_is_a_hard_leak_and_name_is_a_soft_signal(self):
        card = {"voice": {"register": "plain"},
                "co_residents": [{"id": "psyche_tech", "name": "Psyche"}]}
        req = {"tick": _make_tick(), "event": {"kind": "incoming", "text": "Hi."}}

        # Machine ID of another instance in prose: hard reject.
        issue = golem_voice.voice_consistency_violation(req, "Ask psyche_tech about it.", card)
        self.assertIsNotNone(issue)
        self.assertEqual(issue["code"], "foreign_identity_leak")

        # Display name alone passes the hard check but trips the soft drift flag.
        self.assertIsNone(
            golem_voice.voice_consistency_violation(req, "Psyche would know.", card)
        )
        events = [{"decision": {"reply": "Psyche would know."}, "event": {"kind": "incoming", "text": "x"}}]
        drift = golem_voice.analyze_voice_drift(events, card)
        self.assertIn("cross_talk_signal", drift)
        self.assertEqual(drift["cross_talk_signal"]["name"], "Psyche")

        # No co_residents configured: nothing fires.
        self.assertIsNone(
            golem_voice.voice_consistency_violation(req, "Psyche would know.", {"voice": {"register": "plain"}})
        )

    def test_analyze_voice_drift_flags_register_creep_nominalizations_tics_and_questions(self):
        card = {
            "voice": {
                "register": "plain",
                "conversational_stance": "direct",
                "signature_tics": ["Look,"],
                "contractions": "prefer",
                "cadence": {"typical_words": [4, 15]},
            }
        }
        events = [
            {"event": {"text": "Hey"}, "decision": {"reply": "Look, I need to check the baseline before we start anything else right now, do you agree with that plan?"}},
            {"event": {"text": "Sure"}, "decision": {"reply": "Look, the prioritization and implementation of this configuration needs stabilization and optimization before we even start talking about moving forward with anyone else tonight, do you not think so?"}},
            {"event": {"text": "Okay"}, "decision": {"reply": "I will review the capacity and alignment across every department and make sure everything is lined up properly before tomorrow morning, does that work for you?"}},
        ]
        drift = golem_voice.analyze_voice_drift(events, card)
        self.assertIn("abstract_register_drift", drift)
        self.assertIn("register_creep", drift)
        self.assertIn("question_ending_habit", drift)
        self.assertIn("tic_saturation", drift)
        self.assertIn("length_drift", drift)
        self.assertIn("stiff_contraction_drift", drift)

        clean_events = [
            {"event": {"text": "Hey"}, "decision": {"reply": "*Sets the mug down.* Coffee's on the stove."}},
            {"event": {"text": "Thanks"}, "decision": {"reply": "*Pulls him into a quick hug.* Don't burn your tongue."}},
            {"event": {"text": "Cold out"}, "decision": {"reply": "*Shuts the latch behind them.* Rain woke me up too."}},
            {"event": {"text": "How'd you sleep?"}, "decision": {"reply": "*Leans against the counter.* Not great."}},
        ]
        # Distinct action-before-words replies must not be penalized.
        self.assertEqual(golem_voice.analyze_voice_drift(clean_events, card), {})

        repeated_stage_events = [
            {"event": {"text": "1"}, "decision": {"reply": "*Sighs heavily.* Fine."}},
            {"event": {"text": "2"}, "decision": {"reply": "*Sighs heavily.* Alright."}},
            {"event": {"text": "3"}, "decision": {"reply": "*Sighs heavily.* Sure."}},
        ]
        self.assertIn("repeated_stage_beat", golem_voice.analyze_voice_drift(repeated_stage_events, card))


class TestVoiceLoopIntegration(unittest.TestCase):
    def test_reply_with_stage_bleed_can_be_corrected_on_the_same_turn(self):
        with TemporaryDirectory() as tmp:
            card, db = (Path(tmp) / name for name in ("card.yaml", "mara.sqlite3"))
            card.write_text(PLAIN_CARD, encoding="utf-8")
            golem_loop.initialize_character(db, card)
            event = {"kind": "incoming", "id": "tea", "text": "Can I sit here?"}
            for reply, rule in (
                ("*Sets down her mug.* Sit here. _Glances away._", "stage_placement"),
                ("Sit here. *She sets the mug down*", "stage_placement"),
                ("*Sets down her mug.* _She smiles._\nSit here.", "stage_placement"),
                ("*Sets down her mug.*\n*She smiles.*\n*Her hands tremble.*\n*She nods.*", "stage_placement"),
                ("Sit here.\nShe feels warmth across her shoulders.", "unmarked_narration"),
            ):
                with self.subTest(rule=rule, reply=reply):
                    with self.assertRaisesRegex(ValueError, rule):
                        golem_loop.wake_character(db, lambda _: {
                            "id": "tea", "body_check": BODY_OK, "reply": reply,
                        }, event=event)
            corrected = (
                "*Sets down her mug.*\n"
                "*She smiles.*\n"
                "*Her fingers tremble.*\n\n"
                "You can sit *here*. She looks well today."
            )
            result = golem_loop.wake_character(db, lambda _: {
                "id": "tea", "body_check": BODY_OK, "reply": corrected,
            }, event=event)
            self.assertEqual(result["events"][0]["reply"], corrected)
            self.assertIsNone(golem_voice.voice_consistency_violation(
                {"tick": _make_tick()}, "*Sets down her mug.* Sit here.",
            ))

    def test_loop_enforces_plain_speech_projects_voice_guidance_and_keeps_prefix_stable(self):
        with TemporaryDirectory() as tmp:
            db = Path(tmp) / "mara.sqlite3"
            card = Path(tmp) / "card.yaml"
            card.write_text(PLAIN_CARD, encoding="utf-8")
            start = datetime(2026, 12, 10, 12, 0, tzinfo=timezone.utc)
            golem_loop.initialize_character(db, card, history_at=start.isoformat())

            seen_splits = []

            # Turn 1: Technical dialect reply is rejected and event remains pending
            def bad_decide(split):
                seen_splits.append(split)
                eid = split["dynamic_turn"]["event"]["id"]
                return {
                    "body_check": BODY_OK,
                    "id": eid,
                    "reply": "My cognitive bandwidth is below threshold; I need to calibrate my protocol.",
                }

            with self.assertRaisesRegex(ValueError, "technical_dialect_bleed"):
                golem_loop.wake_character(
                    db, bad_decide, split_cache=True,
                    event={
                        "id": "t1", "kind": "incoming",
                        "at": (start + timedelta(minutes=5)).isoformat(),
                        "relationship_target": "Elena",
                        "text": "You look beat. Want tea?",
                    },
                )

            # Verify teaching + projection in prepared split
            split1 = seen_splits[0]
            self.assertIn("voice_contract", split1["static_prefix"])
            self.assertEqual(split1["static_prefix"]["voice_contract"]["how_you_usually_speak"], "Plain everyday speech.")
            vg = split1["dynamic_turn"]["voice_guidance"]
            self.assertNotIn("active_mode", vg)
            self.assertTrue(vg["how_your_voice_sits_right_now"])
            self.assertEqual(vg["how_your_voice_changes_for_this_person"], {"Elena": "Drops pleasantries; blunt two-beat replies."})
            self.assertIn("technical/clinical dialect bleed", split1["dynamic_turn"]["reply_guidance"]["stance"])

            # Adopting a technical dialect is rejected on a plain card
            with self.assertRaisesRegex(ValueError, "conflicts with card voice.register"):
                golem_loop.wake_character(
                    db,
                    lambda s: {"body_check": BODY_OK, "id": "t1", "reply": "Tea sounds good.", "dialect": "technical clinical report"},
                    split_cache=True,
                )

            # Plain speech reply resolves cleanly
            res = golem_loop.wake_character(
                db,
                lambda s: {"body_check": BODY_OK, "id": "t1", "reply": "Yeah. Put the kettle on."},
                split_cache=True,
            )
            self.assertTrue(res["events"][0]["resolved"])

            # Turn 2 with headache + different timestamp keeps static_prefix hash identical
            # and emits somatic speech cue for headache
            turn2_splits = []
            res2 = golem_loop.wake_character(
                db,
                lambda s: (turn2_splits.append(s) or {"body_check": BODY_OK, "id": "t2", "reply": "Too loud. Keep it short."}),
                split_cache=True,
                event={
                    "id": "t2", "kind": "incoming",
                    "at": (start + timedelta(minutes=15)).isoformat(),
                    "text": "Here's the whole schedule for tomorrow.",
                    "stimulus": {"headache": 65, "social_comfort": 35},
                },
            )
            self.assertTrue(res2["events"][0]["resolved"])
            self.assertEqual(split1["prefix_hash"], turn2_splits[0]["prefix_hash"])
            self.assertIn("headache", turn2_splits[0]["dynamic_turn"]["voice_guidance"]["what_your_body_does_to_your_voice"])
            self.assertIn("Non-sexual comfort", turn2_splits[0]["dynamic_turn"]["expression_guidance"])
            self.assertIn("headache is physical load", turn2_splits[0]["dynamic_turn"]["expression_guidance"])

            # Status exposes voice_drift_stats
            status = golem_loop.execute(db, type("Args", (), {"command": "status"})())
            self.assertEqual(status["voice_drift_stats"]["reply_turns"], 2)


class TestCardAwareLinter(unittest.TestCase):
    def test_linter_cli_flags_card_register_and_opener_violations(self):
        with TemporaryDirectory() as tmp:
            card_path = Path(tmp) / "mara.yaml"
            card_path.write_text(PLAIN_CARD, encoding="utf-8")
            bad_prose = Path(tmp) / "scene.md"
            bad_prose.write_text(
                '"Of course. My bandwidth is low and I need to optimize the protocol."\n',
                encoding="utf-8",
            )
            proc = subprocess.run(
                [
                    sys.executable,
                    str(ROOT / "Framework" / "linter.py"),
                    str(bad_prose),
                    "--card", str(card_path),
                    "--only-critical",
                    "--json",
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(proc.returncode, 1)
            payload = json.loads(proc.stdout)
            self.assertTrue(payload["has_critical_leaks"])
            findings = payload["results"][str(bad_prose.resolve())]
            categories = {f["category"] for f in findings}
            self.assertIn("Card Forbidden Opener", categories)
            self.assertIn("Technical/Clinical Register Bleed", categories)

            clean_prose = Path(tmp) / "clean.md"
            clean_prose.write_text('"Put the kettle on. My head is pounding."\n', encoding="utf-8")
            self.assertEqual(audit_file(str(clean_prose), card={"voice": {"register": "plain"}}), [])


class TestPerPersonLexicon(unittest.TestCase):
    """BUG-5: vocabulary is personal; only thresholds and check structure stay global."""

    def req(self, text_event="How are you holding up?"):
        return {"tick": _make_tick(), "event": {"kind": "incoming", "text": text_event}}

    def angry_req(self):
        tick = _make_tick()
        tick["psychosomatic_snapshot"]["affective_state"] = {
            "primary_emotion": "anger", "emotional_intensity": 85,
            "emotions": {"anger": 85, "interest": 20},
        }
        return {"tick": tick, "event": {"kind": "incoming", "text": "I had a bad day."}}

    def test_register_remove_unbans_a_register_for_this_person_only(self):
        card = {"voice": {"register": "plain",
                          "lexicon": {"register_remove": ["systems_tech"]}}}
        # systems_tech high-precision jargon is no longer flagged for her
        self.assertIsNone(
            golem_voice.voice_consistency_violation(self.req(), "The telemetry readout looks off.", card))
        # clinical stays banned
        issue = golem_voice.voice_consistency_violation(self.req(), "That reads as hypervigilance to me.", card)
        self.assertEqual(issue["code"], "technical_dialect_bleed")
        # another character without the removal is still flagged
        other = {"voice": {"register": "plain"}}
        issue = golem_voice.voice_consistency_violation(self.req(), "The telemetry readout looks off.", other)
        self.assertEqual(issue["code"], "technical_dialect_bleed")

    def test_knowledge_domain_terms_are_native_not_drift(self):
        card = {"voice": {"register": "plain", "lexicon": {
            "knowledge_domains": {"systems analysis": ["schema", "telemetry"]}}}}
        self.assertIsNone(
            golem_voice.voice_consistency_violation(self.req(), "The schema has a bad field.", card))
        # Without the domain, the same word is drift for a plain-register card.
        plain = {"voice": {"register": "plain"}}
        issue = golem_voice.voice_consistency_violation(self.req(), "The schema has a bad field.", plain)
        self.assertEqual(issue["code"], "technical_dialect_bleed")

    def test_signature_terms_never_flagged(self):
        card = {"voice": {"register": "plain",
                          "lexicon": {"signature_terms": ["telemetry"]}}}
        self.assertIsNone(
            golem_voice.voice_consistency_violation(self.req(), "Telemetry says the boiler is fine.", card))
        profile = golem_voice.resolve_voice_profile(card)
        self.assertIn("telemetry", profile["signature_terms"])
        self.assertIn("telemetry", profile["allowed_terms"])

    def test_register_add_bans_extra_term_for_this_person_only(self):
        card = {"voice": {"register": "plain",
                          "lexicon": {"register_add": {"systems_tech": ["uptime"]}}}}
        issue = golem_voice.voice_consistency_violation(self.req(), "Uptime was fine all night.", card)
        self.assertEqual(issue["code"], "technical_dialect_bleed")
        self.assertIn("uptime", issue["matches"])
        other = {"voice": {"register": "plain"}}
        self.assertIsNone(
            golem_voice.voice_consistency_violation(self.req(), "Uptime was fine all night.", other))

    def test_comfort_terms_are_native_under_hostile_emotion(self):
        card = {"voice": {"register": "plain",
                          "lexicon": {"comfort_terms": ["that sounds really hard"]}}}
        self.assertIsNone(
            golem_voice.voice_consistency_violation(self.angry_req(), "That sounds really hard.", card))
        # A different comfort phrase is still host-voice under anger.
        issue = golem_voice.voice_consistency_violation(self.angry_req(), "I'm here for you.", card)
        self.assertEqual(issue["code"], "affect_incongruent_support")

    def test_drift_analysis_respects_native_vocabulary(self):
        card = {"voice": {"register": "plain", "lexicon": {
            "knowledge_domains": {"systems analysis": ["schema", "telemetry"]}}}}
        events = [{"decision": {"reply": f"The schema field {i} read the telemetry fine."},
                   "event": {"kind": "incoming", "text": "tell me about the boiler"}} for i in range(3)]
        flags = golem_voice.analyze_voice_drift(events, card)
        self.assertNotIn("register_creep", flags)
        plain = {"voice": {"register": "plain"}}
        flags = golem_voice.analyze_voice_drift(events, plain)
        self.assertIn("register_creep", flags)

    def test_default_profile_has_empty_lexicon_and_global_defaults(self):
        profile = golem_voice.resolve_voice_profile({"voice": {"register": "plain"}})
        self.assertEqual(profile["banned_registers"], ["clinical", "systems_tech", "corporate_ops"])
        self.assertEqual(profile["lexicon_register_add"], {})
        self.assertEqual(profile["lexicon_register_remove"], [])
        self.assertEqual(profile["signature_terms"], [])
        self.assertEqual(profile["knowledge_domains"], {})
        self.assertEqual(profile["knowledge_terms"], [])
        # Contract surfaces the lexicon for the decider.
        contract = golem_voice.build_voice_contract(
            {"voice": {"register": "plain",
                      "lexicon": {"signature_terms": ["vizier"],
                                  "knowledge_domains": {"court intrigue": ["vizier"]}}}})
        self.assertEqual(contract["signature_terms"], ["vizier"])
        self.assertEqual(contract["knowledge_domains"], {"court intrigue": ["vizier"]})


if __name__ == "__main__":
    unittest.main()
