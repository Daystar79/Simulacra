"""Two independent characters sharing the same installation and transport event IDs."""
import json
import subprocess
import sys
import unittest
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

import yaml

from scripts import golem, golem_loop as loop


class TestCharacterProfiles(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.profiles = self.root / "characters"
        self.pack = self.root / "both.yaml"
        self.pack.write_text("characters:\n  talia: {name: Talia}\n  selene: {name: Selene}\n")

    def cli(self, who, *args, payload=None, check=True):
        cmd = [sys.executable, str(golem.ROOT / "scripts/run.py"), "golem", "loop",
               "--characters-dir", "characters", "--character-id", who, *args]
        result = subprocess.run(cmd, cwd=self.root, input=json.dumps(payload), text=True,
                                capture_output=True, check=check)
        if check:
            return json.loads(result.stdout)
        self.assertNotEqual(result.returncode, 0)
        return result.stderr

    def test_bound_profiles_reject_cross_context_and_mid_turn_switch(self):
        mira_guid = "2c353bbe-6e94-4db5-a566-efc544e4aab5"
        rowan_guid = "a897146b-f378-4999-932c-b381ab30c287"
        for who, guid in (("mira_vale", mira_guid), ("rowan_chen", rowan_guid)):
            card = golem.ROOT / "Examples" / "characters" / f"{who}.yaml"
            self.cli(who, "init", "--card", str(card))
            self.assertEqual(self.cli(who, "bind-context", guid)["status"], "bound")
            (self.root / f"{who}.json").write_text(json.dumps({"character_id": who, "context_guid": guid}))

        mira = self.root / "mira_vale.json"
        rowan = self.root / "rowan_chen.json"
        db = loop.character_database(self.profiles, "mira_vale")
        event = {"id": "same-id", "kind": "incoming", "text": "Morning."}
        self.assertIn("requires a host context file", self.cli("mira_vale", "prepare", check=False))
        self.assertIn("does not match", self.cli("mira_vale", "--context-file", str(rowan), "prepare",
                                                 "--event", "-", payload=event, check=False))
        day_note = {"id": "move-1", "kind": "daylight", "author": "operator",
                    "at": "2026-11-30T10:00:00-08:00", "note": "Moved the room."}
        mira_route = ("--context-file", str(mira), "context-notes")
        self.assertTrue(self.cli("mira_vale", *mira_route, "append", "-", payload=day_note)["created"])
        self.assertFalse(self.cli("mira_vale", *mira_route, "append", "-", payload=day_note)["created"])
        first_note, = self.cli("mira_vale", *mira_route, "list", "daylight")["notes"]
        self.assertEqual(first_note["at"], "2026-11-30T18:00:00.000000+00:00")
        self.assertEqual(first_note["note"], day_note["note"])
        self.assertEqual(self.cli("mira_vale", *mira_route, "list", "continuity")["notes"], [])
        self.assertEqual(self.cli("rowan_chen", "--context-file", str(rowan), "context-notes",
                                  "list", "daylight")["notes"], [])
        self.assertIn("does not match", self.cli("mira_vale", "--context-file", str(rowan),
                                                 "context-notes", "list", "daylight", check=False))
        selected_file = mira
        def switching_host(packet):
            nonlocal selected_file
            self.assertNotIn("host_context_guid", json.dumps(packet))
            self.assertNotIn(day_note["note"], json.dumps(packet))
            selected_file = rowan
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": event["id"], "character_id": "mira_vale", "reply": "Morning."}
        with self.assertRaisesRegex(ValueError, "does not match"):
            loop.wake_character(db, switching_host, event=event, context_file=lambda: selected_file)
        pending = self.cli("mira_vale", "--context-file", str(mira), "prepare")
        self.assertEqual(pending["request"]["event"]["id"], event["id"])
        decision = {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": event["id"], "character_id": "mira_vale", "reply": "Morning."}
        self.assertIn("does not match", self.cli("mira_vale", "--context-file", str(rowan), "resolve",
                                                 "-", payload=decision, check=False))
        self.assertEqual(self.cli("mira_vale", "--context-file", str(mira), "resolve",
                                  "--receipt", "-", payload=decision)["reply"], "Morning.")
        other = self.cli("rowan_chen", "--context-file", str(rowan), "prepare", "--event", "-", payload=event)
        self.assertEqual(other["request"]["character_id"], "rowan_chen")

    def test_bound_profile_processes_due_sleep_only_with_context(self):
        who = "mira_vale"
        guid = "2c353bbe-6e94-4db5-a566-efc544e4aab5"
        start = datetime.now(timezone.utc) - timedelta(minutes=65)
        card = golem.ROOT / "Examples" / "characters" / f"{who}.yaml"
        self.cli(who, "init", "--card", str(card), "--history-at", start.isoformat())
        self.cli(who, "bind-context", guid)
        manifest = self.root / "context.json"
        manifest.write_text(json.dumps({"character_id": who, "context_guid": guid}))
        bound = ("--context-file", str(manifest))
        self.cli(who, *bound, "prepare", "--event", "-",
                 payload={"id": "bed", "kind": "world", "at": start.isoformat()})
        readiness = self.cli(who, "wake-status")
        self.assertEqual(readiness, {"status": "ready", "wake": True,
                                     "reason": "pending_decision", "delivery_due": False})
        # Maintenance is gated behind the same host-context check as prepare/resolve.
        self.assertIn("requires a host context file", self.cli(who, "maintenance", check=False))
        rowan_manifest = self.root / "rowan.json"
        rowan_manifest.write_text(json.dumps({"character_id": who, "context_guid": "a897146b-f378-4999-932c-b381ab30c287"}))
        self.assertIn("does not match", self.cli(who, "--context-file", str(rowan_manifest), "maintenance", check=False))
        self.assertEqual(self.cli(who, *bound, "maintenance"), {"character_id": who, "status": "waiting_for_host"})
        self.cli(who, *bound, "resolve", "-", payload={"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "bed", "character_id": who, "activity": {
            "op": "start", "id": "sleep", "kind": "sleep", "state": "sleeping", "duration_seconds": 3600,
        }})
        earlier = {"id": "earlier", "kind": "world", "at": (start + timedelta(minutes=30)).isoformat()}
        self.assertNotIn("maintenance_due", self.cli(who, "wake-status"))
        self.assertEqual(self.cli(who, *bound, "maintenance"), {"character_id": who, "status": "waiting_for_host"})
        self.cli(who, *bound, "enqueue", "-", payload=earlier)
        self.assertEqual(self.cli(who, *bound, "maintenance"), {"character_id": who, "status": "waiting_for_host"})
        self.cli(who, *bound, "prepare")
        self.cli(who, *bound, "resolve", "-", payload={
            "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, 
            "id": "earlier", "character_id": who,
            "dream": {"scene": "A paper ferry crosses a lake.", "fragment": "A paper ferry.", "cues": ["ferry"]},
        })

        db = loop.character_database(self.profiles, who)
        with self.assertRaisesRegex(ValueError, "Character ID does not match"):
            loop.maintain_character(db, character_id="rowan_chen")
        readiness = self.cli(who, "wake-status")
        self.assertEqual(readiness["reason"], "scheduled_event")
        self.assertTrue(readiness["maintenance_due"])
        self.assertEqual(self.cli(who, *bound, "maintenance"), {"character_id": who, "status": "woke"})
        self.assertEqual(loop.maintain_character(db, character_id=who), {"status": "idle"})
        self.assertIn("requires a host context file", self.cli(who, "prepare", check=False))
        self.assertIn("requires a host context file", self.cli(who, "timeline", check=False))
        status = self.cli(who, *bound, "status")
        self.assertEqual(status["history"]["activity"], "awake")
        self.assertEqual(status["history"]["last_wake_event_id"], "activity:sleep:due:1")
        self.assertEqual(status["activities"][0]["status"], "completed")
        self.assertEqual([item["event"]["id"] for item in self.cli(who, *bound, "timeline")], ["bed", "earlier"])
        with loop.transaction(db) as connection:
            self.assertEqual(connection.execute("SELECT COUNT(*) FROM memories").fetchone()[0], 0)
        morning = self.cli(who, *bound, "prepare", "--event", "-",
                           payload={"id": "morning", "kind": "world"})["request"]
        self.assertEqual(morning["waking_dream"]["fragment"], "A paper ferry.")
        self.assertEqual(morning["waking_dream"]["at"], status["history"]["last_wake_at"])
        self.cli(who, *bound, "resolve", "-", payload={"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "morning", "character_id": who})
        with loop.transaction(db) as connection:
            self.assertEqual(connection.execute("SELECT kind FROM memories").fetchone()[0], "dream")

    def test_bound_host_receives_immediate_body_feedback_and_carried_pleasure(self):
        who = "mira_vale"
        guid = "2c353bbe-6e94-4db5-a566-efc544e4aab5"
        start = datetime.now(timezone.utc) - timedelta(minutes=5)
        card = golem.ROOT / "Examples" / "characters" / f"{who}.yaml"
        self.cli(who, "init", "--card", str(card), "--history-at", start.isoformat())
        self.cli(who, "bind-context", guid)
        manifest = self.root / "context.json"
        manifest.write_text(json.dumps({"character_id": who, "context_guid": guid}))
        bound = ("--context-file", str(manifest))
        event = {"id": "warm-cup", "kind": "incoming", "at": start.isoformat(), "text": "Here is a warm cup."}
        request = self.cli(who, *bound, "prepare", "--event", "-", payload=event)["request"]
        self.assertIn("Omit body input on a turn with no new bodily effect", request["static_guidance"]["body_feedback"])
        self.assertNotIn("Omit body input", request["reply_guidance"]["stance"])
        decision = {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": event["id"], "character_id": who, "reply": "Thank you.",
                    "experience": {"stimulus": {"physical_pleasure": 70, "somatic_map": {"palm": {"warmth": 45}}}}}

        self.assertIn("requires a host context file", self.cli(
            who, "resolve", "--receipt", "--body-feedback", "-", payload=decision, check=False,
        ))
        for misplaced in ({"physical_pleasure": 70}, {"stimulus": {"physical_pleasure": 70}},
                          {"experience": {"physical_pleasure": 70}}):
            with self.subTest(misplaced=misplaced):
                invalid = {"id": event["id"], "character_id": who, **misplaced}
                self.assertIn("experience.stimulus.physical_pleasure", self.cli(
                    who, *bound, "resolve", "-", payload=invalid, check=False,
                ))
        receipt = self.cli(who, *bound, "resolve", "--receipt", "--body-feedback", "-", payload=decision)
        self.assertEqual(receipt["reply"], "Thank you.")
        self.assertEqual(receipt["body_response"]["before"]["physical_pleasure"], 0)
        self.assertEqual(receipt["body_response"]["after"]["physical_pleasure"], 70)
        self.assertEqual(receipt["body_response"]["after"]["somatic_map"]["palm"]["warmth"], 45)
        retry = self.cli(who, *bound, "resolve", "--receipt", "--body-feedback", "-", payload=decision)
        self.assertEqual(retry, receipt)
        plain = self.cli(who, *bound, "resolve", "--receipt", "-", payload=decision)
        self.assertEqual(plain, {"id": event["id"], "character_id": who, "status": "resolved", "reply": "Thank you."})
        follow_up = {"id": "later", "kind": "world", "at": (start + timedelta(minutes=2)).isoformat(),
                     "stimulus": {"physical_pain": 15, "exertion": 12, "cold_exposure": 10}}
        packet = self.cli(who, *bound, "prepare", "--split-cache", "--event", "-", payload=follow_up)["request"]
        body = packet["dynamic_turn"]["body"]
        self.assertEqual(body["physical_pleasure"], 35)
        self.assertEqual((body["physical_pain"], body["exertion"], body["cold_exposure"]), (15, 12, 10))
        self.assertIn("physical pleasure (whole body)", packet["dynamic_turn"]["current_cues"])
        guidance = packet["static_prefix"]["static_guidance"]["body_feedback"]
        for field in ("food_intake", "state=sleeping", "physical_pleasure", "sexual_pleasure"):
            self.assertIn(field, guidance)
        self.cli(who, *bound, "resolve", "--receipt", "-", payload={"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": follow_up["id"], "character_id": who})

    def test_card_builder_previews_and_creates_a_fresh_private_profile(self):
        command = [sys.executable, str(golem.ROOT / "scripts/run.py"), "build-card",
                   "--characters-dir", "characters"]
        answers = "\n".join(("Éda Vale", "32", "", "Repair the ferry", "Keep the island connected",
                             "Assumes no one will help", "Plain and brisk", "carving; tide pools", "VI", ""))
        preview = subprocess.run([*command, "--preview"], cwd=self.root, input=answers,
                                 text=True, capture_output=True, check=True)
        draft = yaml.safe_load(preview.stdout)
        self.assertFalse(self.profiles.exists())
        self.assertEqual(draft["character_id"], "eda_vale")
        self.assertFalse(draft["canon_adult"])
        self.assertEqual(draft["active_focus"], "Realm VI — Compassion")
        built = subprocess.run(command, cwd=self.root, input=answers + "yes\n",
                               text=True, capture_output=True, check=True)
        directory = self.profiles / "eda_vale"
        self.assertEqual(Path(json.loads(built.stdout)["database"]), directory / "runtime.sqlite3")
        self.assertEqual(yaml.safe_load((directory / "character.yaml").read_text(encoding="utf-8")), draft)
        self.assertEqual(yaml.safe_load((directory / "character_log.yaml").read_text()), {"character_id": "eda_vale"})
        request = self.cli("eda_vale", "prepare", "--event", "-",
                           payload={"id": "morning", "kind": "world"})["request"]
        self.assertEqual(request["current_goals"]["primary_goal"]["objective"], "Repair the ferry")
        self.assertEqual(request["motivations"]["primary_motivation"]["reason"], "Keep the island connected")
        duplicate = subprocess.run(command, cwd=self.root, input=answers + "yes\n",
                                   text=True, capture_output=True)
        self.assertEqual(duplicate.returncode, 1)
        self.assertIn("already contains files", duplicate.stderr)

    def test_scene_render_rechecks_profile_cards_on_resume(self):
        self.pack.write_text("characters:\n  talia: {name: Talia, age: 30, canon_adult: true}\n"
                             "  selene: {name: Selene, age: 27, canon_adult: true, cognitive_bias: PRIVATE_TEST_VALUE}\n")
        for who in ("talia", "selene"):
            self.cli(who, "init", "--card", "both.yaml")
        event = {"id": "scene", "kind": "incoming", "relationship_target": "selene",
                 "scene_characters": ["talia", "selene"], "depiction": "explicit"}
        request = self.cli("talia", "prepare", "--event", "-", payload=event)["request"]
        self.assertIn("sexual detail is permitted", request["app_render"]["how_far_depiction_may_go"])
        self.assertIn("willingness_state_machine", request["app_render"]["guide"])
        self.assertNotIn("PRIVATE_TEST_VALUE", json.dumps(request))
        partner = self.profiles / "selene" / "character.yaml"
        partner.write_text("character_id: selene\nage: 17\ncanon_adult: true\n")
        resumed = self.cli("talia", "prepare")["request"]
        self.assertIn("Keep everything non-sexual", resumed["app_render"]["how_far_depiction_may_go"])
        self.assertNotIn("guide", resumed["app_render"])
        self.assertEqual(request["body"], resumed["body"])

    def test_parallel_cli_same_event_id_and_restart(self):
        def provision(who):
            log = self.root / (who + ".yaml")
            log.write_text(yaml.safe_dump({"memories": {"detailed": [
                {"id": "m", "summary": who + " alone recalls this", "cues": ["harbor"]}]}}))
            self.cli(who, "init", "--card", "both.yaml", "--log", str(log))
            return self.cli(who, "prepare", "--event", "-", payload={
                "id": "msg-1", "kind": "incoming", "context": "At the harbor."})["request"]

        with ThreadPoolExecutor(max_workers=2) as pool:
            contexts = list(pool.map(provision, ("talia", "selene")))
        for request, who in zip(contexts, ("talia", "selene")):
            directory = self.profiles / who
            self.assertEqual(request["character_id"], who)
            self.assertEqual(request["identity_anchor"]["name"], who.title())
            self.assertEqual(request["recalled_memories"][0]["summary"], who + " alone recalls this")
            self.assertEqual(set(yaml.safe_load((directory / "character.yaml").read_text())), {"name", "character_id"})
            self.assertTrue((directory / "runtime.sqlite3").is_file())
            self.assertEqual(yaml.safe_load((directory / "character_log.yaml").read_text())["character_id"], who)

        decision = {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "character_id": "talia", "id": "msg-1", "reply": "My answer.", "dialect": "lilting"}
        self.assertIn("character_id", self.cli("selene", "resolve", "-", payload=decision, check=False))
        self.assertIn("character_id", self.cli("selene", "resolve", "-", payload={"id": "msg-1"}, check=False))
        self.assertEqual(self.cli("talia", "resolve", "--receipt", "-", payload=decision)["character_id"], "talia")
        self.assertEqual(self.cli("selene", "prepare")["request"], contexts[1])
        self.assertEqual(self.cli("selene", "timeline"), [])
        self.assertEqual(self.cli("talia", "timeline")[0]["decision"]["reply"], "My answer.")
        self.assertIn("already contains", self.cli("talia", "init", "--card", "both.yaml", check=False))
        memory = {"id": "private", "kind": "detailed", "summary": "Talia learned the refrain.",
                  "reason": "A first lesson", "cues": ["music"]}
        self.assertTrue(self.cli("talia", "remember", "-", payload=memory)["memory_saved"])
        self.assertNotIn("refrain", (self.profiles / "selene/character_log.yaml").read_text())
        self.assertNotIn("refrain", (self.root / "talia.yaml").read_text())
        with loop.transaction(self.profiles / "talia" / "runtime.sqlite3") as conn:
            durable = loop.load_durable(conn)
        self.assertIn("refrain", json.dumps(durable["memories"]))

    def test_relative_db_paths_follow_each_hosts_directory(self):
        # Same checkout and same relative filenames in two independent host processes.
        cmd = [sys.executable, str(golem.ROOT / "scripts/run.py"), "golem", "loop", "--db", "runtime.sqlite3"]
        for who in ("talia", "selene"):
            cwd = self.root / who
            cwd.mkdir()
            (cwd / "card.yaml").write_text("name: " + who)
            subprocess.run(cmd + ["init", "--card", "card.yaml"], cwd=cwd, check=True, capture_output=True)
            with loop.transaction(cwd / "runtime.sqlite3") as conn:
                self.assertEqual(Path(loop.runtime_config(conn)["card"]), cwd / "card.yaml")

    def test_copy_live_history_with_pending_turn_and_resume_from_new_paths(self):
        source = self.root / "legacy"
        source.mkdir()
        db, card, log = (source / name for name in ("old.db", "talia.yaml", "memories.yaml"))
        card.write_text("name: Talia")
        log.write_text("character_id: talia")
        loop.initialize_character(db, card, log=log)
        loop.wake_character(db, lambda r: {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "id": "old", "dialect": "lilting", "reply": "Hello."},
                            event={"id": "old", "kind": "incoming"})
        def interrupt(_):
            raise RuntimeError("interrupted")
        with self.assertRaises(RuntimeError):
            loop.wake_character(db, interrupt, event={"id": "next", "kind": "incoming"})
        self.cli("talia", "init", "--from-db", str(db))
        # Moving the entire profile must never redirect later reads or writes to its old paths.
        moved_root = self.root / "moved"
        self.profiles.rename(moved_root)
        new_db = loop.character_database(moved_root, "talia")
        def decide(request):
            self.assertEqual(request["dialect"], "lilting")
            with loop.transaction(new_db) as conn:
                full = loop.pending_request(conn)
            self.assertEqual(Path(full["character"]["card"]).parent, new_db.parent)
            return {"body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False}, "character_id": request["character_id"], "id": "next", "reply": "Morning."}
        result = loop.wake_character(new_db, decide, character_id="talia")
        self.assertEqual(result["events"][0]["character_id"], "talia")
        with loop.transaction(db) as conn:
            self.assertEqual(loop.pending_request(conn)["event"]["id"], "next")
        with self.assertRaisesRegex(ValueError, "does not match"):
            loop.wake_character(new_db, self.fail, character_id="selene")

    def test_wrong_log_history_and_directory_rejected(self):
        log = self.root / "log.yaml"
        log.write_text("character_id: selene")
        self.assertIn("mismatch", self.cli("talia", "init", "--card", "both.yaml", "--log", str(log), check=False))
        self.assertFalse((self.profiles / "talia").exists())
        history = self.root / "history.json"
        history.write_text('{"character_id":"selene"}')
        self.assertIn("history", self.cli("talia", "init", "--card", "both.yaml",
                                         "--import-history", str(history), check=False))
        self.cli("talia", "init", "--card", "both.yaml")
        (self.profiles / "selene").symlink_to(self.profiles / "talia", target_is_directory=True)
        self.assertIn("distinct", self.cli("selene", "prepare", check=False))
        self.assertIn("lowercase", self.cli("../talia", "prepare", check=False))
