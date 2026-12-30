"""Exercise the persistent loop with an injected clock and no live host."""

import json
import sqlite3
import subprocess
import sys
import unittest
from argparse import Namespace
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from scripts import golem  # Makes the scripts directory available to the CLI modules.
from scripts import golem_loop, golem_time


class TestDecisionPacket(unittest.TestCase):
    def test_restructure_private_blocks(self):
        raw = ('[Think]{"action":"wrong"}[/Think]{"id":"e",<think>note</think>'
               '"reply":"Hi[THINK]private[/THINK]!"}[think]late[/think]')
        expected = {"id": "e", "reply": "Hi!"}
        self.assertEqual(golem_loop.parse_decision_packet(raw), expected)
        with patch("sys.stdin") as stdin:
            stdin.read.return_value = raw
            self.assertEqual(golem_loop.read_decision(Path("-")), expected)
            with self.assertRaises(ValueError):
                golem_loop.read_object(Path("-"))

    def test_decoded_host_packet(self):
        packet = {"presentation": {"says": "Hello[Think]hidden[/Think]"}}
        result = golem_loop.parse_decision_packet(packet)
        self.assertEqual(result, {"presentation": {"says": "Hello"}})

    def test_wake_saves_only_the_public_decision(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            card, db = root / "card.yaml", root / "body.sqlite3"
            card.write_text("name: Mira\n", encoding="utf-8")
            at = (datetime.now(timezone.utc) - timedelta(seconds=1)).isoformat()
            golem_loop.initialize_character(db, card, history_at=at)

            def decide(request):
                return ('{"id":"greet",[Think]private[/Think]"reply":"Hi!",'
                        '"body_check":{"ate":false,"slept":false,"sensation":"none","peaked":false}}')

            event = {"id": "greet", "kind": "incoming", "at": at, "stimulus": {"text": "Hello"}}
            result = golem_loop.wake_character(db, decide, event=event, max_events=1)
            self.assertEqual(result["events"][0]["reply"], "Hi!")
            with sqlite3.connect(db) as conn:
                saved, = conn.execute("SELECT decision FROM events WHERE id='greet'").fetchone()
                self.assertNotIn("private", saved)

    def test_ambiguous_boundaries(self):
        for part in ("[Think]", "[/think]", "[think]x</think>",
                     "[think][think]x[/think][/think]", "1[Think]x[/Think]2"):
            with self.subTest(part=part), self.assertRaises(ValueError):
                golem_loop.parse_decision_packet('{"id":"e","value":' + part + '}')


class TestSubjectiveTime(unittest.TestCase):
    def test_human_duration_readings(self):
        self.assertEqual(golem_time.human_duration(0), "moments")
        self.assertEqual(golem_time.human_duration(300), "5 minutes")
        self.assertEqual(golem_time.human_duration(3600), "about an hour")
        self.assertEqual(golem_time.human_duration(7260), "2 hours")
        self.assertEqual(golem_time.human_duration(86400), "about a day")
        self.assertEqual(golem_time.human_duration(172800), "2 days")

    def test_subjective_time_scale_compresses_and_stretches(self):
        calm = {"autonomic_state": {"stress": 10}, "affective_state": {"emotions": {}}}
        self.assertEqual(golem_time.subjective_time_scale(calm), 1.0)
        engaged = {"autonomic_state": {"stress": 10}, "affective_state": {"emotions": {"interest": 80}}}
        self.assertEqual(golem_time.subjective_time_scale(engaged), 0.7)
        stressed = {"autonomic_state": {"stress": 80}, "affective_state": {"emotions": {}}}
        self.assertEqual(golem_time.subjective_time_scale(stressed), 1.5)
        both = {"autonomic_state": {"stress": 80}, "affective_state": {"emotions": {"interest": 80, "unease": 70}}}
        self.assertEqual(golem_time.subjective_time_scale(both), 1.05)


class TestGolemLoop(unittest.TestCase):
    def test_touch_updates_the_body_without_a_separate_comfort_report(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            card, log, db = root / "card.yaml", root / "log.yaml", root / "body.sqlite3"
            card.write_text("name: Mira\n", encoding="utf-8")
            log.write_text("relational_baselines: {friend: {emotional_safety: 80}}\n", encoding="utf-8")
            now = datetime.now(timezone.utc) - timedelta(seconds=1)
            golem_loop.initialize_character(db, card, log=log, history_at=now.isoformat())
            senses = {"touch": {"intensity": 6, "region": "left_hand", "quality": "pressure", "contact": "person"}}

            def decide(request):
                self.assertEqual(request["body"]["where_you_feel_it"]["left hand"]["pressure"], 6)
                return {"id": request["event"]["id"],
                        "body_check": {"ate": False, "slept": False, "sensation": "felt", "peaked": False},
                        "experience": {"stimulus": {"senses": senses}}}

            result = golem_loop.wake_character(db, decide, event={
                "id": "hand", "kind": "incoming", "at": now.isoformat(), "relationship_target": "friend",
                "stimulus": {"senses": senses},
            }, max_events=1)
            body = result["events"][0]["body_response"]
            self.assertGreater(body["after"]["endocrine_state"]["oxytocin"], 15)
            self.assertEqual(body["before"]["endocrine_state"]["oxytocin"],
                             body["after"]["endocrine_state"]["oxytocin"])
            self.assertEqual(body["after"]["senses"]["touch"]["provenance"]["source"], "world_event")

    def test_sensory_cues_recall_memories_and_music_can_return_in_silence(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            card, db, log = root / "card.yaml", root / "body.sqlite3", root / "character_log.yaml"
            card.write_text("name: Mira\n", encoding="utf-8")
            log.write_text(
                "memories:\n  detailed:\n"
                "    - {id: spices, summary: A winter baking ritual, cues: [vanilla]}\n"
                "    - {id: pastry, summary: The bakery used vanilla in the custard, cues: [bakery counter]}\n"
                "    - {id: song, summary: Knows the opening of the ferry tune by ear, cues: [ferry tune]}\n"
                "    - {id: sunset, summary: Copper light on the water below the old jetty, cues: [jetty sunset]}\n",
                encoding="utf-8",
            )
            start = datetime.now(timezone.utc) - timedelta(days=2)
            golem_loop.initialize_character(db, card, log=log, history_at=start.isoformat())
            vanilla = {"smell": {"intensity": 55, "cues": ["vanilla"], "sustained": True}}
            seen = []

            def turn(ident, interval, stimulus=None, experience=None):
                def decide(request):
                    seen.append(request)
                    return {"id": request["event"]["id"],
                            "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                            **({"experience": {"stimulus": experience}} if experience else {})}
                golem_loop.wake_character(db, decide, max_events=1, event={
                    "id": ident, "kind": "world", "at": (start + interval).isoformat(),
                    "stimulus": stimulus or {},
                })
                return seen[-1]

            first = turn("bakery", timedelta(), {"senses": {"smell": {"intensity": 70, "cues": ["vanilla"]}}})
            self.assertIn("spices", {item["id"] for item in first["recalled_memories"]})
            self.assertIn("pastry", {item["id"] for item in first["recalled_memories"]})
            faint = turn("background", timedelta(hours=3), {"senses": {"smell": {"intensity": 1, "cues": ["vanilla"]}}})
            self.assertNotIn("recalled_memories", faint)
            recalled = turn("doorway", timedelta(days=1), {"senses": vanilla})
            self.assertIn("Smell (vanilla): 55/100", recalled["current_cues"])
            self.assertIn("episode:bakery", {item["id"] for item in recalled["recalled_memories"]})
            repeated = turn("still-there", timedelta(days=1, seconds=1), {"senses": vanilla})
            self.assertNotIn("recalled_memories", repeated)

            quiet = turn("humming", timedelta(days=1, seconds=2), {"memory_cues": ["ferry tune"]},
                         experience={"memory_cues": ["jetty sunset"]})
            self.assertIn("song", {item["id"] for item in quiet["recalled_memories"]})
            self.assertFalse(any(cue.startswith("Hearing") for cue in quiet["current_cues"]))
            imagined = turn("image", timedelta(days=1, minutes=10))
            image, = imagined["recalled_memories"]
            self.assertEqual(image["id"], "sunset")
            self.assertIn("Copper light", image["summary"])
            self.assertFalse(any(cue.startswith("Sight") for cue in imagined["current_cues"]))
            self.assertNotIn("recalled_memories", turn("later", timedelta(days=1, minutes=10, seconds=1)))

            turn("new-room", timedelta(days=1, minutes=10, seconds=2),
                 experience={"senses": {"smell": {"intensity": 60, "cues": ["vanilla"]}}})
            after = turn("after-noticing", timedelta(days=1, minutes=11))
            self.assertIn("spices", {item["id"] for item in after["recalled_memories"]})
            self.assertNotIn("recalled_memories", turn("after-recall", timedelta(days=1, minutes=12)))

    def test_sensory_input_and_feedback_reach_the_live_runtime(self):
        with TemporaryDirectory() as directory:
            card = Path(directory) / "card.yaml"
            card.write_text("name: Mira\n", encoding="utf-8")
            db = Path(directory) / "runtime.sqlite3"
            now = datetime.now(timezone.utc) - timedelta(seconds=10)
            golem_loop.initialize_character(db, card, history_at=now.isoformat())

            def decide(request):
                self.assertIn("Smell (earthy): 55/100", request["current_cues"])
                self.assertNotIn("world_event", " ".join(request["current_cues"]))
                return {"id": request["event"]["id"],
                        "body_check": {"ate": False, "slept": False, "sensation": "felt", "peaked": False},
                        "experience": {"stimulus": {
                            "senses": {"taste": {"intensity": 30, "quality": "salty",
                                                 "aroma": {"intensity": 60, "quality": "smoky"}}}}}}

            result = golem_loop.wake_character(
                db, decide, event={"id": "sense", "kind": "world", "at": now.isoformat(),
                                    "stimulus": {"senses": {"smell": {"intensity": 55, "quality": "earthy"}}}},
                max_events=1,
            )
            response = result["events"][0]["body_response"]
            event_stamp = {"event_id": "sense", "at": now.isoformat()}
            self.assertEqual(response["before"]["senses"]["smell"]["provenance"],
                             {"source": "world_event", **event_stamp})
            self.assertEqual(response["after"]["senses"]["taste"]["intensity"], 30)
            report = {"source": "character_report", **event_stamp}
            self.assertEqual(response["after"]["senses"]["taste"]["provenance"], report)
            self.assertEqual(response["after"]["flavor"]["aroma_quality"], "smoky")
            self.assertEqual(response["after"]["flavor"]["provenance"], {"taste": report, "aroma": report})
            self.assertEqual(response["after"]["senses"]["smell"], response["before"]["senses"]["smell"])
            with golem_loop.transaction(db) as connection:
                traces = golem_loop.runtime_config(connection)["history"]["senses"]
                self.assertEqual(traces["food_aroma"]["provenance"], report)

    def test_authored_pleasure_source_and_felt_enjoyment_are_distinct(self):
        with TemporaryDirectory() as directory:
            card = Path(directory) / "music.yaml"
            card.write_text("name: Rowan\nage: 32\ncanon_adult: true\npleasure_sources: [playing duets]\n")
            db = Path(directory) / "music.sqlite3"
            now = datetime.now(timezone.utc) - timedelta(minutes=1)
            golem_loop.initialize_character(db, card, history_at=now.isoformat())

            def hear_music(request):
                self.assertEqual(request["identity_anchor"]["pleasure_sources"], ["playing duets"])
                self.assertNotIn("pleasure", request["emotions"])
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"], "experience": {"stimulus": {"emotions": {"pleasure": 80}}}}

            result = golem_loop.wake_character(db, hear_music, event={
                "id": "duet", "kind": "incoming", "text": "Fancy playing duets?",
                "at": now.isoformat()})
            after = result["events"][0]["body_response"]["after"]
            self.assertEqual(after["emotions"]["pleasure"], 80)
            self.assertEqual(after["sexual_arousal"], 0)

            def hear_next_bar(request):
                self.assertEqual(request["emotions"]["pleasure"], 40)
                # At rest the compact body omits the field: absent means 0.
                self.assertEqual(request["body"].get("sexual_arousal", 0), 0)
                self.assertIn("savors", request["expression_guidance"])
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"]}

            golem_loop.wake_character(db, hear_next_bar, event={
                "id": "next", "kind": "incoming", "at": (now + timedelta(seconds=10)).isoformat()})

    def test_body_reports_both_pleasures_across_host_wakes(self):
        with TemporaryDirectory() as directory:
            card = Path(directory) / "character.yaml"
            card.write_text("name: Rowan\nage: 32\ncanon_adult: true\n"
                            "physical_pleasure_sources: [warm water]\nsexual_pleasure_sources: [private preference]\n")
            db = Path(directory) / "runtime.sqlite3"
            start = datetime.now(timezone.utc) - timedelta(minutes=5)
            golem_loop.initialize_character(db, card, history_at=start.isoformat())

            def observe(request):
                self.assertEqual(request["identity_anchor"]["physical_pleasure_sources"], ["warm water"])
                self.assertEqual(request["identity_anchor"]["sexual_pleasure_sources"], ["private preference"])
                self.assertEqual(request["body"]["physical_pleasure"], 70)
                self.assertEqual(request["body"].get("sexual_pleasure", 0), 0)
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "observe", "experience": {"stimulus": {"sexual_pleasure": 44}}}

            event = {"id": "observe", "kind": "incoming", "at": start.isoformat(),
                     "stimulus": {"physical_pleasure": 70}}
            first = golem_loop.wake_character(db, observe, event=event)["events"][0]
            self.assertEqual(first["body_response"]["after"]["physical_pleasure"], 70)
            self.assertEqual(first["body_response"]["after"]["sexual_pleasure"], 44)
            # Direct stimulation of a private preference raises a modest genital
            # response on its own (tactile_excitation, default gain 0.5): the body
            # responds to touch without an interpersonal attraction appraisal.
            self.assertEqual(first["body_response"]["after"]["sexual_arousal"], 22)

            def clear_sensation(request):
                self.assertEqual(request["body"]["physical_pleasure"], 35)
                self.assertEqual(request["body"]["sexual_pleasure"], 22)
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "later", "experience": {"stimulus": {"physical_pleasure": 0}}}

            later = {"id": "later", "kind": "incoming", "at": (start + timedelta(minutes=2)).isoformat()}
            last = golem_loop.wake_character(db, clear_sensation, event=later)["events"][0]
            self.assertEqual(last["body_response"]["after"]["physical_pleasure"], 0)
            self.assertEqual(last["body_response"]["after"]["sexual_pleasure"], 22)
            with golem_loop.transaction(db) as connection:
                history = golem_loop.runtime_config(connection)["history"]
                self.assertEqual((history["physical_pleasure"], history["sexual_pleasure"]), (0, 22))

    def test_orgasm_after_appraisal_is_durable_and_retry_safe(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            db, card = root / "runtime.sqlite3", root / "card.yaml"
            card.write_text("name: Rowan\nage: 30\ncanon_adult: true\n")
            start = datetime.now(timezone.utc) - timedelta(minutes=5)
            golem_loop.initialize_character(db, card, history_at=start.isoformat())
            event = {"id": "peak", "kind": "incoming", "at": start.isoformat()}

            def observe(request):
                self.assertFalse(request["body"].get("orgasm", False))
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": True}, "id": "peak", "experience": {"stimulus": {"sexual_pleasure": 90}}}

            result = golem_loop.wake_character(db, observe, event=event)
            body_response = result["events"][0]["body_response"]
            after = body_response["after"]
            self.assertTrue(after["orgasm"])
            self.assertEqual(after["orgasm_recovery"], 100)
            dopamine = after["endocrine_state"]["dopamine"]
            self.assertGreater(dopamine, body_response["before"]["endocrine_state"]["dopamine"])
            golem_loop.wake_character(db, self.fail, event=event)
            with golem_loop.transaction(db) as connection:
                history = golem_loop.runtime_config(connection)["history"]
                self.assertEqual(history["last_fatigue"], after["fatigue"])
                self.assertEqual(history["hormones"]["dopamine"], dopamine)

            def later(request):
                self.assertFalse(request["body"].get("orgasm", False))
                self.assertEqual(request["body"]["orgasm_recovery"], 80)
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "later"}
            golem_loop.wake_character(db, later, event={
                "id": "later", "kind": "incoming", "at": (start + timedelta(minutes=2)).isoformat()})

    def test_depiction_ceiling_uses_cast_cards_and_leaves_body_intact(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            db, pack = root / "runtime.sqlite3", root / "pack.yaml"
            pack.write_text("characters:\n  a: {name: A, age: 22, canon_adult: true}\n"
                            "  b: {age: 18, canon_adult: true}\n  c: {age: 17, canon_adult: true}\n"
                            "  d: {age: 30}\n  e: {canon_adult: true}\n")
            now = datetime.now(timezone.utc) - timedelta(minutes=1)
            golem_loop.initialize_character(db, pack, slug="a", history_at=now.isoformat())
            cases = [
                ("explicit", ["a", "b"], "explicit"), ("fade_to_black", ["a"], "fade_to_black"),
                ("sfw", ["a", "b"], "sfw"), ("explicit", ["a", "b", "c"], "sfw"),
                ("explicit", ["a", "d"], "sfw"), ("explicit", ["a", "e"], "sfw"),
                ("explicit", ["a", "missing"], "sfw"), ("explicit", [], "sfw"),
                ("explicit", ["b"], "sfw"), ("explicit", None, "sfw"),
            ]
            for index, (mode, cast, expected) in enumerate(cases):
                with self.subTest(mode=mode, cast=cast):
                    def decide(request):
                        with golem_loop.transaction(db) as conn:
                            full = golem_loop.pending_request(conn)
                        render = request["app_render"]
                        # The ceiling arrives as an instruction, and the
                        # stored request keeps the code a host can parse.
                        self.assertEqual(full["app_render"]["depiction"], expected)
                        self.assertIn({"sfw": "Keep everything non-sexual",
                                       "fade_to_black": "Fade out",
                                       "explicit": "sexual detail is permitted"}[expected],
                                      render["how_far_depiction_may_go"])
                        self.assertNotIn("depiction", request["event"])
                        self.assertEqual("guide" in render, expected != "sfw")
                        self.assertEqual(golem_loop.decision_context(full)["app_render"], render)
                        body = full["tick"]["psychosomatic_snapshot"]["autonomic_state"]
                        self.assertEqual(body["physical_pleasure"], 40)
                        return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"]}
                    event = {"id": str(index), "at": now.isoformat(), "kind": "incoming", "depiction": mode,
                             "scene_characters": cast, "stimulus": {"physical_pleasure": 40}}
                    golem_loop.wake_character(db, decide, event=event)

    def test_unknown_actor_age_keeps_the_scene_ordinary(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            card, db = root / "actor.yaml", root / "runtime.sqlite3"
            card.write_text("name: Rowan\ncanon_adult: true\nage: null\n")
            golem_loop.initialize_character(db, card)
            def decide(request):
                self.assertIn("Keep everything non-sexual", request["app_render"]["how_far_depiction_may_go"])
                self.assertNotIn("guide", request["app_render"])
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"]}
            golem_loop.wake_character(db, decide, event={
                "id": "scene", "kind": "incoming", "scene_characters": ["rowan"], "depiction": "explicit"})

    def test_transport_message_fields_survive_recall_echo_check_and_recent_history(self):
        words = "Remember the harbor before sunrise?"
        memories = {"footnote": ["older authored note", {"cues": ["harbor"]}, {"cues": ["violin"]}]}
        for data in ({"context": words}, {"text": words}, {"message": words}, {"stimulus": {"text": words}}):
            with self.subTest(data=data):
                event = {"id": "message", "kind": "incoming", "host_notes": "violin", **data}
                recent = [{"event": event, "decision": {"reply": words}}]
                self.assertEqual(golem_loop.extract_memory_cues(event, event.get("stimulus", {}), memories),
                                 ["harbor"])
                self.assertEqual(golem_loop.compact_recent_events(recent)[0]["context"], words)
                self.assertTrue(golem_loop.repeated_reply_pattern(recent)["echoing_user"])

    def test_python_retry_retrieves_exact_accepted_reply(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            golem_loop.initialize_character(db, golem.ROOT / "Characters/_template.yaml")
            first = {"id": "a", "kind": "incoming", "context": "Tea?"}
            for event, reply in ((first, "Yes please."), ({**first, "id": "b"}, "Later.")):
                golem_loop.wake_character(db, lambda r: {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": r["event"]["id"], "reply": reply}, event=event)
            retry = golem_loop.wake_character(db, self.fail, event=first)
            self.assertEqual(retry["events"], [{"id": "a", "status": "resolved", "resolved": False,
                                                "reply": "Yes please."}])
            with golem_loop.transaction(db) as c:
                self.assertEqual(golem_loop.runtime_config(c)["history"]["event_sequence"], 2)

    def test_malformed_queued_event_cannot_block_following_message(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            golem_loop.initialize_character(db, golem.ROOT / "Characters/_template.yaml")
            bad = {"id": "old-bad", "kind": "world", "expectation_context": []}
            with self.assertRaisesRegex(ValueError, "expectation_context"):
                golem_loop.wake_character(db, self.fail, event=bad)
            with golem_loop.transaction(db) as c:
                # Simulate a row queued by a version that accepted this input.
                c.execute("INSERT INTO events(id, due, input) VALUES (?, ?, ?)",
                          (bad["id"], datetime.now(timezone.utc).timestamp(), json.dumps(bad)))
            result = golem_loop.wake_character(db, lambda r: {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": r["event"]["id"], "reply": "Hello."},
                                               event={"id": "valid", "kind": "incoming"})
            failed, accepted = result["events"]
            self.assertEqual(failed["status"], "failed")
            self.assertEqual(accepted["reply"], "Hello.")
            with golem_loop.transaction(db) as c:
                self.assertEqual(golem_loop.runtime_config(c)["history"]["event_sequence"], 1)

    def test_compact_cli_delivers_computed_values_and_resumes_by_id(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            golem_loop.initialize_character(db, golem.ROOT / "Characters/_template.yaml")
            loop = [sys.executable, str(golem.ROOT / "scripts/run.py"), "golem", "loop", "--db", str(db)]

            def run(args, data=None):
                result = subprocess.run(loop + args, text=True, input=json.dumps(data), capture_output=True, check=True)
                return json.loads(result.stdout)

            first = {"id": "one", "kind": "incoming", "context": "Good morning.",
                     "stimulus": {"appraisal": {"delight": 71}, "emotions": {"pride": 24},
                                  "somatic_map": {"palm": {"warmth": 45}}}}
            second = {"id": "two", "kind": "incoming", "context": "Going out?"}
            prepared = run(["prepare", "--event", "-"], first)
            request = prepared["request"]
            self.assertEqual(prepared["status"], "pending")
            self.assertNotIn("tick", request)
            self.assertNotIn("stimulus", request["event"])
            self.assertIn("identity_anchor", request)
            full = run(["pending"])
            affect = full["tick"]["psychosomatic_snapshot"]["affective_state"]
            body = full["tick"]["psychosomatic_snapshot"]["autonomic_state"]
            # Same measurements, said the way a person would say them.
            self.assertEqual(request["body"]["where_you_feel_it"],
                             {r.replace("_", " "): v for r, v in body["somatic_map"].items()})
            self.assertEqual(sorted(request["body"]["body_readings"].values()),
                             sorted(body["somatic_telemetry"].values()))
            self.assertEqual(request["body"]["body_readings"]["pulse_variation"],
                             body["somatic_telemetry"]["hrv"])
            self.assertEqual(request["expression_guidance"], full["expression_guidance"])
            self.assertNotIn("endocrine_state", request["body"])
            self.assertEqual(request["emotions"], affect["emotions"])
            self.assertEqual(request["emotions"]["joy"], 71)
            self.assertEqual(request["emotions"]["pride"], 24)
            del affect["emotions"]
            legacy = golem_loop.decision_context(full)
            self.assertEqual(legacy["emotions"], {affect["primary_emotion"]: affect["emotional_intensity"]})
            self.assertEqual(run(["prepare", "--event", "-"], second), prepared)
            self.assertEqual(run(["prepare"]), prepared)
            decision = {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "one", "reply": "Coffee?"}
            receipt = run(["resolve", "--receipt", "-"], decision)
            self.assertEqual(receipt, {"status": "resolved", "id": "one", "reply": "Coffee?"})
            self.assertEqual(run(["resolve", "--receipt", "-"], decision), receipt)
            self.assertEqual(run(["prepare", "--event", "-"], first), receipt)
            second_request = run(["prepare", "--event", "-"], second)["request"]
            self.assertEqual(second_request["event"]["id"], "two")
            self.assertIn("pride", second_request["emotions"])
            self.assertNotIn("reply", run(["resolve", "--receipt", "-"], {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "two"}))
            self.assertEqual(run(["prepare"]), {"status": "idle"})

    def test_prepare_preserves_incoming_boundary_screen(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            card = Path(directory) / "character.yaml"
            card.write_bytes((golem.ROOT / "Characters/_template.yaml").read_bytes())
            golem_loop.initialize_character(db, card, owned_files=[card])
            event = Path(directory) / "event.json"
            event.write_text(json.dumps({"id": "incoming", "kind": "incoming"}))
            with self.assertRaisesRegex(ValueError, "boundary assessment"):
                golem_loop.execute(db, Namespace(command="prepare", event=event))
            with golem_loop.transaction(db) as connection:
                self.assertEqual(connection.execute("SELECT count(*) FROM events").fetchone()[0], 0)

    def test_compact_python_callback_keeps_character_choice(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            golem_loop.initialize_character(db, golem.ROOT / "Characters/_template.yaml")
            seen = []

            def decide(request):
                seen.append(request["emotions"]["anger"])
                self.assertNotIn("tick", request)
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"]}

            event = {"kind": "incoming", "id": "news", "stimulus": {"appraisal": {"frustration": 84}}}
            result = golem_loop.wake_character(db, decide, event=event)
            self.assertEqual(seen, [84])
            self.assertNotIn("reply", result["events"][0])

    def test_compact_is_the_default_and_omits_resting_body_values(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            golem_loop.initialize_character(db, golem.ROOT / "Characters/_template.yaml")
            seen = []

            def decide(request):
                seen.append(request)
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"]}

            # No compact flag: the default already delivers the compact context.
            golem_loop.wake_character(db, decide, event={"kind": "incoming", "id": "quiet",
                                                        "stimulus": {"appraisal": {"interest": 30}}})
            self.assertEqual(len(seen), 1)
            request = seen[0]
            self.assertNotIn("tick", request)
            # Machinery identifiers stay in the stored snapshot. A quiet
            # turn claims no pull, so it presents no winner either.
            self.assertNotIn("winning_drive", request)
            self.assertNotIn("leading_pull", request)
            self.assertIn("competing_drives", request)
            body = request["body"]
            # At rest, markers at their resting value are absent, not zero.
            self.assertNotIn("sexual_arousal", body)
            self.assertNotIn("lingering_arousal", body)
            self.assertIn("activity", body)
            self.assertGreater(body["arousal"], 0)  # Appraised interest raised activation.

    def test_older_recent_history_is_truncated_more_than_the_current_turn(self):
        older = ("an older turn " + "x" * 400, "an older reply " + "y" * 400)
        current = ("the current turn " + "x" * 400, "the current reply " + "y" * 400)
        def entry(context, reply):
            return {"event": {"id": context[:8], "kind": "incoming", "context": context},
                    "decision": {"action": "answers", "outcome": "moves on", "reply": reply}}
        compact = golem_loop.compact_recent_events([entry(*older), entry(*current)], older_limit=120)
        self.assertEqual(len(compact[0]["context"]), 120)
        self.assertEqual(len(compact[0]["reply"]), 120)
        self.assertEqual(len(compact[1]["context"]), 320)
        self.assertEqual(len(compact[1]["reply"]), 320)
        # Without older_limit the original caps stay uniform at 320.
        legacy = golem_loop.compact_recent_events([entry(*older)])
        self.assertEqual(len(legacy[0]["context"]), 320)

    def test_character_can_adopt_revise_and_clear_dialect(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            golem_loop.initialize_character(db, golem.ROOT / "Characters/_template.yaml")
            turns = [(None, {"dialect": "Scots at home"}), ("Scots at home", {}),
                     ("Scots at home", {"dialect": "Mostly Glaswegian"}),
                     ("Mostly Glaswegian", {"dialect": None}), (None, {})]
            for i, (expected, change) in enumerate(turns):
                def decide(request):
                    # An absent dialect in the compact context means none.
                    self.assertEqual(request.get("dialect"), expected)
                    return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"], **change}
                golem_loop.wake_character(db, decide, event={"kind": "incoming", "id": str(i)})

    def test_incoming_host_receives_private_context_separately_on_retry(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            golem_loop.initialize_character(db, golem.ROOT / "Characters/_template.yaml")
            event = {"kind": "incoming", "id": "visitor", "context": "I used to live near here.",
                     "host_notes": "The character remembers her brother leaving town."}

            def interrupted(request):
                raise RuntimeError("host interrupted")

            with self.assertRaisesRegex(RuntimeError, "host interrupted"):
                golem_loop.wake_character(db, interrupted, event=event)

            def resume(request):
                # Her scene survives the retry whole; only the turn's code
                # became the sentence it meant.
                self.assertEqual({k: v for k, v in request["event"].items()
                                  if k != "what_this_turn_is"},
                                 {k: v for k, v in event.items() if k != "kind"})
                self.assertIn("Someone has spoken to you", request["event"]["what_this_turn_is"])
                self.assertEqual(set(request["reply_guidance"]), {"stance", "disclosure", "relationship"})
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "visitor", "reply": "Which street?"}

            result = golem_loop.wake_character(db, resume)
            self.assertEqual(result["events"][0]["reply"], "Which street?")

    def test_idle_decision_schedules_a_plan_that_survives_restart(self):
        start = datetime(2026, 11, 19, 17, tzinfo=timezone.utc)
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            args = Namespace(
                card=golem.ROOT / "Characters" / "_template.yaml", slug=None, log=None,
                import_history=None, history_at=None, idle_seconds=60)
            with golem_loop.transaction(db) as connection:
                golem_loop.setup(connection, args, start)
            with golem_loop.transaction(db) as connection:
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                self.assertEqual(golem_loop.advance(connection, config, start)["status"], "idle")
                first = golem_loop.advance(connection, config, start + timedelta(minutes=1))
                self.assertEqual(first["status"], "pending")

            with golem_loop.transaction(db) as connection:
                request = golem_loop.pending_request(connection)
                self.assertEqual(request["event"]["kind"], "idle")
                self.assertNotIn("reply_guidance", request)
                self.assertEqual(request["tick"]["golem_meta"]["elapsed_ms"], 60_000)
                history = request["tick"]["next_history"]
                self.assertEqual(golem_loop.advance(connection, config, start + timedelta(minutes=2))["status"],
                                 "waiting_for_host")
                decision = {
                    "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, 
                    "id": first["id"], "action": "Starts practicing piano.",
                    "outcome": "Leaves a difficult passage for later.",
                    "learning": {"topic": "Piano", "observation": "Practicing hands separately helps."},
                    "plans": [{
                        "id": "practice", "at": (start + timedelta(minutes=2)).isoformat(),
                        "context": "Return to the difficult passage.", "topic": "piano",
                    }],
                }
                self.assertTrue(golem_loop.resolve(connection, decision, history, start)["resolved"])
                self.assertFalse(golem_loop.resolve(connection, decision, history, start)["resolved"])

            with golem_loop.transaction(db) as connection:
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                event = {
                    "id": "back-home", "kind": "incoming",
                    "at": (start + timedelta(minutes=3)).isoformat(),
                }
                self.assertTrue(golem_loop.enqueue(connection, event, config["history"], start)["queued"])
                self.assertFalse(golem_loop.enqueue(connection, event, config["history"], start)["queued"])
                self.assertEqual(golem_loop.advance(connection, config, start + timedelta(minutes=3))["id"],
                                 "practice")
                request = golem_loop.pending_request(connection)
                self.assertEqual(request["recent"][0]["action"], decision["action"])
                self.assertEqual(request["learned"], [{**decision["learning"], "event_id": first["id"]}])
                self.assertEqual(request["tick"]["next_history"]["event_sequence"], 2)
                golem_loop.resolve(connection, {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "practice"}, request["tick"]["next_history"], start)
                self.assertEqual(golem_loop.advance(connection, config, start + timedelta(minutes=3))["id"],
                                 "back-home")

    def test_maintenance_pressure_is_advisory_and_meal_updates_hunger_once(self):
        start = datetime(2026, 11, 19, 17, tzinfo=timezone.utc)
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            args = Namespace(card=golem.ROOT / "Characters" / "_template.yaml", slug=None, log=None,
                             import_history=None, history_at=None, idle_seconds=60)
            with golem_loop.transaction(db) as connection:
                golem_loop.setup(connection, args, start)
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                config["history"].update(hunger=65)
                connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
                result = golem_loop.advance(connection, config, start + timedelta(seconds=60))
                request = golem_loop.pending_request(connection)
                self.assertEqual(request["maintenance_needs"]["hunger"], 65)
                self.assertTrue(request["maintenance_needs"]["suggested_evaluation"])
                self.assertIn("Check available food and recent meals", golem_loop.decision_context(request)["goal_guidance"])
                self.assertTrue(request["behavior_guidance"]["body_pressure_is_not_an_action_order"])
                self.assertIn("mirror", request["behavior_guidance"]["avoid_automatic_echo_or_repetition"])
                decision = {"id": result["id"], "body_check": {"ate": True, "slept": False, "sensation": "none", "peaked": False},
                            "action": "Eats after finishing work."}
                for misplaced_effect in ({"food_intake": 30}, {"stimulus": {"food_intake": 30}}):
                    with self.subTest(misplaced_effect=misplaced_effect):
                        with self.assertRaisesRegex(ValueError, "experience.stimulus.food_intake"):
                            golem_loop.resolve(connection, {**decision, **misplaced_effect},
                                               request["tick"]["next_history"], start)
                self.assertEqual(golem_loop.pending_request(connection)["event"]["id"], result["id"])
                decision["experience"] = {"food_intake": 30}
                golem_loop.resolve(connection, decision, request["tick"]["next_history"], start)
                retry = golem_loop.resolve(connection, decision, request["tick"]["next_history"], start)
                self.assertFalse(retry["resolved"])
                stored = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                self.assertAlmostEqual(stored["history"]["hunger"], 35 + 4 / 60)
                next_at = start + timedelta(minutes=2)
                golem_loop.enqueue(connection, {"id": "after-meal", "kind": "incoming", "text": "How was work?",
                                                "at": next_at.isoformat()}, stored["history"], next_at)
                golem_loop.advance(connection, stored, next_at)
                after_meal = golem_loop.decision_context(golem_loop.pending_request(connection))
                self.assertEqual(after_meal["maintenance_needs"]["hunger"], 35)
                self.assertNotIn("pressing_needs", after_meal)
                self.assertNotIn("hunger (stomach)", after_meal["current_cues"])
                self.assertIn("Treat low hunger as background state", after_meal["reply_guidance"]["stance"])

    def test_pressing_needs_exert_pressure_and_require_idle_accountability(self):
        start = datetime(2026, 12, 6, 17, tzinfo=timezone.utc)
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            args = Namespace(card=golem.ROOT / "Characters" / "_template.yaml", slug=None, log=None,
                             import_history=None, history_at=None, idle_seconds=60)
            with golem_loop.transaction(db) as connection:
                golem_loop.setup(connection, args, start)
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()[0])
                config["history"].update(sleep_debt=30, hunger=65)
                connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
                result = golem_loop.advance(connection, config, start + timedelta(seconds=60))
                request = golem_loop.pending_request(connection)
                # Pressure is a first-class somatic cue with escalating salience.
                self.assertEqual([item["need"] for item in request["pressing_needs"]], ["hunger", "sleep_debt"])
                self.assertTrue(all(item["cue"] for item in request["pressing_needs"]))
                self.assertTrue(request["maintenance_needs"]["suggested_evaluation"])
                self.assertEqual(request["maintenance_needs"]["pressing"], ["hunger", "sleep_debt"])
                context = golem_loop.decision_context(request)
                self.assertEqual(context["pressing_needs"][0]["need"], "hunger")
                # An idle decision can no longer ignore a pressing need silently.
                decision = {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": result["id"], "action": "Keeps working through the evening."}
                with self.assertRaisesRegex(ValueError, "need_deferral"):
                    golem_loop.resolve(connection, decision, request["tick"]["next_history"], start)
                self.assertEqual(golem_loop.pending_request(connection)["event"]["id"], result["id"])
                # She may still choose to stay up; the deferral is recorded as a decision.
                decision["need_deferral"] = [{"need": "sleep_debt", "reason": "The ferry repairs cannot wait."},
                                             {"need": "hunger", "reason": "Eating after the work is done."}]
                with self.assertRaisesRegex(ValueError, "reason"):
                    golem_loop.resolve(connection, {**decision, "need_deferral": [{"need": "sleep_debt"}]},
                                       request["tick"]["next_history"], start)
                golem_loop.resolve(connection, decision, request["tick"]["next_history"], start)
                stored = json.loads(connection.execute("SELECT data FROM runtime").fetchone()[0])
                self.assertEqual([entry["need"] for entry in stored["need_deferrals"]], ["sleep_debt", "hunger"])
                self.assertEqual(stored["need_deferrals"][0]["event_id"], result["id"])
                self.assertEqual(stored["pressing_since"], {"hunger": (start + timedelta(seconds=60)).isoformat(),
                                                           "sleep_debt": (start + timedelta(seconds=60)).isoformat()})
                # The operator, not the character, sees a need pressing too long.
                later = start + timedelta(hours=7, seconds=60)
                golem_loop.advance(connection, stored, later)
                flags = golem_loop.operator_flags(connection, now=later)
                self.assertEqual([(flag["need"], flag["hours"]) for flag in flags],
                                 [("hunger", 7.0), ("sleep_debt", 7.0)])
                self.assertEqual(golem_loop.operator_flags(connection, now=start + timedelta(hours=2)), [])
            with golem_loop.transaction(db) as connection:
                request = golem_loop.pending_request(connection)
                golem_loop.resolve(connection, {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"], "action": "Reads quietly.",
                                                "need_deferral": [{"need": item["need"], "reason": "Settles it soon."}
                                                                  for item in request["pressing_needs"]]},
                                   request["tick"]["next_history"], later)
                config = golem_loop.runtime_config(connection)
                config["history"].update(sleep_debt=0, hunger=0)
                connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
                golem_loop.advance(connection, config, later + timedelta(seconds=60))
                request = golem_loop.pending_request(connection)
                self.assertNotIn("pressing_needs", request)
                self.assertEqual(golem_loop.operator_flags(connection, now=later), [])
                golem_loop.resolve(connection, {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": request["event"]["id"], "action": "Reads quietly."},
                                   request["tick"]["next_history"], later)
                self.assertNotIn("pressing_since", golem_loop.runtime_config(connection))

    def test_signed_body_check_is_required_and_cross_checked(self):
        start = datetime(2026, 12, 6, 18, tzinfo=timezone.utc)
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            args = Namespace(card=golem.ROOT / "Characters" / "_template.yaml", slug=None, log=None,
                             import_history=None, history_at=None, idle_seconds=60)
            with golem_loop.transaction(db) as connection:
                golem_loop.setup(connection, args, start)
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()[0])
                result = golem_loop.advance(connection, config, start + timedelta(seconds=60))
                request = golem_loop.pending_request(connection)
                history = request["tick"]["next_history"]
                # Omission is not silence: a missing body_check fails loud.
                decision = {"id": result["id"], "action": "Reads quietly."}
                with self.assertRaisesRegex(ValueError, "body_check"):
                    golem_loop.resolve(connection, decision, history, start)
                for malformed in ({"ate": False}, {"ate": False, "slept": False, "sensation": "warm", "peaked": False},
                                  {"ate": "no", "slept": False, "sensation": "none", "peaked": False},
                                  {"ate": False, "slept": False, "sensation": "none", "extra": 1}):
                    with self.subTest(malformed=malformed):
                        with self.assertRaisesRegex(ValueError, "body_check"):
                            golem_loop.resolve(connection, {**decision, "body_check": malformed}, history, start)
                # The paperwork must not contradict the structured record.
                with self.assertRaisesRegex(ValueError, "contradicts the record"):
                    golem_loop.resolve(connection, {**decision,
                                                    "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                                                    "experience": {"stimulus": {"food_intake": 40}}}, history, start)
                with self.assertRaisesRegex(ValueError, "without a sleeping activity"):
                    golem_loop.resolve(connection, {**decision,
                                                    "body_check": {"ate": False, "slept": True, "sensation": "none", "peaked": False}},
                                       history, start)
                with self.assertRaisesRegex(ValueError, "without a bodily field"):
                    golem_loop.resolve(connection, {**decision,
                                                    "body_check": {"ate": False, "slept": False, "sensation": "felt", "peaked": False}},
                                       history, start)
                self.assertEqual(golem_loop.pending_request(connection)["event"]["id"], result["id"])
                # An all-negative assertion resolves and is counted in the assertion metrics.
                resolved = golem_loop.resolve(connection, {**decision, "body_check": {
                    "ate": False, "slept": False, "sensation": "none", "peaked": False}}, history, start)
                stats = resolved["body_check_stats"]
                self.assertEqual((stats["turns"], stats["all_quiet"]), (1, 1))
                stored = golem_loop.runtime_config(connection)
                self.assertEqual(stored["body_check_stats"], stats)
                # A felt sensation with a bodily field is consistent paperwork.
                golem_loop.advance(connection, stored, start + timedelta(seconds=120))
                request = golem_loop.pending_request(connection)
                resolved = golem_loop.resolve(connection, {
                    "id": request["event"]["id"], "action": "Holds the warm cup.",
                    "body_check": {"ate": False, "slept": False, "sensation": "felt", "peaked": False},
                    "experience": {"stimulus": {"physical_pleasure": 30}}},
                    request["tick"]["next_history"], start)
                self.assertEqual((resolved["body_check_stats"]["felt"], resolved["body_check_stats"]["turns"]), (1, 2))

    def test_prepared_request_teaches_the_required_body_check(self):
        # Enforcement shipped in resolve must also ride in the prepared
        # request the decider reads: scene turns in the stance guidance,
        # non-incoming turns in the goal guidance.
        start = datetime(2026, 12, 6, 19, tzinfo=timezone.utc)
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            args = Namespace(card=golem.ROOT / "Characters" / "_template.yaml", slug=None, log=None,
                             import_history=None, history_at=None, idle_seconds=60)
            with golem_loop.transaction(db) as connection:
                golem_loop.setup(connection, args, start)
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                turn_at = start + timedelta(seconds=60)
                golem_loop.enqueue(connection, {"id": "hello", "kind": "incoming",
                                                "at": turn_at.isoformat()}, config["history"], turn_at)
                golem_loop.advance(connection, config, turn_at)
                scene = golem_loop.pending_request(connection)
                self.assertIn("Every decision must include body_check", scene["reply_guidance"]["stance"])
                self.assertIn('"sensation": "none" or "felt"', scene["reply_guidance"]["stance"])
                golem_loop.resolve(connection, {"id": "hello",
                                                "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}},
                                   scene["tick"]["next_history"], turn_at)
            with golem_loop.transaction(db) as connection:
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                golem_loop.advance(connection, config, start + timedelta(seconds=120))
                idle = golem_loop.pending_request(connection)
                self.assertEqual(idle["event"]["kind"], "idle")
                self.assertIn("Every decision must include body_check", idle["goal_guidance"])
                self.assertIn("Resolve rejects a decision without it", idle["goal_guidance"])

    def test_graded_cues_and_body_echo_build_across_a_scene(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            start = datetime.now(timezone.utc) - timedelta(seconds=30)
            golem_loop.initialize_character(db, golem.ROOT / "Characters/_template.yaml",
                                             history_at=start.isoformat())

            def turn(event_id, at, stimulus=None, decision=None, check=None):
                with golem_loop.transaction(db) as connection:
                    config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                    event = {"id": event_id, "kind": "incoming", "at": at.isoformat()}
                    if stimulus:
                        event["stimulus"] = stimulus
                    golem_loop.enqueue(connection, event, config["history"], at)
                    golem_loop.advance(connection, config, at)
                    request = golem_loop.pending_request(connection)
                    if check:
                        check(request)
                    if decision:
                        golem_loop.resolve(connection, {**decision, "id": event_id},
                                           request["tick"]["next_history"], at)
                    return request

            # A faint state reads as a background hum, not silence.
            turn("warm", start, {"physical_pleasure": 8},
                 decision={"body_check": {"ate": False, "slept": False, "sensation": "felt", "peaked": False},
                           "experience": {"stimulus": {"physical_pleasure": 20,
                                                        "somatic_map": {"palm": {"warmth": 30}}}}},
                 check=lambda request: self.assertIn("faint bodily comfort", request["expression_guidance"]))

            # The body echo carries her own last self-reported sensations.
            def check_echo(request):
                echo = request["body_echo"]
                self.assertEqual(len(echo), 1)
                self.assertEqual((echo[0]["field"], echo[0]["value"], echo[0]["band"]),
                                 ("physical_pleasure", 20, "present"))
                self.assertLessEqual(echo[0]["seconds_ago"], 60)

            turn("next", start + timedelta(seconds=30),
                 decision={"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}},
                 check=check_echo)

            # A quiet decision adds nothing to the echo: it still holds only
            # her own self-reported sensation, never a host-authored stimulus.
            turn("quiet", start + timedelta(minutes=3),
                 decision={"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}})
            def check_still_hers(request):
                echo = golem_loop.decision_context(request)["body_echo"]
                self.assertEqual([(e["what_you_felt"], e["value"], e["how_strong"]) for e in echo],
                                 [("bodily pleasure", 20, "present")])
            turn("later", start + timedelta(minutes=4), {"physical_pleasure": 40},
                 check=check_still_hers)

    def test_repeated_action_pattern_is_reported_without_rewriting_decisions(self):
        events = [
            {"decision": {"action": "Keeps arranging the papers."}},
            {"decision": {"action": "Keeps arranging the papers!"}},
        ]
        pattern = golem_loop.repeated_action_pattern(events)
        self.assertTrue(pattern["repeated"])
        self.assertEqual(pattern["consecutive_count"], 2)
        self.assertEqual(pattern["action"], "keeps arranging the papers")

    def test_idle_notebook_variations_are_one_repeated_activity(self):
        events = [{"event": {"kind": "idle"}, "decision": {"action": action}} for action in (
            "She closes the notebook and stretches.",
            "She opens the notebook again and picks up her pen.",
            "She crosses out a line in the notebook and writes in the margin.",
        )]
        pattern = golem_loop.repeated_action_pattern(events)
        self.assertEqual(pattern, {"repeated": True, "consecutive_count": 3,
                                   "action": "the notebook again in her own time"})
        events.append({"event": {"kind": "idle"}, "decision": {"action": "She walks to the ferry."}})
        self.assertFalse(golem_loop.repeated_action_pattern(events)["repeated"])

    def test_duration_activity_recovers_after_restart_and_completes_once(self):
        start = datetime(2026, 11, 19, 17, tzinfo=timezone.utc)
        with TemporaryDirectory() as directory:
            db = Path(directory) / "persistent" / "character.sqlite3"
            db.parent.mkdir()
            args = Namespace(card=golem.ROOT / "Characters" / "_template.yaml", slug=None, log=None,
                             import_history=None, history_at=None, idle_seconds=3600)
            with golem_loop.transaction(db) as connection:
                golem_loop.setup(connection, args, start)
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                golem_loop.enqueue(connection, {"id": "sleep-start", "kind": "world"},
                                   config["history"], start)
                golem_loop.advance(connection, config, start)
                request = golem_loop.pending_request(connection)
                golem_loop.resolve(connection, {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, 
                    "id": "sleep-start", "action": "Chooses to sleep.",
                    "activity": {"op": "start", "id": "overnight", "kind": "sleep",
                                 "state": "sleeping", "duration_seconds": 8 * 3600},
                }, request["tick"]["next_history"], start)
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                self.assertEqual(config["history"]["activity"], "sleeping")
                activity_row = connection.execute(
                    "SELECT status,duration_seconds FROM activities WHERE id='overnight'").fetchone()
                self.assertEqual((activity_row["status"], activity_row["duration_seconds"]),
                                 ("active", 8 * 3600))

            # Reopen the persistent database as a replacement VM would.
            due = start + timedelta(hours=8)
            with golem_loop.transaction(db) as connection:
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                result = golem_loop.advance(connection, config, due)
                self.assertEqual(result["status"], "pending")
                request = golem_loop.pending_request(connection)
                self.assertEqual(request["activity"]["status"], "due")
                self.assertEqual(request["tick"]["next_history"]["sleep_debt"], 0)
                completion = {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": result["id"], "activity": {"op": "complete", "id": "overnight"}}
                first = golem_loop.resolve(connection, completion, request["tick"]["next_history"], due)
                again = golem_loop.resolve(connection, completion, request["tick"]["next_history"], due)
                self.assertTrue(first["resolved"])
                self.assertFalse(again["resolved"])
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                self.assertEqual(config["history"]["activity"], "awake")
                row = connection.execute("SELECT status,start_event_id,end_event_id FROM activities WHERE id='overnight'").fetchone()
                self.assertEqual((row["status"], row["start_event_id"], row["end_event_id"]),
                                 ("completed", "sleep-start", result["id"]))

            with golem_loop.transaction(db) as connection:
                config = golem_loop.runtime_config(connection)
                history = config["history"]
                self.assertEqual(history["last_wake_at"], due.isoformat())
                self.assertEqual(history["last_wake_event_id"], result["id"])
                self.assertEqual(history["hours_since_wake"], 0)
                later = due + timedelta(hours=25)
                golem_loop.advance(connection, config, later)
                needs = golem_loop.pending_request(connection)["maintenance_needs"]
                self.assertEqual(needs["last_wake_event_id"], result["id"])
                self.assertEqual(needs["hours_since_wake"], 25)

    def test_interrupted_activity_can_resume_after_restart(self):
        start = datetime(2026, 11, 19, 17, tzinfo=timezone.utc)
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            args = Namespace(card=golem.ROOT / "Characters" / "_template.yaml", slug=None, log=None,
                             import_history=None, history_at=None, idle_seconds=3600)
            with golem_loop.transaction(db) as connection:
                golem_loop.setup(connection, args, start)
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                golem_loop.enqueue(connection, {"id": "rest-start", "kind": "world"}, config["history"], start)
                golem_loop.advance(connection, config, start)
                request = golem_loop.pending_request(connection)
                golem_loop.resolve(connection, {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "rest-start", "activity": {
                    "op": "start", "id": "break", "kind": "rest", "state": "resting",
                    "duration_seconds": 3600}}, request["tick"]["next_history"], start)
                interrupt_at = start + timedelta(minutes=20)
                golem_loop.enqueue(connection, {"id": "interruption", "kind": "incoming",
                                                "at": interrupt_at.isoformat(), "context": "A call arrives."},
                                   json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])["history"],
                                   interrupt_at)
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                result = golem_loop.advance(connection, config, interrupt_at)
                request = golem_loop.pending_request(connection)
                golem_loop.resolve(connection, {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": result["id"], "activity": {
                    "op": "interrupt", "id": "break", "state": "awake"}},
                    request["tick"]["next_history"], interrupt_at)
                row = connection.execute("SELECT status FROM activities WHERE id='break'").fetchone()
                self.assertEqual(row[0], "interrupted")
                due_status = connection.execute("SELECT status FROM events WHERE id='activity:break:due:1'").fetchone()[0]
                self.assertEqual(due_status, "cancelled")

            resume_at = start + timedelta(minutes=25)
            with golem_loop.transaction(db) as connection:
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                golem_loop.enqueue(connection, {"id": "resume-break", "kind": "world",
                                                "at": resume_at.isoformat()}, config["history"], resume_at)
                result = golem_loop.advance(connection, config, resume_at)
                request = golem_loop.pending_request(connection)
                golem_loop.resolve(connection, {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": result["id"], "activity": {
                    "op": "resume", "id": "break", "duration_seconds": 900}},
                    request["tick"]["next_history"], resume_at)
                row = connection.execute("SELECT status,revision FROM activities WHERE id='break'").fetchone()
                self.assertEqual((row["status"], row["revision"]), ("active", 2))

    def test_completed_meal_effect_is_applied_once_and_old_database_migrates(self):
        start = datetime(2026, 11, 19, 17, tzinfo=timezone.utc)
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            args = Namespace(card=golem.ROOT / "Characters" / "_template.yaml", slug=None, log=None,
                             import_history=None, history_at=None, idle_seconds=3600)
            with golem_loop.transaction(db) as connection:
                golem_loop.setup(connection, args, start)
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                config["history"]["hunger"] = 50
                connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
                golem_loop.enqueue(connection, {"id": "meal-start", "kind": "world"}, config["history"], start)
                golem_loop.advance(connection, config, start)
                request = golem_loop.pending_request(connection)
                golem_loop.resolve(connection, {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "meal-start", "activity": {
                    "op": "start", "id": "meal-1", "kind": "meal", "state": "awake",
                    "duration_seconds": 1800, "data": {"effects": {"food_intake": 30}}}},
                    request["tick"]["next_history"], start)
                stored = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                self.assertEqual(stored["history"]["hunger"], 50)
                resting_dopamine = stored["history"]["hormones"]["dopamine"]
                due = start + timedelta(minutes=30)
                config = stored
                event = golem_loop.advance(connection, config, due)
                request = golem_loop.pending_request(connection)
                decision = {"id": event["id"], "activity": {"op": "complete", "id": "meal-1"}}
                self.assertEqual(request["tick"]["next_history"]["hormones"]["dopamine"], resting_dopamine)
                self.assertIn("applies the stored food intake", golem_loop.decision_context(request)["goal_guidance"])
                result = golem_loop.resolve(connection, decision, request["tick"]["next_history"], due)
                self.assertEqual(result["body_check_stats"]["ate"], 1)
                after = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                value = after["history"]["hunger"]
                self.assertAlmostEqual(value, 50 + 4 * 0.5 - 30)
                dopamine = after["history"]["hormones"]["dopamine"]
                self.assertGreater(dopamine, request["tick"]["next_history"]["hormones"]["dopamine"])
                golem_loop.resolve(connection, decision, request["tick"]["next_history"], due)
                repeated = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                self.assertEqual(repeated["history"]["hunger"], value)
                self.assertEqual(repeated["history"]["hormones"]["dopamine"], dopamine)

            # An old runtime can acquire the activity table without resetting state.
            with golem_loop.transaction(db) as connection:
                connection.execute("DROP TABLE activities")
            result = golem_loop.execute(db, Namespace(command="status"))
            self.assertEqual(result["history"]["hunger"], value)
            with golem_loop.transaction(db) as connection:
                self.assertIsNotNone(connection.execute(
                    "SELECT 1 FROM sqlite_master WHERE type='table' AND name='activities'").fetchone())

    def test_host_retry_and_independent_benefit_and_cost(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            golem_loop.initialize_character(db, golem.ROOT / "Characters/_template.yaml")
            event = {"id": "attempt", "kind": "world", "topic": "performing",
                     "expectation": {"benefit": 40, "cost": 30},
                     "stimulus": {"food_intake": 10, "appraisal": {"unease": 40}}}

            def fail(request):
                raise RuntimeError("host unavailable")

            with self.assertRaisesRegex(RuntimeError, "host unavailable"):
                golem_loop.wake_character(db, fail, event=event)
            with golem_loop.transaction(db) as connection:
                original = golem_loop.pending_request(connection)

            def decide(request):
                self.assertEqual(request, golem_loop.decision_context(original))
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "attempt", "experience": {"benefit": 75, "cost": 60,
                        "appraisal": {"interest": 80, "unease": 70}},
                        "plans": [{"id": "retry", "topic": "performing", "at": request["at"]}]}

            requests = []

            def host(request):
                requests.append(request)
                if request["event"]["id"] == "attempt":
                    return decide(request)
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "retry"}

            golem_loop.wake_character(db, host, event=event)
            self.assertEqual([r["event"]["id"] for r in requests], ["attempt", "retry"])
            estimates = requests[1]["expectations"]["performing"]
            self.assertEqual(estimates, {"benefit": 48.75, "cost": 37.5})
            self.assertEqual(requests[1]["recent"][-1]["forecast"], event["expectation"])
            with golem_loop.transaction(db) as connection:
                assessment = golem_loop.recent_events(connection)[0]["assessment"]
                self.assertGreater(assessment["after"]["stress"], assessment["before"]["stress"])
                self.assertEqual(assessment["before"]["stress"],
                                 original["tick"]["psychosomatic_snapshot"]["autonomic_state"]["stress"])
                config = golem_loop.runtime_config(connection)
                self.assertEqual(config["expectations"]["performing"], estimates)
                self.assertEqual(config["history"]["event_sequence"], 2)

    def test_strong_reaction_to_low_stakes_outcome(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            golem_loop.initialize_character(db, golem.ROOT / "Characters/_template.yaml")
            for turn, observed in enumerate([{"benefit": 5, "cost": 2}, {"benefit": 1, "cost": 0}]):
                event = {"id": str(turn), "topic": "rehearsal", "kind": "world"}
                golem_loop.wake_character(db, lambda request: {
                    "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                    "id": request["event"]["id"],
                    "experience": {**observed, "appraisal": {"interest": 80, "unease": 80}},
                }, event=event)
            with golem_loop.transaction(db) as connection:
                first, second = [row["assessment"] for row in golem_loop.recent_events(connection)]
            self.assertGreater(first["after"]["stress"], first["before"]["stress"])
            self.assertEqual(first["next_expectation"], {"benefit": 5, "cost": 2})
            self.assertEqual(second["next_expectation"], {"benefit": 4, "cost": 1.5})

    def test_overlapping_host_wakes_deliver_once(self):
        from concurrent.futures import ThreadPoolExecutor
        from threading import Event

        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            golem_loop.initialize_character(db, golem.ROOT / "Characters/_template.yaml")
            entered, release = Event(), Event()
            deliveries = []

            def host(request):
                event_id = request["event"]["id"]
                deliveries.append(event_id)
                if event_id == "first":
                    entered.set()
                    self.assertTrue(release.wait(5))
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": event_id}

            with ThreadPoolExecutor(max_workers=2) as pool:
                def wake(event_id):
                    return golem_loop.wake_character(db, host, event={"id": event_id, "kind": "incoming"})
                first = pool.submit(wake, "first")
                self.assertTrue(entered.wait(5))
                second = pool.submit(wake, "second")
                release.set()
                first.result(timeout=5)
                second.result(timeout=5)
            self.assertEqual(deliveries, ["first", "second"])

    def test_decline_and_revise_card_echo_without_replaying_tick(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            card_path = Path(directory) / "card.yaml"
            card_path.write_text(
                "name: Rowan\nvoice:\n  baseline: Counts the minutes until the last train leaves town.\n"
                "  signature_tics: ['Put a pin in it until the next train.']\n"
            )
            golem_loop.initialize_character(db, card_path)
            event = {"id": "favor", "kind": "incoming", "stimulus": {
                "conversation": {"open_topic": "trains", "willing_to_help": False},
                "appraisal": {"interest": 90},
            }}
            with self.assertRaisesRegex(ValueError, "voice.baseline"):
                golem_loop.wake_character(db, lambda req: {
                    "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                    "id": "favor", "reply": "Counts the minutes until THE LAST TRAIN leaves town!",
                }, event=event)
            with golem_loop.transaction(db) as connection:
                request = golem_loop.pending_request(connection)
                self.assertEqual(request["tick"]["conversation_intent"]["intent"], "decline")
                self.assertEqual(request["tick"]["golem_meta"]["pressure_tier"], "Low")

            outcome = golem_loop.wake_character(db, lambda req: {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "favor", "reply": "Ask me tomorrow."})
            self.assertEqual(outcome["events"][0]["reply"], "Ask me tomorrow.")
            with golem_loop.transaction(db) as connection:
                self.assertEqual(golem_loop.runtime_config(connection)["history"]["event_sequence"], 1)
                self.assertEqual(golem_loop.recent_events(connection, 1)[0]["decision"]["reply"],
                                 "Ask me tomorrow.")
            self.assertIsNone(golem_loop.copied_card_field(
                golem.load_character(card_path, None), "Put a pin in it until the next train."))

    def test_consistency_guard_pushes_back_on_out_of_character_replies(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            card_path = Path(directory) / "card.yaml"
            card_path.write_text("name: Rowan\nage: 30\n")
            golem_loop.initialize_character(db, card_path)
            threat = {"id": "menace", "kind": "incoming", "stimulus": {"threat_level": 90}}
            with self.assertRaisesRegex(ValueError, "reactive_anti_concession"):
                golem_loop.wake_character(db, lambda req: {
                    "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                    "id": "menace", "reply": "You're right, I was wrong. Fair enough.",
                }, event=threat)
            with golem_loop.transaction(db) as connection:
                self.assertIsNotNone(golem_loop.pending_request(connection))
            outcome = golem_loop.wake_character(db, lambda req: {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "menace", "reply": "I never said you're right. Leave me alone."})
            self.assertEqual(outcome["events"][0]["reply"], "I never said you're right. Leave me alone.")

    def test_consistency_guard_allows_privacy_and_rejects_system_jargon(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            card_path = Path(directory) / "card.yaml"
            card_path.write_text("name: Rowan\nage: 30\n")
            golem_loop.initialize_character(db, card_path)
            loss = {"id": "bereavement", "kind": "incoming", "stimulus": {"appraisal": {"loss": 90}}}
            with self.assertRaisesRegex(ValueError, "off_page_matrix"):
                golem_loop.wake_character(db, lambda req: {
                    "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                    "id": "bereavement", "reply": "My polyvagal mode is sympathetic_mobilized.",
                }, event=loss)
            reply = "I'm overjoyed for you. Tell me how it happened."
            outcome = golem_loop.wake_character(db, lambda req: {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "bereavement", "reply": reply})
            self.assertEqual(outcome["events"][0]["reply"], reply)

    def test_consistency_guard_accepts_in_character_reply(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "character.sqlite3"
            card_path = Path(directory) / "card.yaml"
            card_path.write_text("name: Rowan\nage: 30\n")
            now = datetime.now(timezone.utc) - timedelta(minutes=1)
            golem_loop.initialize_character(db, card_path, history_at=now.isoformat())
            event = {"id": "chat", "kind": "incoming", "at": now.isoformat(),
                     "stimulus": {"appraisal": {"interest": 60}}}
            outcome = golem_loop.wake_character(db, lambda req: {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": req["event"]["id"], "reply": "Tell me more."},
                                               event=event)
            self.assertEqual(outcome["events"][0]["reply"], "Tell me more.")
            with golem_loop.transaction(db) as connection:
                row = connection.execute("SELECT request FROM events WHERE id='chat'").fetchone()
            import json as _json
            self.assertIsNone(golem_loop.character_consistency_violation(_json.loads(row["request"]), "Tell me more."))

    def test_boundary_end_and_repeat_deletion_are_distinct(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            card, log, db = root / "character.yaml", root / "log.yaml", root / "runtime.sqlite3"
            card.write_text("name: Rowan")
            log.write_text("memories: {}")
            neighbor = root / "other.yaml"
            neighbor.write_text("name: Another")
            golem_loop.initialize_character(db, card, log=log, owned_files=[card, log])

            def send(actor, message, screen):
                return golem_loop.wake_character(
                    db, lambda _: self.fail("Unexpected character tick"),
                    event={"kind": "incoming", "id": message}, actor_id=actor, screen_abuse=screen)

            def boundary(event, context):
                self.assertIsNone(context["previous_boundary"])
                return {"action": "set_boundary", "reply": "Leave that subject alone."}

            self.assertEqual(send("a", "1", boundary)["status"], "boundary")
            self.assertEqual(send("a", "1", boundary)["status"], "boundary")
            allowed = golem_loop.wake_character(db, lambda req: {
                "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                "id": req["event"]["id"], "learning": {"topic": "music", "observation": "a private lesson"},
                "activity": {"op": "start", "id": "practice", "kind": "practice",
                             "state": "awake", "duration_seconds": 3600},
            }, event={"kind": "incoming", "id": "normal"}, actor_id="a", screen_abuse=lambda *_: None)
            self.assertTrue(allowed["events"][0]["resolved"])
            with golem_loop.transaction(db) as connection:
                self.assertEqual(golem_loop.compact_event_requests(connection, apply=True)["eligible"], 1)

            def end(event, context):
                self.assertEqual(context["previous_boundary"]["reply"], "Leave that subject alone.")
                return {"action": "end_session"}

            self.assertEqual(send("a", "2", end)["status"], "ended")
            self.assertEqual(golem_loop.wake_character(db, self.fail)["status"], "ended")
            self.assertEqual(send("a", "2", end)["status"], "ended")
            self.assertEqual(send("b", "3", lambda *_: {"action": "end_session"})["status"], "ended")
            self.assertTrue(card.exists() and log.exists())
            self.assertEqual(send("a", "4", end)["status"], "deleted")
            self.assertFalse(card.exists() or log.exists())
            self.assertTrue(neighbor.is_file())
            self.assertEqual(golem_loop.wake_character(db, self.fail)["status"], "deleted")
            with golem_loop.transaction(db) as connection:
                self.assertEqual(golem_loop.runtime_config(connection), {"lifecycle": "deleted"})
                for table in ("events", "observations", "activities", "request_archive"):
                    self.assertEqual(connection.execute(f"SELECT count(*) FROM {table}").fetchone()[0], 0)
                # Old versions could already have marked an installation deleted.
                # FK pragma cannot change inside a transaction; use a separate connection.
            with sqlite3.connect(db) as fk_off:
                fk_off.execute("PRAGMA foreign_keys=OFF")
                fk_off.execute("INSERT INTO request_archive VALUES ('old-private', X'00')")
            self.assertEqual(golem_loop.wake_character(db, self.fail)["status"], "deleted")
            with golem_loop.transaction(db) as connection:
                self.assertEqual(connection.execute("SELECT count(*) FROM request_archive").fetchone()[0], 0)

    def test_repeated_reports_cannot_delete_unregistered_files(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            card = root / "character.yaml"
            card.write_text("name: Rowan")
            db = root / "runtime.sqlite3"
            golem_loop.initialize_character(db, card)
            for incident in ("first", "second"):
                self.assertEqual(golem_loop.report_abuse(db, actor_id="a", event_id=incident)["status"], "ended")
            self.assertTrue(card.is_file())

    def test_interrupted_deletion_resumes_on_next_wake(self):
        from unittest.mock import patch

        with TemporaryDirectory() as directory:
            root = Path(directory)
            card, log, db = root / "a.yaml", root / "b.yaml", root / "runtime.sqlite3"
            card.write_text("name: Rowan")
            log.write_text("memories: {}")
            golem_loop.initialize_character(db, card, log=log, owned_files=[card, log])
            golem_loop.report_abuse(db, actor_id="a", event_id="first")
            unlink = Path.unlink

            def fail_second(path, **kwargs):
                if path == log:
                    raise OSError("Interrupted")
                return unlink(path, **kwargs)

            with patch.object(Path, "unlink", fail_second), self.assertRaises(OSError):
                golem_loop.report_abuse(db, actor_id="a", event_id="second")
            with golem_loop.transaction(db) as connection:
                self.assertEqual(golem_loop.runtime_config(connection)["lifecycle"], "deleting")
            self.assertTrue(log.exists())
            self.assertEqual(golem_loop.wake_character(db, self.fail)["status"], "deleted")
            self.assertFalse(card.exists() or log.exists())

    def test_two_hour_memory_window_enforcement_rules_and_cue_recall(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            card = root / "character.yaml"
            log = root / "character_log.yaml"
            db = root / "runtime.sqlite3"
            card.write_text(
                "name: Rowan\n"
                "character_id: rowan\n"
                "voice:\n"
                "  baseline: Direct and dry\n"
                "  hard_bans:\n"
                "    - Therapy jargon\n"
            )
            log.write_text(
                "schema_version: 2\n"
                "revision: 1\n"
                "memories:\n"
                "  detailed:\n"
                "    - id: mem_harbor\n"
                "      summary: Met at the old harbor pier.\n"
                "      reason: Anchors trust.\n"
                "      cues: [harbor, pier]\n"
                "    - id: mem_violin\n"
                "      summary: Broke a violin string before opening night.\n"
                "      reason: Sore spot.\n"
                "      cues: [violin]\n"
            )
            start = datetime(2026, 11, 21, 10, 0, tzinfo=timezone.utc)
            golem_loop.initialize_character(db, card, log=log, history_at=start.isoformat())

            seen_requests = []

            def decide(req):
                with golem_loop.transaction(db) as conn:
                    seen_requests.append(golem_loop.pending_request(conn))
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": req["event"]["id"], "action": "Responds.", "reply": "Noted."}

            golem_loop.wake_character(
                db, decide,

                event={"id": "e1", "kind": "incoming", "at": (start + timedelta(minutes=10)).isoformat(), "text": "Hello"})
            golem_loop.wake_character(
                db, decide,

                event={"id": "e2", "kind": "incoming", "at": (start + timedelta(hours=1)).isoformat(), "text": "Still here"})
            golem_loop.wake_character(
                db, decide,

                event={
                    "id": "e3", "kind": "incoming",
                    "at": (start + timedelta(hours=2, minutes=30)).isoformat(),
                    "text": "Remember the harbor?",
                })

            latest = seen_requests[-1]
            self.assertEqual(latest["active_memory_window_seconds"], 7200)
            recent_ids = [entry["id"] for entry in latest["recent"]]
            self.assertEqual(recent_ids, ["e2"])
            recalled_ids = [m["id"] for m in latest.get("recalled_memories", [])]
            self.assertEqual(recalled_ids, ["mem_harbor"])
            rules = latest["behavior_guidance"]["enforcement_rules"]
            self.assertIn("identity_lock", rules)
            self.assertIn("hard_bans", rules)
            self.assertIn("anti_echo_and_presence", rules)
            self.assertIn("memory_and_state_boundaries", rules)
            self.assertIn("pre_output_check", rules)

    def test_episodic_recall_recovers_multi_day_events_on_cue_without_bloating_recent(self):
        with TemporaryDirectory() as tmp:
            db = Path(tmp) / "loop.sqlite3"
            card = Path(tmp) / "card.yaml"
            card.write_text(
                "name: Talia\ncall_name: Talia\ncharacter_id: talia\nage: 29\n"
                "default_somatic_alignment: {focus: 'Realm I'}\n"
                "cognitive_bias: {name: 'Debt Ledger'}\n"
                "cognitive_gift: {name: 'Sacred Stewardship'}\n",
                encoding="utf-8")
            start = datetime(2026, 11, 20, 9, 0, tzinfo=timezone.utc)
            golem_loop.initialize_character(db, card, history_at=start.isoformat())

            seen = []

            def decide(req):
                seen.append(req)
                eid = req["event"]["id"]
                if eid == "day1":
                    return {
                        "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                        "id": eid,
                        "reply": "I tightened the bicycle brake cable on Elm Street.",
                        "outcome": "A test ride confirmed the repair. The weather turned cloudy.",
                    }
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": eid, "reply": "Okay."}

            golem_loop.wake_character(
                db, decide,
                event={"id": "day1", "kind": "incoming", "at": (start + timedelta(minutes=10)).isoformat(),
                       "relationship_target": "alex", "text": "Did you fix the bicycle brake on Elm Street?"})
            # Next day, unrelated greeting: recent is empty and no unrelated episode is pulled in.
            golem_loop.wake_character(
                db, decide,
                event={"id": "day2", "kind": "incoming", "at": (start + timedelta(days=1)).isoformat(),
                       "relationship_target": "alex", "text": "Good morning!"})
            self.assertEqual(seen[-1]["recent"], [])
            self.assertNotIn("recalled_memories", seen[-1])

            # Almost two weeks later, the cue recalls the episode and its outcome.
            golem_loop.wake_character(
                db, decide,
                event={"id": "day14", "kind": "incoming", "at": (start + timedelta(days=13)).isoformat(),
                       "relationship_target": "alex", "text": "How is the bicycle brake holding up?"})
            self.assertEqual(seen[-1]["recent"], [])
            recalled = seen[-1].get("recalled_memories", [])
            repair, = (m for m in recalled if m["id"] == "episode:day1")
            self.assertIn("approximate recollection", repair["how_it_comes_back"])
            self.assertIn("A test ride confirmed the repair.", repair["summary"])
            self.assertNotIn("cloudy", repair["summary"])

    def test_no_recall_query_without_cues(self):
        with sqlite3.connect(":memory:") as connection:
            connection.row_factory = sqlite3.Row
            connection.execute("CREATE TABLE memories (id, kind, summary, cues, created_at)")
            connection.execute("""INSERT INTO memories VALUES ('m','detailed','A rainy day','["rain"]',0)""")
            statements = []
            connection.set_trace_callback(statements.append)
            self.assertEqual(golem_loop.recall_stored_memories(connection, {"kind": "idle"}), [])
            self.assertEqual(statements, [])
            event = {"stimulus": {"memory_cues": ["RAIN"]}}
            self.assertEqual(golem_loop.recall_stored_memories(connection, event)[0]["id"], "m")

    def test_invalid_rendering_rolls_back_feeling_but_valid_speech_keeps_it_private(self):
        with TemporaryDirectory() as directory:
            card, db = (Path(directory) / name for name in ("card.yaml", "db.sqlite3"))
            card.write_text("name: Rowan\n")
            golem_loop.initialize_character(db, card)
            event = {"id": "news", "kind": "incoming"}
            decision = {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "news", "reply": "My polyvagal mode changed.",
                        "experience": {"stimulus": {"emotions": {"sadness": 90}}}}
            with self.assertRaisesRegex(ValueError, "off_page_matrix"):
                golem_loop.wake_character(db, lambda _: decision, event=event)
            with golem_loop.transaction(db) as connection:
                self.assertEqual(golem_loop.pending_request(connection)["event"]["id"], "news")
                self.assertNotIn("sadness", golem_loop.runtime_config(connection)["history"]["felt_emotions"])
            decision["reply"] = "I'm overjoyed for you."
            result = golem_loop.wake_character(db, lambda _: decision, event=event)["events"][0]
            self.assertEqual(result["body_response"]["after"]["emotions"]["sadness"], 90)

    def test_sqlite_memory_ids_preserve_original_entries(self):
        with TemporaryDirectory() as directory:
            card, db = (Path(directory) / name for name in ("card.yaml", "db.sqlite3"))
            card.write_text("name: Rowan\n")
            golem_loop.initialize_character(db, card)
            memory = {"id": "walk", "summary": "Walked in the rain", "cues": ["rain"]}

            def save(event_id, entry):
                event = {"id": event_id, "kind": "world"}
                return golem_loop.wake_character(db, lambda _: {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": event_id, "remember": entry}, event=event)

            save("first", memory)
            save("repeat", memory)
            with self.assertRaisesRegex(ValueError, "Memory ID already exists"):
                save("conflict", {**memory, "summary": "Stayed inside"})
            with golem_loop.transaction(db) as connection:
                rows = connection.execute("SELECT summary, event_id FROM memories").fetchall()
                self.assertEqual([tuple(row) for row in rows], [("Walked in the rain", "first")])

    def test_memory_batch_rollback_and_post_commit_mirror_recovery(self):
        with TemporaryDirectory() as directory:
            card, log, db = (Path(directory) / name for name in ("card.yaml", "log.yaml", "db.sqlite3"))
            card.write_text("name: Rowan\n")
            original = "revision: 0\n"
            log.write_text(original)
            golem_loop.initialize_character(db, card, log=log)
            event = {"kind": "incoming", "id": "rain"}
            memory = {"id": "walk", "summary": "Walked in the rain", "cues": ["rain"]}
            other = {**memory, "summary": "Stayed inside"}
            def save(entries):
                return golem_loop.wake_character(db, lambda _: {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "rain", "remember": entries}, event=event)
            def durable():
                with sqlite3.connect(db) as connection:
                    row = connection.execute("SELECT data FROM durable_state WHERE id=1").fetchone()
                return json.loads(row[0]) if row else None

            with self.assertRaisesRegex(ValueError, "Memory ID already exists"):
                save([memory, other])
            self.assertEqual(durable()["revision"], 0)
            with sqlite3.connect(db) as connection:
                self.assertEqual(connection.execute("SELECT count(*) FROM memories").fetchone()[0], 0)
                connection.execute("""CREATE TRIGGER reject_resolution BEFORE UPDATE OF status ON events
                    WHEN NEW.status='resolved' BEGIN SELECT RAISE(ABORT, 'injected failure'); END""")
            with self.assertRaisesRegex(sqlite3.IntegrityError, "injected failure"):
                save([memory])
            self.assertEqual(durable()["revision"], 0)
            with sqlite3.connect(db) as connection:
                self.assertEqual(connection.execute("SELECT count(*) FROM memory_log_queue").fetchone()[0], 0)
                connection.execute("DROP TRIGGER reject_resolution")

            with patch.object(golem_loop, "mirror_memories_durable", side_effect=OSError("mirror unavailable")):
                with self.assertRaisesRegex(OSError, "mirror unavailable"):
                    save([memory])
            self.assertEqual(durable()["revision"], 0)
            with sqlite3.connect(db) as connection:
                self.assertEqual(connection.execute("SELECT status FROM events").fetchone()[0], "resolved")
                self.assertEqual(connection.execute("SELECT id FROM memories").fetchone()[0], "walk")
            for _ in range(2):
                golem_loop.wake_character(db, self.fail, event=event)
            self.assertEqual(json.dumps(durable()["memories"]).count("Walked in the rain"), 1)
            with sqlite3.connect(db) as connection:
                self.assertEqual(connection.execute("SELECT count(*) FROM memory_log_queue").fetchone()[0], 0)

    def test_in_turn_remember_persists_to_sqlite_and_log_and_recalls_later(self):
        with TemporaryDirectory() as tmp:
            db = Path(tmp) / "loop.sqlite3"
            card = Path(tmp) / "card.yaml"
            log = Path(tmp) / "log.yaml"
            card.write_text(
                "name: Talia\ncall_name: Talia\ncharacter_id: talia\nage: 29\n"
                "default_somatic_alignment: {focus: 'Realm I'}\n",
                encoding="utf-8")
            log.write_text("character_id: talia\n", encoding="utf-8")
            start = datetime(2026, 11, 20, 9, 0, tzinfo=timezone.utc)
            golem_loop.initialize_character(db, card, log=log, history_at=start.isoformat())

            seen = []

            def decide(req):
                seen.append(req)
                eid = req["event"]["id"]
                if eid == "t1":
                    return {
                        "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, 
                        "id": eid,
                        "reply": "Noted, dark roast it is.",
                        "remember": {
                            "id": "mem_elena_coffee",
                            "summary": "Elena prefers dark roast espresso.",
                            "cues": ["coffee", "espresso", "elena"],
                        },
                    }
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": eid, "reply": "Sure."}

            out = golem_loop.wake_character(
                db, decide,
                event={"id": "t1", "kind": "incoming", "at": (start + timedelta(minutes=5)).isoformat(),
                       "text": "I like dark roast espresso."})
            self.assertEqual(out["events"][0]["remembered"], ["mem_elena_coffee"])
            with sqlite3.connect(db) as connection:
                durable = json.loads(connection.execute("SELECT data FROM durable_state WHERE id=1").fetchone()[0])
            self.assertIn("mem_elena_coffee", json.dumps(durable["memories"]))

            # Two days later, asking about coffee recalls the durable memory.
            golem_loop.wake_character(
                db, decide,
                event={"id": "t2", "kind": "incoming", "at": (start + timedelta(days=2)).isoformat(),
                       "text": "Should I grab coffee?"})
            recalled_ids = [m["id"] for m in seen[-1].get("recalled_memories", [])]
            self.assertIn("mem_elena_coffee", recalled_ids)

    def test_prompt_cache_split_keeps_static_prefix_hash_stable_across_turns(self):
        with TemporaryDirectory() as tmp:
            db = Path(tmp) / "loop.sqlite3"
            card = Path(tmp) / "card.yaml"
            card.write_text(
                "name: Talia\ncall_name: Talia\ncharacter_id: talia\nage: 29\n"
                "default_somatic_alignment: {focus: 'Realm I'}\n",
                encoding="utf-8")
            start = datetime(2026, 11, 20, 9, 0, tzinfo=timezone.utc)
            golem_loop.initialize_character(db, card, history_at=start.isoformat())

            splits = []

            def decide(req):
                splits.append(req)
                eid = req["dynamic_turn"]["event"]["id"]
                if eid == "s2":
                    return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": eid, "reply": "Switching tone.", "dialect": "terse"}
                return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": eid, "reply": "Steady."}

            golem_loop.wake_character(
                db, decide, split_cache=True,
                event={"id": "s1", "kind": "incoming", "at": (start + timedelta(minutes=5)).isoformat(), "text": "Hi"})
            golem_loop.wake_character(
                db, decide, split_cache=True,
                event={"id": "s2", "kind": "incoming", "at": (start + timedelta(minutes=25)).isoformat(),
                       "text": "Second turn", "stimulus": {"stress_delta": 30}})
            golem_loop.wake_character(
                db, decide, split_cache=True,
                event={"id": "s3", "kind": "incoming", "at": (start + timedelta(minutes=40)).isoformat(), "text": "Third"})

            # Turns 1 and 2 have different timestamps/body/events, but byte-identical static_prefix and prefix_hash.
            self.assertEqual(splits[0]["prefix_hash"], splits[1]["prefix_hash"])
            self.assertEqual(splits[0]["static_prefix"], splits[1]["static_prefix"])
            self.assertIn("identity_anchor", splits[0]["static_prefix"])
            self.assertNotIn("at", splits[0]["static_prefix"])
            self.assertNotIn("event", splits[0]["static_prefix"])
            self.assertIn("event", splits[0]["dynamic_turn"])
            self.assertIn("at", splits[0]["dynamic_turn"])
            # Turn 3 reflects the updated dialect, invalidating the prefix_hash cleanly.
            self.assertNotEqual(splits[1]["prefix_hash"], splits[2]["prefix_hash"])
            self.assertEqual(splits[2]["static_prefix"]["dialect"], "terse")
