"""Host-wiring provisioner: generated wrappers, runtime keys, and dry-run safety."""

import json
import sqlite3
import stat
import subprocess
import sys
import unittest
from datetime import datetime, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

import yaml

from scripts import golem
from scripts import golem_loop
from scripts.golem_loop_modules import reading

ROOT = golem.ROOT
BODY_CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


def _run(cmd, *, cwd=None, input_text=None, check=True, env=None):
    result = subprocess.run(
        cmd, cwd=cwd, input=input_text, text=True, capture_output=True, env=env,
    )
    if check and result.returncode != 0:
        raise AssertionError(
            f"command failed ({result.returncode}): {' '.join(map(str, cmd))}\n"
            f"stdout:\n{result.stdout}\nstderr:\n{result.stderr}"
        )
    return result


def _cli_loop(root, *args, payload=None):
    cmd = [sys.executable, str(ROOT / "scripts/run.py"), "golem", "loop", *args]
    result = _run(cmd, cwd=root, input_text=json.dumps(payload) if payload is not None else None)
    return json.loads(result.stdout)


def _wire(root, *extra, check=True):
    cmd = [
        sys.executable, str(ROOT / "scripts/run.py"), "host-wiring",
        "--root", str(root), "--character-id", "mira_vale", "--speaker-key", "Robert",
        *extra,
    ]
    result = _run(cmd, cwd=root, check=check)
    if not check:
        return result
    # run.py writes a launcher line to stderr; the provisioner JSON is stdout.
    return json.loads(result.stdout)


class HostWiringFixture(unittest.TestCase):
    def setUp(self):
        self.temp = TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.characters = self.root / "characters"
        self.card = ROOT / "Examples" / "characters" / "mira_vale.yaml"
        _cli_loop(self.root, "--characters-dir", "characters", "--character-id", "mira_vale",
                  "init", "--card", str(self.card), "--idle-seconds", "300")
        self.db = self.characters / "mira_vale" / "runtime.sqlite3"
        self.profile = self.db.parent
        self.chat = self.root / "mira_vale-chat"
        self.heartbeat = self.root / "heartbeat-mira_vale"

    def runtime(self):
        with sqlite3.connect(self.db) as connection:
            return json.loads(connection.execute("SELECT data FROM runtime WHERE id=1").fetchone()[0])

    def pending_count(self):
        with sqlite3.connect(self.db) as connection:
            return connection.execute("SELECT count(*) FROM events WHERE status='pending'").fetchone()[0]

    def event_count(self):
        with sqlite3.connect(self.db) as connection:
            return connection.execute("SELECT count(*) FROM events").fetchone()[0]


class TestProvision(HostWiringFixture):
    def test_dry_run_writes_nothing(self):
        before = self.db.read_bytes()
        result = _wire(self.root, "--dry-run")
        self.assertEqual(result["status"], "dry_run")
        self.assertFalse(self.chat.exists())
        self.assertFalse(self.heartbeat.exists())
        self.assertEqual(self.db.read_bytes(), before)

    def test_provision_writes_lock_safe_bundle(self):
        result = _wire(self.root, "--heartbeat-interval", "300")
        self.assertEqual(result["status"], "wired")
        self.assertFalse(result["initialized"])
        self.assertFalse(result["bound_context"])
        for name in ("common.sh", "state.sh", "say.sh", "resolve.sh", "status.sh", "queue.sh", "audit.sh"):
            path = self.chat / name
            self.assertTrue(path.is_file(), name)
            self.assertTrue(path.stat().st_mode & stat.S_IXUSR)
        for name in ("start.sh", "stop.sh", "status.sh", "tick.sh"):
            self.assertTrue((self.heartbeat / name).is_file(), name)
        host = yaml.safe_load((self.chat / "host.yaml").read_text())
        self.assertEqual(host["character_id"], "mira_vale")
        self.assertEqual(host["speaker_key"], "Robert")
        self.assertEqual(host["heartbeat_interval"], 300)
        self.assertNotIn("personality", host)
        common = (self.chat / "common.sh").read_text()
        self.assertIn("flock -x", common)
        self.assertIn("SIM_ROOT", common)
        self.assertIn("LOCK_FILE", common)

    def test_rerun_is_non_destructive(self):
        _wire(self.root)
        marker = self.chat / "world-poll.sh"
        marker.write_text("#!/bin/sh\necho '{\"tools\":[],\"observations\":[]}'\n")
        marker.chmod(0o755)
        first = (self.chat / "say.sh").read_text()
        _wire(self.root)
        self.assertEqual((self.chat / "say.sh").read_text(), first)
        self.assertTrue(marker.is_file())
        self.assertEqual(self.runtime()["character_id"], "mira_vale")

    def test_refuses_uninitialized_character(self):
        empty = Path(self.temp.name) / "empty-host"
        empty.mkdir()
        result = _wire(empty, check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("never runs init", result.stderr)
        self.assertFalse((empty / "characters" / "mira_vale" / "runtime.sqlite3").exists())

    def test_wiring_file_supplies_infrastructure_keys(self):
        wiring = self.root / "wiring.yaml"
        wiring.write_text(yaml.safe_dump({
            "character_id": "mira_vale",
            "root": str(self.root),
            "speaker_key": "Robert",
            "heartbeat_interval": 120,
            "adult_partners": ["Robert"],
        }))
        result = _run([
            sys.executable, str(ROOT / "scripts/run.py"), "host-wiring",
            "--wiring-file", str(wiring),
        ], cwd=self.root)
        payload = json.loads(result.stdout)
        self.assertEqual(payload["status"], "wired")
        self.assertEqual(self.runtime()["adult_partners"], ["Robert"])
        host = yaml.safe_load((self.chat / "host.yaml").read_text())
        self.assertEqual(host["heartbeat_interval"], 120)

    def test_bound_profile_requires_existing_context_and_wrappers_pass_it(self):
        guid = "2c353bbe-6e94-4db5-a566-efc544e4aab5"
        _cli_loop(self.root, "--characters-dir", "characters", "--character-id", "mira_vale",
                  "bind-context", guid)
        missing = _wire(self.root, check=False)
        self.assertNotEqual(missing.returncode, 0)
        self.assertIn("never runs bind-context", missing.stderr)
        context = self.root / "host-context" / "mira_vale" / "context.json"
        context.parent.mkdir(parents=True)
        context.write_text(json.dumps({"character_id": "mira_vale", "context_guid": guid}))
        result = _wire(self.root)
        self.assertTrue(result["files"])
        common = (self.chat / "common.sh").read_text()
        self.assertIn("REQUIRE_CONTEXT=1", common)
        self.assertIn(str(context), common)
        carried = json.loads(_run(["bash", str(self.chat / "state.sh")], cwd=self.root).stdout)
        self.assertIn("history", carried)

    def test_heartbeat_start_is_single_instance(self):
        _wire(self.root, "--heartbeat-interval", "30")
        start = _run(["bash", str(self.heartbeat / "start.sh")], cwd=self.root)
        self.assertIn("Started heartbeat", start.stdout)
        try:
            running = _run(["bash", str(self.heartbeat / "status.sh")], cwd=self.root)
            self.assertIn("running", running.stdout)
            again = _run(["bash", str(self.heartbeat / "start.sh")], cwd=self.root, check=False)
            self.assertNotEqual(again.returncode, 0)
            self.assertIn("already running", again.stderr)
        finally:
            _run(["bash", str(self.heartbeat / "stop.sh")], cwd=self.root)

    def test_heartbeat_stop_releases_instance_lock_and_children(self):
        _wire(self.root, "--heartbeat-interval", "30")
        _run(["bash", str(self.heartbeat / "start.sh")], cwd=self.root)
        try:
            pid = (self.heartbeat / "heartbeat.pid").read_text().strip()
            self.assertTrue(Path("/proc", pid).exists())
        finally:
            _run(["bash", str(self.heartbeat / "stop.sh")], cwd=self.root)
        # The loop and its child `sleep` are gone (a zombie entry in /proc is
        # fine — the sandbox init does not reap); the lock fd is closed.
        stat = Path("/proc", pid, "stat")
        if stat.exists():
            self.assertEqual(stat.read_text().split()[2], "Z", "heartbeat loop still running after stop")
        lock = self.heartbeat / "instance.lock"
        with open(lock, "rb") as fd:
            result = subprocess.run(["flock", "-n", str(fd.fileno()), "-c", "true"])
        self.assertEqual(result.returncode, 0, "instance.lock still held after stop")
        # A fresh start succeeds immediately instead of failing on the lock.
        again = _run(["bash", str(self.heartbeat / "start.sh")], cwd=self.root)
        self.assertIn("Started heartbeat", again.stdout)
        _run(["bash", str(self.heartbeat / "stop.sh")], cwd=self.root)


class TestRuntimeWiring(HostWiringFixture):
    def _configure_shelf(self):
        library = self.root / "library"
        library.mkdir()
        book = library / "tokens.txt"
        book.write_text(" ".join(f"w{i:03d}" for i in range(250)))
        settings = {
            "library_root": str(library),
            "books": [{"id": "tokens", "title": "Book of Tokens", "path": "tokens.txt", "chunk_words": 100}],
        }
        _cli_loop(self.root, "--db", str(self.db), "configure-reading", "-", payload=settings)
        with golem_loop.transaction(self.db) as connection:
            config = golem_loop.runtime_config(connection, "mira_vale")
            config["reading"]["progress"] = {"tokens": {"next_chunk": 2, "finished": False}}
            connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        return library

    def test_adult_partners_and_library_root_preserve_shelf_and_identity(self):
        library = self._configure_shelf()
        card_before = (self.profile / "character.yaml").read_bytes()
        log_before = (self.profile / "character_log.yaml").read_bytes()
        before = self.runtime()
        books_before = before["reading"]["books"]
        progress_before = before["reading"]["progress"]
        moved = self.root / "library-moved"
        library.rename(moved)
        result = _wire(self.root, "--library-root", str(moved), "--adult-partners", "Robert")
        self.assertEqual(result["runtime_updates"]["adult_partners"], ["Robert"])
        self.assertEqual(result["runtime_updates"]["library_root"], str(moved.resolve()))
        after = self.runtime()
        self.assertEqual(after["adult_partners"], ["Robert"])
        self.assertEqual(after["reading"]["library_root"], str(moved.resolve()))
        self.assertEqual(after["reading"]["books"], books_before)
        self.assertEqual(after["reading"]["progress"], progress_before)
        self.assertEqual((self.profile / "character.yaml").read_bytes(), card_before)
        self.assertEqual((self.profile / "character_log.yaml").read_bytes(), log_before)
        payload = reading.shelf_payload(after)
        self.assertTrue(payload["books"][0]["available"])
        self.assertEqual(payload["books"][0]["next_chunk"], 2)


class TestGeneratedWrappers(HostWiringFixture):
    def setUp(self):
        super().setUp()
        _wire(self.root, "--adult-partners", "Robert")

    def say(self, *args, check=True, input_text=None):
        return _run(["bash", str(self.chat / "say.sh"), *args], cwd=self.root,
                    check=check, input_text=input_text)

    def resolve(self, decision, check=True):
        path = self.root / "decision.json"
        path.write_text(json.dumps(decision))
        return _run(["bash", str(self.chat / "resolve.sh"), str(path)], cwd=self.root, check=check)

    def test_state_reports_carried_state_then_pending(self):
        carried = json.loads(_run(["bash", str(self.chat / "state.sh")], cwd=self.root).stdout)
        self.assertIn("history", carried)
        prepared = json.loads(self.say("--id", "room-1", "Hello from the harbor.").stdout)
        self.assertEqual(prepared["status"], "pending")
        pending = json.loads(_run(["bash", str(self.chat / "state.sh")], cwd=self.root).stdout)
        self.assertEqual(pending["event"]["id"], "room-1")

    def test_say_passes_host_metadata_and_validates_before_mutating(self):
        senses = json.dumps({"hearing": {"intensity": 40, "quality": "voice"}})
        roster = json.dumps(["mira_vale", "Robert"])
        prepared = json.loads(self.say(
            "--id", "voice-1", "--medium", "voice", "--senses", senses,
            "--depiction", "explicit", "--scene-characters", roster,
            "--note-host", "The speaker is on a live call.",
            "Can you hear me?",
        ).stdout)
        event = prepared["request"]["event"] if "request" in prepared else prepared["event"]
        # Compact prepare keeps the event on the request.
        if "request" in prepared:
            event = prepared["request"].get("event") or event
        pending = json.loads(_run(["bash", str(self.chat / "state.sh")], cwd=self.root).stdout)
        stored = pending["event"]
        self.assertEqual(stored["medium"], "voice")
        self.assertEqual(stored["scene_characters"], ["mira_vale", "Robert"])
        self.assertEqual(stored["relationship_target"], "Robert")
        self.assertEqual(stored["host_notes"], "The speaker is on a live call.")
        self.assertEqual(stored["stimulus"]["senses"]["hearing"]["quality"], "voice")
        with sqlite3.connect(self.db) as connection:
            raw = json.loads(connection.execute(
                "SELECT input FROM events WHERE id='voice-1'"
            ).fetchone()[0])
        self.assertEqual(raw["depiction"], "explicit")
        self.assertEqual(pending["app_render"]["depiction"], "explicit")

        before_events = self.event_count()
        bad = self.say("--id", "bad-1", "--depiction", "nsfw", "Nope.", check=False)
        self.assertNotEqual(bad.returncode, 0)
        self.assertEqual(self.event_count(), before_events)
        self.assertEqual(self.pending_count(), 1)

        blocked = self.say("--id", "room-2", "Second turn.", check=False)
        self.assertNotEqual(blocked.returncode, 0)
        self.assertIn("pending turn", blocked.stderr)

    def test_resolve_surfaces_validation_errors_and_body_warnings(self):
        self.say("--id", "room-1", "Hello.")
        bad = self.resolve({
            "id": "room-1", "character_id": "mira_vale", "body_check": BODY_CHECK,
            "appraisal": {"unknown_signal": 50},
        }, check=False)
        self.assertNotEqual(bad.returncode, 0)
        self.assertIn("Appraisal", bad.stderr)
        self.assertNotIn("database is locked", bad.stderr)
        self.assertEqual(self.pending_count(), 1)

        warned = json.loads(self.resolve({
            "id": "room-1", "character_id": "mira_vale", "body_check": BODY_CHECK,
            "reply": "Hello.",
            "experience": {"stimulus": {"thermal_contact": "warm", "tactile_contact": -5}},
        }).stdout)
        warnings = " ".join(warned.get("body_feedback_warnings", []))
        self.assertIn("thermal_contact", warnings)
        self.assertIn("tactile_contact", warnings)
        self.assertEqual(self.pending_count(), 0)

    def test_audit_reports_channel_utilization(self):
        self.say("--id", "room-1", "Hello.")
        self.resolve({
            "id": "room-1", "character_id": "mira_vale", "body_check": BODY_CHECK,
            "reply": "Hello.", "appraisal": {"interest": 40},
        })
        report = json.loads(_run(["bash", str(self.chat / "audit.sh")], cwd=self.root).stdout)
        channels = {row["channel"]: row["filed"] for row in report["channels"]}
        self.assertGreaterEqual(report["resolved_turns"], 1)
        self.assertGreaterEqual(channels["appraisal"], 1)
        self.assertGreaterEqual(channels["reply"], 1)
        self.assertEqual(channels["relationship_change"], 0)
        self.assertIn("activity", channels)
        self.assertIn("dream", channels)
        self.assertIn("notebook", channels)

    def test_queue_and_status_helpers(self):
        status = json.loads(_run(["bash", str(self.chat / "status.sh")], cwd=self.root).stdout)
        self.assertIn("history", status)
        queue = json.loads(_run(["bash", str(self.chat / "queue.sh")], cwd=self.root).stdout)
        self.assertIn("queued", queue)
        self.assertIsNone(queue["pending"])


class TestHeartbeatTick(HostWiringFixture):
    def test_tick_prepares_with_world_inventory_and_never_resolves(self):
        poll = self.root / "world-poll.sh"
        poll.write_text(
            "#!/usr/bin/env bash\n"
            "echo '{\"tools\":[{\"id\":\"lamp\",\"branch\":\"read\",\"description\":\"Turn on the lamp\"}],"
            "\"observations\":[\"rain outside\"]}'\n"
        )
        poll.chmod(0o755)
        _wire(self.root, "--world-poll", str(poll))
        _cli_loop(self.root, "--db", str(self.db), "enqueue", "-",
                  payload={"id": "due-1", "kind": "world",
                           "at": datetime.now(timezone.utc).isoformat()})
        result = json.loads(_run(["bash", str(self.heartbeat / "tick.sh")], cwd=self.root).stdout)
        self.assertEqual(result["status"], "pending")
        pending = _cli_loop(self.root, "--db", str(self.db), "pending")
        self.assertEqual(pending["event"]["id"], "due-1")
        self.assertEqual(pending["world"]["tools"][0]["id"], "lamp")
        # A second tick leaves the pending turn unresolved.
        again = json.loads(_run(["bash", str(self.heartbeat / "tick.sh")], cwd=self.root).stdout)
        self.assertEqual(again.get("reason"), "pending_decision")
        self.assertEqual(self.pending_count(), 1)

    def test_tick_falls_back_when_world_poll_is_absent(self):
        _wire(self.root)
        _cli_loop(self.root, "--db", str(self.db), "enqueue", "-",
                  payload={"id": "due-2", "kind": "world",
                           "at": datetime.now(timezone.utc).isoformat()})
        result = json.loads(_run(["bash", str(self.heartbeat / "tick.sh")], cwd=self.root).stdout)
        self.assertEqual(result["status"], "pending")
        pending = _cli_loop(self.root, "--db", str(self.db), "pending")
        self.assertEqual(pending["event"]["id"], "due-2")
        self.assertNotIn("world", pending)


if __name__ == "__main__":
    unittest.main()
