"""Portable contract examples plus the real host, CLI and persistence boundaries."""
import json
import sqlite3
import subprocess
import sys
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem_loop as loop
from golem_loop_modules import executive


class ExecutiveTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.db = root / "body.sqlite3"
        card = root / "card.yaml"
        card.write_text("name: Mira\n", encoding="utf-8")
        now = datetime.now(timezone.utc) - timedelta(seconds=2)
        loop.initialize_character(self.db, card, history_at=now.isoformat())
        self.event = dict(id="visitor", at=now.isoformat(), kind="incoming", context="Hi")

    def cli(self, *args, data=None, fail=False):
        cmd = [sys.executable, str(Path(loop.__file__).with_name("run.py")), "golem", "loop", "--db", str(self.db), *args]
        proc = subprocess.run(cmd, input=json.dumps(data), text=True, capture_output=True)
        if fail:
            self.assertNotEqual(proc.returncode, 0)
            return proc.stderr
        self.assertEqual(proc.returncode, 0, proc.stderr)
        return json.loads(proc.stdout)

    def test_portable_examples(self):
        path = Path(__file__).parent / "fixtures" / "executive-v2.json"
        for case in json.loads(path.read_text(encoding="utf-8")):
            with self.subTest(case=case["name"]):
                if case.get("reject"):
                    with self.assertRaises(ValueError):
                        executive.normalize(case["raw"], {"id": "e"}, None)
                else:
                    self.assertEqual(executive.normalize(case["raw"], {"id": "e"}, None),
                                     {"id": "e", **case["choice"]})

    def test_cli_stale_receipt_replay_and_restart(self):
        prepared = self.cli("prepare", "--executive", "--event", "-", data=self.event)
        self.assertEqual(self.cli("prepare")["receipt"], prepared["receipt"])
        self.assertNotIn("id", prepared["request"]["event"])
        self.assertNotIn("nonce", json.dumps(prepared["request"]))
        receipt = prepared["receipt"]
        answer = {"receipt": receipt, "decision": {"says": "Hello", "feels": "uncertain"}}
        wrong = {**answer, "receipt": {**receipt, "nonce": "expired"}}
        self.assertIn("receipt", self.cli("resolve", "-", data=wrong, fail=True))
        self.assertIn("receipt", self.cli("resolve", "-", data={"id": "visitor"}, fail=True))
        self.assertEqual(self.cli("resolve", "-", "--receipt", data=answer)["reply"], "Hello")
        self.assertFalse(self.cli("resolve", "-", data=answer)["resolved"])
        with loop.transaction(self.db) as conn:
            self.assertEqual(loop.runtime_config(conn)["body_check_stats"]["turns"], 1)

    def test_offline_and_interrupted_then_resume(self):
        self.assertEqual(loop.wake_character(self.db, None, executive_mode=True)["events"], [])
        pending = loop.wake_character(self.db, None, event=self.event, executive_mode=True)
        self.assertEqual(pending["status"], "pending")
        with self.assertRaises(ValueError):
            loop.wake_character(self.db, lambda _: '{"says":"truncated')
        def decide(view):
            self.assertEqual(view["event"]["context"], "Hi")
            with sqlite3.connect(self.db, timeout=0) as conn:
                conn.execute("BEGIN IMMEDIATE")
            return {"silence": True}
        result = loop.wake_character(self.db, decide)["events"][0]
        self.assertNotIn("reply", result)
        self.assertEqual(result["body_check_stats"]["unknown_ate"], 1)
        self.assertEqual(result["body_check_stats"]["all_quiet"], 0)
        replay = loop.wake_character(self.db, lambda _: self.fail(), event=self.event)
        self.assertFalse(replay["events"][0]["resolved"])

    def test_sparse_evidence_and_contradictions(self):
        for bad in ({"ate": 1}, {"slept": True}, {"sensation": "felt"}, {"ate": None}):
            with self.subTest(report=bad), self.assertRaises(ValueError):
                loop.wake_character(self.db, lambda _: {"says": "Hi", "body_check": bad},
                                    event=self.event, executive_mode=True)
        result = loop.wake_character(self.db, lambda _: {"says": "I ate.", "body_check": {"ate": False}})
        stats = result["events"][0]["body_check_stats"]
        self.assertEqual(stats["ate"], 0)
        self.assertNotIn("unknown_ate", stats)
        self.assertEqual(stats["unknown_slept"], 1)

    def test_budget_and_split(self):
        def callback(view):
            self.assertIn("identity_anchor", view["static_prefix"])
            self.assertIn("hard_bans", view["dynamic_turn"]["constraints"])
            self.assertLessEqual(executive.size(view), 6000)
            return {"says": "Hi"}
        callback.capabilities = {"split_cache": True, "max_request_bytes": 6000}
        with self.assertRaisesRegex(ValueError, "Mandatory"):
            loop.wake_character(self.db, callback, event=self.event, executive_mode=True, max_request_bytes=20)
        self.assertTrue(loop.wake_character(self.db, callback)["events"][0]["resolved"])

    def test_legacy_stays_strict(self):
        with self.assertRaisesRegex(ValueError, "body_check"):
            loop.wake_character(self.db, lambda _: {"id": "visitor", "reply": "Hi"}, event=self.event)
        req = self.cli("prepare", "--executive")
        self.assertNotIn("receipt", req)
        self.assertEqual(req["request"]["event"]["id"], "visitor")

    def test_body_report_never_implies_consent_to_an_action(self):
        with self.assertRaises(ValueError):
            loop.wake_character(self.db, lambda _: {"behavior": {"choice": "select", "branch": "contact"}},
                                event=self.event, executive_mode=True)
        self.assertEqual(self.cli("prepare")["status"], "pending")

    def test_bounded_repair_and_private_continuity(self):
        calls = []
        def host(view):
            calls.append(view)
            if len(calls) == 1:
                return '[Think]private[/Think]{"says":"oops'
            return {"says": "Hello", "feels": "hopeful"}
        host.capabilities = {"format_retries": 1}
        reply = loop.wake_character(self.db, host, event=self.event, executive_mode=True)
        self.assertEqual(len(calls), 2)
        self.assertIn("Previous format invalid", calls[1]["response"])
        self.assertNotIn("oops", json.dumps(calls[1]))
        self.assertNotIn("hopeful", json.dumps(reply))
        next_event = {**self.event, "id": "next", "at": datetime.now(timezone.utc).isoformat()}
        loop.wake_character(self.db, host, event=next_event, executive_mode=True)
        self.assertEqual(calls[-1]["attention"]["prior_feeling"], "hopeful")
        self.assertEqual(len(calls), 3)

    def test_unchanged_idle_reconsiders_after_three_skips(self):
        statuses = []
        start = datetime.now(timezone.utc)
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            config.update(idle_at=start.timestamp(), idle_seconds=60)
            for i in range(5):
                now = start + timedelta(seconds=i * 61)
                statuses.append(loop.advance(conn, config, now, executive_mode=True)["status"])
                req = loop.pending_request(conn)
                if req:
                    receipt = req["executive_receipt"]
                    choice = executive.normalize({"silence": True}, receipt, None)
                    loop.resolve(conn, choice, config["history"], now, receipt=receipt)
                config = loop.runtime_config(conn)
            self.assertEqual(statuses, ["pending", "idle", "idle", "idle", "pending"])
            self.assertEqual(config["body_check_stats"]["turns"], 2)

    def test_recall_deduplication_and_budget(self):
        loop.wake_character(self.db, None, event=self.event, executive_mode=True)
        with loop.transaction(self.db) as conn:
            request = loop.pending_request(conn)
        request["recalled_memories"] = [{"id": name, "summary": name} for name in ("a", "a", "b", "b")]
        request["pressing_needs"] = [{"need": "hunger"}]
        view = executive.perception(request)
        self.assertEqual(view["attention"]["most_relevant"]["id"], "a")
        self.assertEqual([m["id"] for m in view["memories"]], ["b"])
        small = executive.perception(request, budget=executive.size(view) - 1)
        self.assertEqual(small["constraints"]["pressing_needs"], request["pressing_needs"])
        self.assertLess(executive.size(small), executive.size(view))

    def test_sleep_completion_advances_without_inference(self):
        with loop.transaction(self.db) as conn:
            now = datetime.now(timezone.utc)
            config = loop.runtime_config(conn)
            loop.enqueue(conn, self.event, config["history"], now)
            loop.advance(conn, config, now, executive_mode=True)
            receipt = loop.pending_request(conn)["executive_receipt"]
            choice = executive.normalize({"activity": {
                "op": "start", "id": "nap", "kind": "sleep", "state": "sleeping", "duration_seconds": 600,
            }}, receipt, None)
            loop.resolve(conn, choice, config["history"], now, receipt=receipt)
            result = loop.advance(conn, loop.runtime_config(conn), now + timedelta(minutes=11),
                                  executive_mode=True)
            self.assertEqual(result["status"], "woke")
            self.assertEqual(loop.runtime_config(conn)["history"]["activity"], "awake")
            self.assertIsNone(loop.pending_request(conn))

    def test_retry_ceiling_and_invalid_action_rollback(self):
        calls = []
        def host(view):
            calls.append(view)
            return '{"says":"cut off'
        host.capabilities = {"format_retries": 2}
        with self.assertRaises(ValueError):
            loop.wake_character(self.db, host, event=self.event, executive_mode=True)
        self.assertEqual(len(calls), 3)
        with self.assertRaisesRegex(ValueError, "contradicts"):
            loop.wake_character(self.db, lambda _: {
                "says": "Thanks", "body_check": {"ate": False},
                "experience": {"stimulus": {"food_intake": 10}},
            })
        with loop.transaction(self.db) as conn:
            self.assertEqual(loop.pending_request(conn)["event"]["id"], "visitor")
            self.assertNotIn("body_check_stats", loop.runtime_config(conn))
