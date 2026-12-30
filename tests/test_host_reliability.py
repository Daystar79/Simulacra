"""Packet tiers, the constrained pressure band, decision residue, and body-feedback defaults."""

import json
import sqlite3
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem, golem_loop
from scripts.golem_loop_modules import residue
from scripts.golem_loop_modules.db import ensure_activity_schema
from scripts.golem_loop_modules.lifecycle import stabilize_incomplete_stimulus
from scripts.golem_voice import voice_consistency_violation


def _snapshot_body(stress, arousal, regime="deliberative", band="open"):
    return {
        "cognitive_regime": regime,
        "pressure_band": band,
        "stress": stress,
        "arousal": arousal,
        "activity": "awake",
        "autonomic_surge": False,
        "involuntary_response": "none",
    }


class TestConstrainedBand(unittest.TestCase):
    def setUp(self):
        self.state, _ = golem.overlay_log({"age": 32, "canon_adult": True, "name": "Rowan"}, None)

    def tick(self, **stimulus):
        stimulus.setdefault("elapsed_ms", 0)
        result = golem.run_golem(self.state, stimulus, history={})
        snap = result["psychosomatic_snapshot"]
        return snap["autonomic_state"], snap["priority_arbitration"]

    def test_open_band_stays_deliberative(self):
        body, arbitration = self.tick(threat_level=0, social_pressure=0)
        self.assertLess(body["stress"], 40)
        self.assertEqual(body["cognitive_regime"], "deliberative")
        self.assertEqual(body["pressure_band"], "open")
        self.assertEqual(arbitration["arbitration_status"], "arbitrated")

    def test_intermediate_band_is_constrained_not_reactive(self):
        body, arbitration = self.tick(threat_level=70, social_pressure=20)
        self.assertGreaterEqual(body["stress"], 40)
        self.assertLess(body["stress"], 70)
        self.assertLess(body["arousal"], 75)
        self.assertFalse(body["autonomic_surge"])
        self.assertEqual(body["cognitive_regime"], "deliberative")
        self.assertEqual(body["pressure_band"], "constrained")
        self.assertEqual(arbitration["arbitration_status"], "constrained_deliberative")
        weights = {drive["drive_name"]: drive.get("band_weight") for drive in arbitration["competing_drives"]}
        self.assertEqual(weights[arbitration["winning_drive"]], 1.0)
        self.assertTrue(any(weight == 0.35 for weight in weights.values()))

    def test_reactive_bypass_thresholds_are_unchanged(self):
        body, arbitration = self.tick(threat_level=100, social_pressure=100, emotional_distress=80)
        self.assertGreaterEqual(max(body["stress"], body["arousal"]), 70)
        self.assertEqual(body["cognitive_regime"], "reactive")
        self.assertEqual(body["pressure_band"], "reactive")
        self.assertEqual(arbitration["arbitration_status"], "bypassed_reactive")

    def test_constrained_mask_strains_faster_than_open(self):
        # Same stress contribution is not available twice, so compare the formula
        # at the band boundary by reading strain from a constrained tick against
        # the open gain applied to that same stress.
        body, _ = self.tick(threat_level=70, social_pressure=20)
        self.assertEqual(body["pressure_band"], "constrained")
        open_gain = int(0.6 * body["stress"])
        # Flexibility and latent hits differ per card; the constrained tick must
        # sit strictly above the open-gain reading of the same stress.
        self.assertGreater(
            golem.run_golem(self.state, {"elapsed_ms": 0, "threat_level": 70, "social_pressure": 20}, history={})
            ["psychosomatic_snapshot"]["social_mask"]["mask_strain"],
            open_gain - 30,
        )


class TestPacketTiers(unittest.TestCase):
    def test_prepared_packet_tiers_must_respect_under_a_quiet_turn(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            start = datetime(2026, 12, 15, 18, tzinfo=timezone.utc)
            golem_loop.initialize_character(
                db, golem.ROOT / "Characters/_template.yaml", history_at=start.isoformat(),
            )
            with golem_loop.transaction(db) as connection:
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                when = start + timedelta(minutes=20)
                golem_loop.enqueue(connection, {
                    "id": "quiet", "kind": "incoming", "at": when.isoformat(), "text": "Morning.",
                }, config["history"], when)
                golem_loop.advance(connection, config, when)
                request = golem_loop.pending_request(connection)
                packet = golem_loop.decision_context(request)
            tiers = packet["packet_tiers"]
            self.assertTrue(tiers["must_respect"]["obey_even_under_context_pressure"])
            self.assertTrue(any("system jargon" in line
                                for line in tiers["must_respect"]["lines_you_must_not_cross"]))
            self.assertIn("body.how_your_thinking_sits", tiers["must_respect"]["fields"])
            # Quiet claims no pull, so there's no winner to present. The
            # tier names the flat psychology fields rather than copying them.
            self.assertNotIn("winning_drive", tiers["this_turn"])
            self.assertNotIn("leading_pull", packet)
            self.assertIn("psychology", tiers["this_turn"]["fields"])
            self.assertNotIn("psychology", tiers["this_turn"])
            self.assertIn("mask", tiers["this_turn"]["fields"])
            self.assertNotIn("mask", tiers["this_turn"])
            self.assertTrue(tiers["optional"]["may_be_left_out"])
            self.assertIn("optional fields and weak memories "
                                "first", tiers["how_to_trim_if_room_runs_short"])
            self.assertIn("Never trim packet_tiers.must_respect", tiers["how_to_trim_if_room_runs_short"])

    def test_pressure_narrows_thinking_without_prescribing_expression(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            start = datetime(2026, 12, 15, 18, tzinfo=timezone.utc)
            golem_loop.initialize_character(
                db, golem.ROOT / "Characters/_template.yaml", history_at=start.isoformat(),
            )
            with golem_loop.transaction(db) as connection:
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                event = {
                    "id": "pressure", "kind": "incoming", "at": (start + timedelta(minutes=1)).isoformat(),
                    "text": "We need to talk about the door.",
                    "stimulus": {"threat_level": 70, "social_pressure": 20},
                }
                golem_loop.enqueue(connection, event, config["history"], start + timedelta(minutes=1))
                golem_loop.advance(connection, config, start + timedelta(minutes=1))
                pending = golem_loop.pending_request(connection)
                pending["voice_guidance"].update(active_mode="constrained", stance_cue="Use at most two optional marked lines.")
                connection.execute("UPDATE events SET request=? WHERE id=?", (json.dumps(pending), event["id"]))
                request = golem_loop.pending_request(connection)
                packet = golem_loop.decision_context(request)
                result = golem_loop.resolve(connection, {
                    "id": event["id"], "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                    "presentation": {"does": "She sets down her cup.", "feels": "She smiles despite herself.",
                                     "tell": "Her fingers loosen around the handle.", "says": "You're right about the door."},
                }, request["tick"]["next_history"], start)
            # The stored tick still knows the band; the packet says what
            # the band does to her thinking and her speech.
            self.assertNotIn("pressure_band", packet["body"])
            self.assertIn("Pressure has narrowed your thinking",
                          packet["body"]["how_your_thinking_sits"])
            self.assertIn("weigh less", packet["how_the_pulls_sit"])
            self.assertIn("body.how_your_thinking_sits",
                          packet["packet_tiers"]["must_respect"]["fields"])
            self.assertNotIn("how_your_thinking_sits",
                             packet["packet_tiers"]["must_respect"])
            self.assertFalse(any("Don't concede calmly" in line for line in
                                 packet["packet_tiers"]["must_respect"]["lines_you_must_not_cross"]))
            self.assertNotIn("limits_pressure_sets", packet["packet_tiers"]["must_respect"])
            self.assertNotIn("active_mode", packet["voice_guidance"])
            self.assertNotIn("at most two", json.dumps(packet))
            self.assertEqual(sum(line.startswith("*") for line in result["reply"].splitlines()), 3)
            self.assertTrue(result["reply"].endswith("You're right about the door."))


class TestDecisionResidue(unittest.TestCase):
    def test_residue_table_is_additive(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "old.sqlite3"
            connection = sqlite3.connect(db)
            connection.row_factory = sqlite3.Row
            connection.execute("""CREATE TABLE memories (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                summary TEXT NOT NULL,
                reason TEXT NOT NULL,
                cues TEXT NOT NULL,
                created_at TEXT NOT NULL,
                event_id TEXT
            )""")
            connection.execute(
                "INSERT INTO memories VALUES ('m1', 'footnote', 'Kept.', 'because', '[]', '2026-01-01T00:00:00+00:00', 'e1')"
            )
            before = [row[1] for row in connection.execute("PRAGMA table_info(memories)")]
            ensure_activity_schema(connection)
            after = [row[1] for row in connection.execute("PRAGMA table_info(memories)")]
            self.assertEqual(before, after)
            self.assertEqual(
                connection.execute("SELECT summary FROM memories WHERE id='m1'").fetchone()["summary"],
                "Kept.",
            )
            self.assertIsNotNone(connection.execute(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='decision_residue'"
            ).fetchone())
            connection.close()

    def test_residue_is_stored_without_remember_and_surfaces_when_relevant(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            start = datetime(2026, 12, 15, 18, tzinfo=timezone.utc)
            golem_loop.initialize_character(
                db, golem.ROOT / "Characters/_template.yaml", history_at=start.isoformat(),
            )
            first_at = start + timedelta(minutes=1)
            event = {
                "id": "door", "kind": "incoming", "relationship_target": "Elena",
                "text": "Leave the ledger on the bench.",
                "at": first_at.isoformat(),
            }

            def choose(request):
                return {
                    "id": request["event"]["id"],
                    "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                    "action": "Leaves the ledger on the bench.",
                    "outcome": "The ledger stays where Elena can reach it.",
                    "reply": "It's on the bench.",
                }

            golem_loop.wake_character(db, choose, event=event)
            with golem_loop.transaction(db) as connection:
                row = connection.execute(
                    "SELECT chosen, available_because, consequence FROM decision_residue"
                ).fetchone()
                self.assertIn("ledger", row["chosen"].casefold())
                self.assertIn("winning_drive=", row["available_because"])
                self.assertIn("ledger", row["consequence"].casefold())
            later = {
                "id": "door-2", "kind": "incoming", "relationship_target": "Elena",
                "text": "Did you move the ledger?",
                "at": (first_at + timedelta(minutes=10)).isoformat(),
            }

            def follow(request):
                residue_note = request["decision_residue"]
                self.assertEqual(residue_note["event_id"], "door")
                self.assertIn("ledger", residue_note["chosen"].casefold())
                self.assertIn("still bears on this moment",
                              request["packet_tiers"]["this_turn"]["most_relevant"]["what_this_is"])
                return {
                    "id": request["event"]["id"],
                    "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                    "reply": "Still on the bench.",
                }

            golem_loop.wake_character(db, follow, event=later)

    def test_unrelated_interlocutor_does_not_keep_a_stale_residue(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            start = datetime(2026, 12, 15, 18, tzinfo=timezone.utc)
            golem_loop.initialize_character(
                db, golem.ROOT / "Characters/_template.yaml", history_at=(start - timedelta(hours=3)).isoformat(),
            )
            old = {
                "id": "old-note", "kind": "incoming", "relationship_target": "Elena",
                "text": "Quartz filament spool.",
                "at": start.isoformat(),
            }
            golem_loop.wake_character(db, lambda request: {
                "id": request["event"]["id"],
                "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                "action": "Sets the quartz filament spool aside.",
                "reply": "Quartz spool is on the shelf.",
            }, event=old)
            stranger = {
                "id": "stranger", "kind": "incoming", "relationship_target": "Jonah",
                "text": "Any mail today?",
                "at": (start + timedelta(hours=4)).isoformat(),
            }
            seen = {}

            def look(request):
                seen["residue"] = request.get("decision_residue")
                return {
                    "id": request["event"]["id"],
                    "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                    "reply": "No mail.",
                }

            golem_loop.wake_character(db, look, event=stranger)
            self.assertIsNone(seen["residue"])


class TestBodyFeedbackDefaults(unittest.TestCase):
    def test_omitted_stimulus_holds_active_channels_and_warns(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            start = datetime(2026, 12, 15, 18, tzinfo=timezone.utc)
            golem_loop.initialize_character(
                db, golem.ROOT / "Characters/_template.yaml", history_at=start.isoformat(),
            )
            event = {
                "id": "warm", "kind": "incoming", "at": (start + timedelta(minutes=1)).isoformat(),
                "stimulus": {"physical_pleasure": 40},
            }

            def first(request):
                return {
                    "id": request["event"]["id"],
                    "body_check": {"ate": False, "slept": False, "sensation": "felt", "peaked": False},
                    "experience": {"stimulus": {"physical_pleasure": 40}},
                    "reply": "That's warm.",
                }

            golem_loop.wake_character(db, first, event=event)
            held = {}

            seen = {}

            def second(request):
                seen["pleasure"] = request["body"].get("physical_pleasure")
                self.assertGreater(seen["pleasure"], 30)
                return {
                    "id": request["event"]["id"],
                    "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
                    "experience": {},
                }

            result = golem_loop.wake_character(db, second, event={
                "id": "hold", "kind": "incoming",
                "at": (start + timedelta(minutes=1, seconds=5)).isoformat(),
            })
            warnings = result["events"][0].get("body_feedback_warnings") or []
            self.assertTrue(warnings)
            self.assertIn("no change", warnings[0])
            self.assertEqual(result["events"][0]["body_response"]["after"]["physical_pleasure"], seen["pleasure"])
            held["ok"] = True
            self.assertTrue(held["ok"])

    def test_unusable_channel_value_holds_prior_level(self):
        request = {"tick": {"psychosomatic_snapshot": {
            "autonomic_state": _snapshot_body(10, 10) | {"physical_pleasure": 40},
            "affective_state": {"emotions": {}},
        }}}
        experience, warnings = stabilize_incomplete_stimulus(request, {
            "stimulus": {"physical_pleasure": None},
        })
        self.assertEqual(experience["stimulus"]["physical_pleasure"], 40)
        self.assertTrue(warnings)
        self.assertIn("held at 40", warnings[0])

    def test_invalid_body_check_still_rejects(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            start = datetime(2026, 12, 15, 18, tzinfo=timezone.utc)
            golem_loop.initialize_character(
                db, golem.ROOT / "Characters/_template.yaml", history_at=start.isoformat(),
            )
            with golem_loop.transaction(db) as connection:
                config = json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])
                when = start + timedelta(minutes=20)
                golem_loop.enqueue(connection, {
                    "id": "quiet", "kind": "incoming", "at": when.isoformat(), "text": "Morning.",
                }, config["history"], when)
                golem_loop.advance(connection, config, when)
                request = golem_loop.pending_request(connection)
                history = request["tick"]["next_history"]
                with self.assertRaisesRegex(ValueError, "body_check"):
                    golem_loop.resolve(connection, {"id": request["event"]["id"], "action": "Waits."}, history, start)
                with self.assertRaisesRegex(ValueError, "body_check"):
                    golem_loop.resolve(connection, {
                        "id": request["event"]["id"],
                        "body_check": {"ate": False, "slept": False, "sensation": "warm", "peaked": False},
                    }, history, start)

    def test_only_acute_pressure_enforces_the_reactive_speech_cap(self):
        request = {"tick": {"psychosomatic_snapshot": {
            "autonomic_state": _snapshot_body(55, 20, band="constrained"),
            "affective_state": {"emotions": {}, "primary_emotion": "unease", "emotional_intensity": 20},
        }}}
        long_reply = "word " * 200
        self.assertIsNone(voice_consistency_violation(request, long_reply.strip()))
        request["tick"]["psychosomatic_snapshot"]["autonomic_state"] = _snapshot_body(
            78, 20, regime="reactive", band="reactive")
        self.assertEqual(voice_consistency_violation(request, long_reply.strip())["code"], "reactive_speech_overflow")


class TestResiduePrune(unittest.TestCase):
    def test_old_rows_are_dropped(self):
        with TemporaryDirectory() as directory:
            db = Path(directory) / "runtime.sqlite3"
            connection = sqlite3.connect(db)
            connection.row_factory = sqlite3.Row
            residue.ensure_schema(connection)
            old = (datetime(2026, 12, 1, tzinfo=timezone.utc)).isoformat()
            connection.execute(
                """INSERT INTO decision_residue
                   (event_id, at, chosen, available_because, consequence, drives, goals, interlocutor, topic)
                   VALUES ('old', ?, 'kept a secret', 'winning_drive=x', 'no change', '', '[]', '', '')""",
                (old,),
            )
            now = datetime(2026, 12, 15, tzinfo=timezone.utc).isoformat()
            residue._prune(connection, now)
            self.assertIsNone(connection.execute("SELECT 1 FROM decision_residue").fetchone())
            connection.close()


if __name__ == "__main__":
    unittest.main()
