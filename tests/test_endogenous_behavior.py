import json
import unittest
from argparse import Namespace
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem_loop as loop, relationship_memory
from scripts.golem_loop_modules import behavior, drives

BODY_CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


class TestEndogenousBehavior(unittest.TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.start = datetime.now(timezone.utc) - timedelta(minutes=5)
        self.card = self.root / "card.yaml"
        self.card.write_text("name: Mira\n", encoding="utf-8")
        self.db = self.root / "mira.sqlite3"
        loop.initialize_character(self.db, self.card, character_id="mira", history_at=self.start.isoformat())
        self.settings = {"interval_seconds": 3600, "capabilities": ["read", "write"],
                         "contacts": {"ari": {"channel": "room"}, "bea": {"channel": "room"}}}
        self.configure()

    def configure(self, **overrides):
        with loop.transaction(self.db) as conn:
            behavior.configure(conn, loop.runtime_config(conn), {**self.settings, **overrides}, self.start)

    def operation(self, command, **kwargs):
        return loop.execute(self.db, Namespace(command=command, **kwargs))

    def resolve(self, request, **decision):
        return {"id": request["event"]["id"], "character_id": "mira", "body_check": BODY_CHECK, **decision}

    def event(self, ident, seconds, **values):
        return {"id": ident, "kind": "world", "at": (self.start + timedelta(seconds=seconds)).isoformat(), **values}

    def turn(self, event, decide, **kwargs):
        return loop.wake_character(self.db, lambda req: self.resolve(req, **decide(req)),
                                   event=event, max_events=1, **kwargs)["events"][0]

    def status(self):
        return self.operation("status")["history"]

    def test_behavior_is_on_by_default_for_character_id_profiles(self):
        # A fresh character-ID profile gets the loop without any configure call.
        fresh_card = self.root / "nova.yaml"
        fresh_card.write_text("name: Nova\n", encoding="utf-8")
        fresh = self.root / "nova.sqlite3"
        loop.initialize_character(fresh, fresh_card, character_id="nova", history_at=self.start.isoformat())
        with loop.transaction(fresh) as conn:
            config = loop.runtime_config(conn)
        self.assertEqual(config["behavior_settings"],
                         {"interval_seconds": 3600,
                          "capabilities": sorted(set(behavior.BASE) - {"contact"}),
                          "contacts": {}})
        self.assertGreater(config["behavior_due_at"], self.start.timestamp())

        seen = []
        loop.wake_character(fresh, lambda req: seen.append(req) or {
            "id": req["event"]["id"], "character_id": "nova", "body_check": BODY_CHECK,
        }, event={"id": "hi", "kind": "incoming", "text": "Hi.",
                  "at": self.start.isoformat()}, max_events=1)
        self.assertIn("behavior_context", seen[0])
        self.assertIn("possibilities", seen[0]["behavior_context"])

        # Explicit disable turns the loop and the packet field off.
        self.configure(enabled=False)
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
        self.assertNotIn("behavior_settings", config)
        self.assertNotIn("behavior_due_at", config)

        def check_off(request):
            self.assertNotIn("behavior_context", request)
            return self.resolve(request)

        self.turn(self.event("off", 1, kind="incoming", text="Still there?"), check_off)

    def test_behavior_context_carries_relational_standing(self):
        with loop.transaction(self.db) as conn:
            relationship_memory.apply_change(
                conn, {"target": "ari", "delta": {"emotional_safety": 82, "resentment_friction": 10}},
                self.start.isoformat(), {}, speaker="ari")

        def check(request):
            bond = request["behavior_context"]["relational_context"]["ari"]
            self.assertEqual(bond["emotional_safety"], 82)
            self.assertEqual(bond["resentment_friction"], 10)
            return {"behavior": {"choice": "inactive"}}

        self.turn(self.event("bond", 0, kind="incoming", text="Hi.", relationship_target="ari"), check)

    def test_migrate_command_applies_and_reports_defaults(self):
        result = self.operation("migrate")
        self.assertIn("migrate", result)
        self.assertEqual(result["migrate"]["behavior_settings"]["interval_seconds"], 3600)
        self.assertIn("episode_terms", result["migrate"])
        self.assertIn("memory_terms", result["migrate"])
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
        self.assertIn("behavior_settings", config)

    def test_incoming_input_takes_precedence_over_overdue_timer_and_offline_ticks_coalesce(self):
        self.configure(interval_seconds=30)
        first = self.event("earlier", 20, kind="incoming", text="Morning.")
        second = self.event("later", 40, kind="incoming", text="Still there?")
        self.turn(first, lambda _: {})
        seen = []

        def answer(request):
            seen.append(request["event"])
            # The overdue timer (due at +30) must not preempt the user's message.
            self.assertEqual(request["event"]["id"], "later")
            return {"reply": "Yes, I'm here."}

        result = self.turn(second, answer)
        self.assertEqual(result["reply"], "Yes, I'm here.")
        self.assertEqual(self.status()["last_event_at"], second["at"])

        # The overdue timer fires on the following wake, coalesced into one turn.
        def decide(request):
            seen.append(request["event"])
            self.assertEqual(request["event"]["what_this_turn_is"], "This is your own time, and a moment has come to decide whether you want to do anything with it. Doing nothing is a real choice.")
            self.assertIn("possibilities", request["behavior_context"])
            return {"behavior": {"choice": "inactive", "reason": "She wants a quiet moment."}}

        result = loop.wake_character(self.db, lambda req: self.resolve(req, **decide(req)), max_events=1)["events"][0]
        self.assertNotIn("reply", result)
        self.assertEqual([e["id"] for e in seen], ["later", seen[1]["id"]])
        with loop.transaction(self.db) as conn:
            rows = conn.execute("SELECT id, status FROM events ORDER BY due, rowid").fetchall()
            self.assertEqual({row["status"] for row in rows}, {"resolved"})
            self.assertEqual(sum(row["id"].startswith("idle:") for row in rows), 1)
        metrics = self.operation("behavior-metrics")
        self.assertEqual(metrics["timer_evaluations"], 1)
        self.assertEqual(metrics["inactive_evaluations"], 1)

    def test_wake_status_checks_due_work_without_preparing_or_changing_the_body(self):
        self.configure(interval_seconds=600)
        future = self.event("appointment", 450, kind="plan")
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            loop.enqueue(conn, future, config["history"], self.start)
            before = conn.execute("SELECT data FROM runtime").fetchone()[0]
        idle = loop.check_character_wake(self.db, character_id="mira")
        self.assertEqual(idle, {"status": "idle", "wake": False, "delivery_due": False,
                                "next_wake_at": future["at"]})
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            loop.enqueue(conn, self.event("alarm", 60), config["history"], self.start)
        ready = loop.check_character_wake(self.db, character_id="mira")
        self.assertEqual(ready, {"status": "ready", "wake": True, "reason": "scheduled_event", "delivery_due": False})
        with loop.transaction(self.db) as conn:
            self.assertEqual(conn.execute("SELECT data FROM runtime").fetchone()[0], before)
            self.assertEqual(conn.execute("SELECT status FROM events WHERE id='alarm'").fetchone()[0], "queued")
            loop.advance(conn, loop.runtime_config(conn), self.start + timedelta(seconds=60))
        self.assertEqual(loop.check_character_wake(self.db, character_id="mira")["reason"], "pending_decision")
        with self.assertRaisesRegex(ValueError, "Character ID does not match"):
            loop.check_character_wake(self.db, character_id="rowan")

    def test_private_acquisition_and_refusal_survive_restart(self):
        incoming = {"kind": "incoming", "relationship_target": "ari", "request_id": "company"}
        self.turn(self.event("request", 0, text="Come sit with me.", **incoming), lambda _: {
            "behavior": {"choice": "refuse", "reason": "She wants time to finish drafting.",
                         "discovery": {"id": "poetry", "parent": "write", "description": "Try writing a poem.",
                                       "capability": "write"}},
            "experience": {"stimulus": {"emotions": {"anger": 70}}},
        })

        def continue_work(request):
            self.assertIn("You refused", request["behavior_context"]["what_you_decided_about_this_before"])
            self.assertGreater(request["emotions"]["anger"], 0)
            self.assertTrue(request["behavior_context"]["possibilities_you_discovered"][0]["available"])
            return {"behavior": {"choice": "select", "branch": "poetry"}, "action": "Writes a line."}

        result = self.turn(self.event("again", 1, text="Sit with me?", **incoming), continue_work)
        self.assertNotIn("reply", result)

        def revise(request):
            self.assertIn("You refused", request["behavior_context"]["what_you_decided_about_this_before"])
            return {"behavior": {"choice": "inactive", "request_choice": "accept"}, "reply": "I can sit now."}

        result = self.turn(self.event("changed", 2, text="There is room now.", **incoming), revise)
        self.assertEqual(result["reply"], "I can sit now.")
        with loop.transaction(self.db) as conn:
            self.assertEqual(conn.execute("SELECT choice FROM behavior_requests").fetchone()[0], "accept")
            self.assertEqual(conn.execute("SELECT event_id FROM behavior_branches").fetchone()[0], "request")

    def test_outbound_contact_is_a_private_choice_and_a_single_public_dispatch(self):
        self.configure(interval_seconds=30)
        self.assertEqual(loop.check_character_wake(self.db, character_id="mira")["reason"], "behavior_timer")

        def decide(request):
            self.assertEqual(request["event"]["what_this_turn_is"], "This is your own time, and a moment has come to decide whether you want to do anything with it. Doing nothing is a real choice.")
            return self.resolve(request, behavior={
                "choice": "select", "branch": "contact", "recipient": "ari",
                "message": "Want to sit with me?", "reason": "She misses him.",
            })

        result = loop.wake_character(self.db, decide, max_events=1)["events"][0]
        self.assertEqual(result["behavior_status"], "pending")
        self.assertNotIn("reply", result)
        readiness = loop.check_character_wake(self.db, character_id="mira")
        self.assertTrue(readiness["delivery_due"])
        self.assertFalse(readiness["wake"])
        with ThreadPoolExecutor(2) as pool:
            receipts = list(pool.map(lambda _: self.operation("behavior-claim")["delivery"], range(2)))
        delivery, = [receipt for receipt in receipts if receipt]
        self.assertEqual(delivery, {"id": f"mira:{result['id']}", "recipient": "ari",
                                    "channel": "room", "message": "Want to sit with me?"})
        self.assertEqual(self.operation("behavior-deliveries"), {"deliveries": [{
            "id": delivery["id"], "recipient": "ari", "status": "in_flight",
        }]})
        confirmation = self.root / "confirmation.json"
        confirmation.write_text(json.dumps({"id": delivery["id"], "status": "sent"}))
        self.assertEqual(self.operation("behavior-result", result=confirmation),
                         self.operation("behavior-result", result=confirmation))
        self.assertEqual(self.operation("behavior-claim"), {"delivery": None})
        self.assertFalse(loop.check_character_wake(self.db, character_id="mira")["delivery_due"])
        with loop.transaction(self.db) as conn:
            saved = json.loads(conn.execute("SELECT decision FROM events").fetchone()[0])
            self.assertEqual(saved["behavior"]["reason"], "She misses him.")
        selection, = self.operation("timeline", limit=1)
        self.assertEqual(selection["behavior_resolution"]["delivery_status"], "sent")

        def answer(request):
            self.assertEqual(request["event"]["related_delivery_id"], delivery["id"])
            self.assertEqual(request["event"]["text"], "Not now.")
            self.assertIn("put off what you reached out with", request["event"]["how_they_answered_you"])
            return {"behavior": {"choice": "defer", "reason": "Give him space."}}

        self.turn({"id": "response", "kind": "incoming", "relationship_target": "ari",
                   "text": "Not now.", "related_delivery_id": delivery["id"], "interpersonal_response": "deferred"}, answer)

    def test_unavailable_contact_preserves_choice_and_no_delivery(self):
        event = self.event("missing", 0)

        def decide(_):
            return {"behavior": {"choice": "select", "branch": "contact", "recipient": "unavailable",
                                 "message": "Want to sit with me?", "reason": "She misses him."}}

        result = self.turn(event, decide)
        self.assertEqual(result["behavior_status"], "unavailable")
        self.assertEqual(self.operation("behavior-claim"), {"delivery": None})
        episode = self.operation("timeline", limit=10)[0]
        self.assertEqual(episode["decision"]["behavior"]["choice"], "select")
        self.assertEqual(episode["behavior_resolution"]["status"], "unavailable")

    def test_quiet_hours_apply_again_when_claiming_an_accepted_message(self):
        self.turn(self.event("outbound", 0), lambda _: {"behavior": {
            "choice": "select", "branch": "contact", "recipient": "ari", "message": "Are you home?",
        }})
        hour = datetime.now(timezone.utc).hour
        self.configure(contacts={"ari": {"channel": "room", "quiet_utc": [hour, (hour + 2) % 24]}})
        self.assertEqual(self.operation("behavior-claim"), {"delivery": None})
        self.assertEqual(self.operation("behavior-metrics")["delivery_statuses"], {"blocked": 1})

    def test_contact_waits_when_a_previous_attempt_is_unconfirmed(self):
        def select(_):
            return {"behavior": {"choice": "select", "branch": "contact", "recipient": "ari",
                                 "message": "Are you home?"}}

        self.turn(self.event("first-contact", 0), select)
        self.assertEqual(self.turn(self.event("second-contact", 1), select)["behavior_status"], "blocked")
        delivery = self.operation("behavior-claim")["delivery"]
        confirmation = self.root / "confirmation.json"
        confirmation.write_text(json.dumps({"id": delivery["id"], "status": "unknown"}))
        self.operation("behavior-result", result=confirmation)
        self.assertEqual(self.turn(self.event("third-contact", 2), select)["behavior_status"], "blocked")
        self.assertEqual(self.operation("behavior-claim"), {"delivery": None})
        self.assertEqual(self.operation("behavior-deliveries")["deliveries"][0]["status"], "unknown")

    def test_unavailable_behavior_cannot_apply_its_claimed_outcome(self):
        before = 40
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            config["history"]["hunger"] = before
            conn.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        result = self.turn(self.event("cook", 0), lambda _: {
            "behavior": {"choice": "select", "branch": "eat", "reason": "She wants soup."},
            "outcome": "Ate soup.", "reply": "I finished the soup.",
            "body_check": {**BODY_CHECK, "ate": True}, "experience": {"stimulus": {"food_intake": 30}},
        })
        self.assertEqual(result["behavior_status"], "unavailable")
        self.assertNotIn("reply", result)
        self.assertEqual(self.status()["hunger"], before)
        retry = loop.wake_character(self.db, lambda _: self.fail("Expected a receipt"), event=self.event("cook", 0))
        self.assertNotIn("reply", retry["events"][0])

    def test_sustained_inactive_evaluations_remain_bounded(self):
        self.configure(interval_seconds=900)
        for slot in range(1, 97):
            at = self.start + timedelta(seconds=900 * slot)
            with loop.transaction(self.db) as conn:
                config = loop.runtime_config(conn)
                self.assertEqual(loop.advance(conn, config, at)["status"], "pending")
                request = loop.pending_request(conn)
                decision = self.resolve(request, behavior={"choice": "inactive"})
                if request.get("pressing_needs"):
                    decision["need_deferral"] = [{"need": item["need"], "reason": "Wait until ready."}
                                                 for item in request["pressing_needs"]]
                loop.resolve(conn, decision, request["tick"]["next_history"], at)
                self.assertEqual(loop.advance(conn, loop.runtime_config(conn), at), {"status": "idle"})
        metrics = self.operation("behavior-metrics")
        self.assertEqual(metrics["timer_evaluations"], 96)
        self.assertEqual(metrics["resolved_evaluations"], 96)
        self.assertEqual(metrics["inactive_evaluations"], 96)
        self.assertEqual(metrics["delivery_statuses"], {})

    def test_empty_presentation_resolves_as_a_silent_autonomous_choice(self):
        self.configure(interval_seconds=30)
        event, = loop.wake_character(self.db, lambda req: self.resolve(
            req, behavior={"choice": "inactive"}, presentation={"feels": " "},
        ), max_events=1)["events"]
        self.assertEqual(event["behavior_status"], "inactive")
        self.assertNotIn("reply", event)
        with loop.transaction(self.db) as conn:
            self.assertNotIn("reply", loop.completed_event(conn, event["id"]))
            # Older renderers stored an empty reply alongside the presentation.
            conn.execute("UPDATE events SET decision=json_set(decision, '$.reply', '') WHERE id=?", (event["id"],))
            decision = self.resolve({"event": {"id": event["id"]}}, behavior={"choice": "inactive"},
                                    presentation={"feels": " "})
            self.assertFalse(loop.resolve(conn, decision, loop.runtime_config(conn)["history"], self.start)["resolved"])

    def test_pressing_hunger_allows_a_timed_meal_until_its_intake_is_due(self):
        self.configure(interval_seconds=30)
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            config["history"]["hunger"] = 65
            conn.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
            at = self.start + timedelta(seconds=30)
            loop.advance(conn, config, at)
            request = loop.pending_request(conn)
            self.assertEqual(request["pressing_needs"][0]["need"], "hunger")
            loop.resolve(conn, self.resolve(request, activity={
                "op": "start", "id": "meal", "kind": "meal", "state": "awake", "duration_seconds": 90,
                "data": {"effects": {"food_intake": 20}},
            }), request["tick"]["next_history"], at)
            self.assertGreater(loop.runtime_config(conn)["history"]["hunger"], 65)

            due = at + timedelta(seconds=90)
            loop.advance(conn, loop.runtime_config(conn), due)
            request = loop.pending_request(conn)
            self.assertEqual(request["event"]["activity_due"], "meal")
            loop.resolve(conn, self.resolve(request, activity={"op": "complete", "id": "meal"},
                         body_check={**BODY_CHECK, "ate": True}), request["tick"]["next_history"], due)
            self.assertLess(loop.runtime_config(conn)["history"]["hunger"], 46)

    def test_world_action_uses_a_live_host_tool_and_records_the_verified_effect(self):
        self.configure(interval_seconds=30)
        inventory = {"tools": [{"id": "draft", "branch": "write", "description": "Save a private draft"}],
                     "observations": ["The private notebook is available."]}
        inventory_path = self.root / "world.json"
        inventory_path.write_text(json.dumps(inventory))

        def choose(request):
            self.assertEqual(request["world"], inventory)
            self.assertNotIn("text", request["event"])
            return self.resolve(request, behavior={"choice": "select", "branch": "write",
                                "tool_call": {"id": "draft", "arguments": {"text": "A rough verse."}}})

        event, = loop.wake_character(self.db, choose, max_events=1, world_snapshot=inventory)["events"]
        self.assertEqual(event["behavior_status"], "tool_pending")
        self.assertNotIn("reply", event)
        self.assertTrue(loop.check_character_wake(self.db, character_id="mira")["world_action_due"])
        self.assertEqual(self.operation("behavior-metrics")["applied_actions"], 0)
        with ThreadPoolExecutor(2) as executor:
            claims = list(executor.map(lambda _: self.operation("world-claim", inventory=inventory_path)["action"], range(2)))
        action, = [claim for claim in claims if claim]
        self.assertEqual(action["tool"], "draft")
        artifact = self.root / "draft.md"
        artifact.write_text(action["arguments"]["text"])
        self.assertEqual(artifact.read_text(), "A rough verse.")
        result_path = self.root / "receipt.json"
        result_path.write_text(json.dumps({"id": action["id"], "status": "completed", "result": "Saved draft.md."}))
        self.assertEqual(self.operation("world-result", result=result_path), self.operation("world-result", result=result_path))
        self.assertEqual(self.operation("behavior-metrics")["applied_actions"], 1)
        self.assertEqual(self.operation("world-actions")["actions"], [])
        self.assertEqual(loop.check_character_wake(self.db, character_id="mira")["reason"], "scheduled_event")
        with loop.transaction(self.db) as conn:
            receipt, = conn.execute("SELECT id FROM events WHERE status='queued'").fetchall()
            self.assertTrue(receipt["id"].startswith("world-result:"))

        def resolve_next(request):
            self.assertEqual(request["recent"][-1]["observed_world_result"], "Saved draft.md.")
            self.assertEqual(request["event"]["observed_world_change"]["observed_world_result"], "Saved draft.md.")
            self.assertNotIn("A rough verse.", json.dumps(request))
            return choose(request)

        event, = loop.wake_character(self.db, resolve_next, max_events=1, world_snapshot=inventory)["events"]
        inventory_path.write_text('{"tools": []}')
        self.assertIsNone(self.operation("world-claim", inventory=inventory_path)["action"])
        entry, = self.operation("timeline", limit=1)
        self.assertEqual(entry["behavior_resolution"]["status"], "unavailable")
        self.assertEqual(self.operation("behavior-metrics")["applied_actions"], 1)

        with loop.transaction(self.db) as conn:
            now = datetime.now(timezone.utc)
            loop.advance(conn, loop.runtime_config(conn), now)
            receipt = loop.pending_request(conn)
            self.assertEqual(receipt["event"]["world_result"]["status"], "unavailable")
            loop.resolve(conn, self.resolve(receipt), receipt["tick"]["next_history"], now)
            later = datetime.now(timezone.utc) + timedelta(hours=3)
            loop.advance(conn, loop.runtime_config(conn), later)
            packet = loop.decision_context(loop.pending_request(conn))
            self.assertEqual(packet["recent"], [])
            self.assertIn("Saved draft.md.", [item.get("observed_world_result") for item in packet["world"]["results"]])

    def test_environment_change_can_start_work_between_clock_evaluations(self):
        inventory = {"tools": [{"id": "draft", "branch": "write", "description": "Save a private draft"}]}
        event = self.event("delivery-of-notes", 10, context="The notes for the verse are available.")

        def choose(request):
            self.assertIn("behavior.tool_call", request["goal_guidance"])
            self.assertIn("drives", request["behavior_context"])
            return {"behavior": {"choice": "select", "branch": "write",
                                 "tool_call": {"id": "draft", "arguments": {"text": "A rough verse."}}}}

        action = self.turn(event, choose, world_snapshot=inventory)
        self.assertEqual(action["behavior_status"], "tool_pending")
        self.configure(interval_seconds=30)
        later = self.event("updated-notes", 40, context="There is an additional verse.")
        self.assertEqual(self.turn(later, choose, world_snapshot=inventory)["id"], later["id"])
        self.assertEqual(self.operation("behavior-metrics")["timer_evaluations"], 0)

    def test_initiative_links_an_available_step_to_a_want_and_learns_from_its_receipt(self):
        self.card.write_text("name: Mira\ngoals:\n  verse: {objective: Draft a verse}\n", encoding="utf-8")
        inventory = {"tools": [{"id": "draft", "branch": "write", "description": "Save a private verse draft"}]}
        inventory_path = self.root / "world.json"
        inventory_path.write_text(json.dumps(inventory))

        def pursue(request):
            option, = request["behavior_context"]["opportunities"]
            self.assertEqual((option["want"], option["tool"]), ("goal:verse", "draft"))
            self.assertNotIn("from_similar_experiences", option)
            return {"behavior": {"choice": "select", "branch": "write", "opportunity": option["id"],
                                "expectation": {"benefit": 75, "cost": 15, "wait_cost": 25},
                                "tool_call": {"id": "draft", "arguments": {"text": "A rough verse."}}}}

        started = self.turn(self.event("notes", 0, context="The verse notes are ready."), pursue,
                            world_snapshot=inventory)
        self.assertEqual(started["behavior_status"], "tool_pending")
        self.assertFalse(loop.check_character_wake(self.db, character_id="mira")["wake"])
        action = self.operation("world-claim", inventory=inventory_path)["action"]
        artifact = self.root / "draft.md"
        artifact.write_text(action["arguments"]["text"])
        receipt_path = self.root / "result.json"
        receipt_path.write_text(json.dumps({"id": action["id"], "status": "completed", "result": "Draft saved."}))
        self.operation("world-result", result=receipt_path)

        def reflect(request):
            receipt = request["initiative_result"]
            self.assertEqual(receipt["what_happened"], "Draft saved.")
            self.assertEqual(receipt["expected"]["wait_cost"], 25)
            return self.resolve(request, experience={"benefit": 55, "cost": 5})

        evaluated, = loop.wake_character(self.db, reflect, max_events=1, world_snapshot=inventory)["events"]
        with loop.transaction(self.db) as conn:
            snapshot = json.loads(conn.execute("SELECT request FROM events WHERE id=?", (evaluated["id"],)).fetchone()[0])
            self.assertEqual(snapshot["assessment"]["forecast_error"], {"benefit": -20, "cost": -10})

        def reconsider(request):
            option, = request["behavior_context"]["opportunities"]
            self.assertEqual(option["from_similar_experiences"], {"benefit": 55, "cost": 5})
            return self.resolve(request, behavior={"choice": "inactive"})

        at = datetime.now(timezone.utc) + timedelta(hours=1)
        with loop.transaction(self.db) as conn:
            loop.advance(conn, loop.runtime_config(conn), at, world_snapshot=inventory)
            pending = loop.pending_request(conn)
            self.assertEqual(loop.resolve(conn, reconsider(loop.decision_context(pending)),
                             pending["tick"]["next_history"], at)["behavior_status"], "inactive")

    def test_considering_contact_does_not_change_a_polite_reply_or_enqueue_contact(self):
        self.card.write_text("name: Mira\ngoals:\n  visit: {objective: Invite Ari to share a cup of tea}\n", encoding="utf-8")

        def consider(request):
            option, = request["behavior_context"]["opportunities"]
            self.assertEqual(option["recipient"], "ari")
            self.assertEqual(request["body"]["activity"], "awake")
            self.assertNotIn("Don't concede", json.dumps(request["packet_tiers"]["must_respect"]))
            return {"reply": "Thank you. I'd like that.", "behavior": {"choice": "inactive"}}

        result = self.turn(self.event("hello", 0, kind="incoming", text="Good to see you."), consider)
        self.assertEqual(result["reply"], "Thank you. I'd like that.")
        self.assertEqual(self.operation("behavior-claim"), {"delivery": None})

    def test_timed_pursuit_uses_its_own_forecast_at_completion(self):
        self.card.write_text("name: Mira\ngoals:\n  verse: {objective: Draft a verse}\n", encoding="utf-8")
        self.turn(self.event("notebook", 0), lambda request: {
            "behavior": {"choice": "select", "branch": "write",
                         "opportunity": request["behavior_context"]["opportunities"][0]["id"],
                         "expectation": {"benefit": 45, "cost": 15}},
            "activity": {"op": "start", "id": "write-verse", "kind": "writing", "state": "awake",
                         "duration_seconds": 30, "data": {"topic": "verse"}},
        })
        due = self.start + timedelta(seconds=30)
        with loop.transaction(self.db) as conn:
            loop.advance(conn, loop.runtime_config(conn), due)
            request = loop.pending_request(conn)
            self.assertEqual(request["event"]["activity_due"], "write-verse")
            loop.resolve(conn, self.resolve(request, activity={"op": "complete", "id": "write-verse"},
                         experience={"benefit": 60, "cost": 20}), request["tick"]["next_history"], due)
            row = conn.execute("SELECT request FROM events WHERE id=?", (request["event"]["id"],)).fetchone()
            assessment = json.loads(row["request"])["assessment"]
            self.assertEqual(assessment["forecast_error"], {"benefit": 15, "cost": 5})

    def test_sent_invitation_is_not_a_successful_interaction_and_decline_can_be_warm(self):
        self.card.write_text("name: Mira\ngoals:\n  visit: {objective: Invite Ari to share a cup of tea}\n", encoding="utf-8")
        first = self.event("tea-ready", 0, context="The kettle has boiled.")
        self.turn(first, lambda request: {"behavior": {
            "choice": "select", "branch": "contact", "recipient": "ari", "message": "Tea if you'd like some?",
            "opportunity": request["behavior_context"]["opportunities"][0]["id"],
            "expectation": {"benefit": 60, "cost": 20},
        }})
        delivery = self.operation("behavior-claim")["delivery"]
        result_path = self.root / "delivery.json"
        result_path.write_text(json.dumps({"id": delivery["id"], "status": "sent"}))
        self.operation("behavior-result", result=result_path)
        with loop.transaction(self.db) as conn:
            self.assertFalse(loop.runtime_config(conn).get("expectations"))

        def answer(request):
            self.assertEqual(request["initiative_result"]["what_happened"], "They declined.")
            self.assertEqual(request["relational_vectors"]["ari"]["resentment_friction"], 0)
            return {"reply": "Of course. Another time.", "experience": {"benefit": 10, "cost": 5}}

        response = self.event("tea-declined", 1, kind="incoming", text="Thanks, I'm heading out.",
                              relationship_target="ari", related_delivery_id=delivery["id"],
                              interpersonal_response="declined")
        self.assertEqual(self.turn(response, answer)["reply"], "Of course. Another time.")

    def test_bodily_capture_shifts_one_focus_without_clearing_feelings_or_ongoing_work(self):
        self.turn(self.event("opens-book", 0), lambda _: {
            "activity": {"op": "start", "id": "book", "kind": "reading", "state": "awake", "duration_seconds": 600},
            "experience": {"stimulus": {"emotions": {"grief": 65}}},
            "focus": "activity:book",
        })
        self.assertEqual(self.operation("status")["foreground_focus"]["id"], "activity:book")

        noise = {"intensity": 92, "quality": "rumble", "sustained": True}
        event = self.event("noise", 1, stimulus={"senses": {"hearing": noise,
                           "sight": {"intensity": 70, "quality": "motion"}}})

        def notice(request):
            self.assertEqual(request["attention"]["current"]["id"], "body:hearing")
            self.assertEqual(request["attention"]["what_you_were_attending_to"], "reading")
            self.assertIn("body:sight", {item["id"] for item in request["attention"]["available"]})
            self.assertGreater(request["emotions"]["grief"], 50)
            self.assertEqual(request["activity"]["id"], "book")
            return {"focus": "activity:book"}

        result = self.turn(event, notice)
        self.assertNotIn("attention", result)
        retry, = loop.wake_character(self.db, lambda _: self.fail("Expected the saved receipt"), event=event)["events"]
        self.assertFalse(retry["resolved"])
        self.assertNotIn("foreground_focus", retry)
        self.assertEqual(self.operation("status")["foreground_focus"]["id"], "activity:book")

        def continued(request):
            self.assertEqual(request["attention"]["current"]["id"], "activity:book")
            self.assertNotIn("what_drew_your_attention", request["attention"])
            return {"focus": None}

        self.turn(self.event("same-noise", 2, stimulus={"senses": {"hearing": noise}}), continued)
        status = self.operation("status")
        self.assertIsNone(status["foreground_focus"])
        self.assertEqual(status["activities"][0]["status"], "active")

    def test_focus_accepts_one_prepared_target_and_can_shift_again_at_the_same_time(self):
        first = self.event("visitor", 10, kind="incoming", text="Are you home?")
        second = self.event("bell", 10)
        self.turn(first, lambda _: {"focus": "event:visitor"})

        def invalid(request):
            return self.resolve(request, focus=["event:visitor", "event:bell"])

        def correct(request, correction):
            self.assertIn("one focus ID", correction)
            self.assertEqual(request["attention"]["current"]["id"], "event:visitor")
            return self.resolve(request, focus="event:bell")

        loop.wake_character(self.db, invalid, regenerate=correct, event=second, max_events=1)
        self.assertEqual(self.operation("status")["foreground_focus"],
                         {"id": "event:bell", "label": "What changed around you", "since": second["at"]})

    def test_body_feedback_can_pull_focus_and_sleep_clears_it(self):
        self.turn(self.event("in-the-room", 0), lambda _: {
            "focus": "event:in-the-room",
            "body_check": {**BODY_CHECK, "sensation": "felt", "peaked": False},
            "experience": {"stimulus": {"senses": {"hearing": {"intensity": 85, "quality": "sharp"}}}},
        })
        self.assertEqual(self.operation("status")["foreground_focus"]["id"], "body:hearing")
        self.turn(self.event("night", 1), lambda _: {
            "body_check": {**BODY_CHECK, "slept": True},
            "activity": {"op": "start", "id": "bed", "kind": "sleep", "state": "sleeping", "duration_seconds": 3600},
        })
        self.assertIsNone(self.operation("status")["foreground_focus"])

    def test_world_result_does_not_interrupt_sleep(self):
        inventory = {"tools": [{"id": "draft", "branch": "write", "description": "Save a private draft"}]}
        inventory_path = self.root / "world.json"
        inventory_path.write_text(json.dumps(inventory))
        event = self.event("write-notes", 10, context="The notebook is on the desk.")
        self.turn(event, lambda _: {"behavior": {"choice": "select", "branch": "write",
                  "tool_call": {"id": "draft", "arguments": {"text": "A rough verse."}}}}, world_snapshot=inventory)
        action = self.operation("world-claim", inventory=inventory_path)["action"]
        self.turn(self.event("bedtime", 20), lambda _: {
            "body_check": {**BODY_CHECK, "slept": True},
            "activity": {"op": "start", "id": "bed", "kind": "sleep", "state": "sleeping", "duration_seconds": 3600},
        })
        result_path = self.root / "receipt.json"
        result_path.write_text(json.dumps({"id": action["id"], "status": "completed", "result": "Saved draft.md."}))
        self.operation("world-result", result=result_path)
        self.assertFalse(loop.check_character_wake(self.db, character_id="mira")["wake"])
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            self.assertEqual(config["history"]["activity"], "sleeping")
            self.assertEqual(config["world_results"][-1]["result"], "Saved draft.md.")

    def test_failed_world_action_keeps_the_independent_conversation_reply(self):
        inventory = {"tools": [{"id": "draft", "branch": "write", "description": "Save a private draft"}]}
        event = self.event("discuss-verse", 10, kind="incoming", text="What are you working on?")
        action = self.turn(event, lambda _: {
            "reply": "I'm working on a verse.",
            "behavior": {"choice": "select", "branch": "write",
                         "tool_call": {"id": "draft", "arguments": {"text": "A rough verse."}}},
        }, world_snapshot=inventory)
        inventory_path = self.root / "world.json"
        inventory_path.write_text('{"tools": []}')
        self.assertIsNone(self.operation("world-claim", inventory=inventory_path)["action"])
        retry, = loop.wake_character(self.db, lambda _: self.fail("Expected the saved reply"), event=event)["events"]
        self.assertEqual(retry["reply"], action["reply"])

    def test_golem_keeps_drive_readings_across_wakes_and_allows_inactivity(self):
        self.card.write_text("name: Mira\ngoals:\n  verse: {objective: Draft a verse}\n", encoding="utf-8")
        last = None
        for hour in range(1, 5):
            at = self.start + timedelta(hours=hour)
            with loop.transaction(self.db) as conn:
                loop.advance(conn, loop.runtime_config(conn), at)
                request = loop.pending_request(conn)
                last = loop.decision_context(request)["behavior_context"]["drives"]
                self.assertEqual(last["boredom"]["level"], hour * 6)
                self.assertEqual(last["curiosity"][0]["target"], "goal:verse")
                choice = self.resolve(request, behavior={"choice": "inactive"})
                if request.get("pressing_needs"):
                    choice["need_deferral"] = [{"need": item["need"], "reason": "She chooses to wait."}
                                               for item in request["pressing_needs"]]
                self.assertEqual(loop.resolve(conn, choice, request["tick"]["next_history"], at)["behavior_status"],
                                 "inactive")
        self.assertAlmostEqual(last["curiosity"][0]["level"], 19.9)
        self.assertIn("opportunity", last["boredom"])

    def test_boredom_alone_creates_actionable_opportunities_without_goals(self):
        """Golem's boredom drive must translate into a concrete opportunity even with no authored goals."""
        at = self.start + timedelta(hours=10)
        with loop.transaction(self.db) as conn:
            loop.advance(conn, loop.runtime_config(conn), at)
            request = loop.pending_request(conn)
            self.assertFalse(request.get("current_goals"))
            bc = loop.decision_context(request)["behavior_context"]
            boredom = bc["drives"]["boredom"]
            self.assertEqual(boredom["how_strong"], "strong")
            options = bc.get("opportunities")
            self.assertIsNotNone(options, "boredom at strong band must produce an opportunity")
            self.assertEqual(options[0]["want"], "drive:boredom")
            self.assertIn("branch", options[0])

    def test_low_boredom_creates_no_opportunities_without_goals(self):
        """At faint boredom with no goals, there is nothing to pursue."""
        at = self.start + timedelta(seconds=4000)
        with loop.transaction(self.db) as conn:
            loop.advance(conn, loop.runtime_config(conn), at)
            request = loop.pending_request(conn)
            if request is None:
                self.skipTest("behavior timer not yet due")
            bc = loop.decision_context(request)["behavior_context"]
            self.assertNotEqual(bc["drives"]["boredom"]["how_strong"], "strong")
            self.assertIsNone(bc.get("opportunities"))

    def test_boredom_opportunity_prefers_world_tool_matching_scene(self):
        """A boredom-driven want matches a world tool whose description shares terms."""
        inventory = {"tools": [{"id": "pen", "branch": "write",
                                "description": "Write a note with the pen"}],
                     "observations": []}
        at = self.start + timedelta(hours=10)
        with loop.transaction(self.db) as conn:
            loop.advance(conn, loop.runtime_config(conn), at, world_snapshot=inventory)
            request = loop.pending_request(conn)
            options = loop.decision_context(request)["behavior_context"].get("opportunities")
            self.assertIsNotNone(options)
            self.assertEqual(options[0]["tool"], "pen")
            self.assertEqual(options[0]["branch"], "write")

    def test_longing_creates_a_reach_out_opportunity(self):
        """Felt longing toward a contact surfaces as a contact opportunity."""
        from golem_loop_modules import initiative
        request = {
            "tick": {"psychosomatic_snapshot": {"affective_state": {"emotions": {"longing": 55}}}},
            "behavior_context": {
                "contacts": [{"id": "ari", "available": True}],
                "relational_context": {"ari": {"attraction_emotional": 30}},
            },
        }
        wants = initiative._romantic_wants(request, request["behavior_context"])
        self.assertTrue(any(w[0] == "contact:ari:longing" for w in wants))

    def test_desire_comes_from_character_state_not_bond_depth(self):
        """Attraction/drive/boredom alone create an intimate want, even with a stranger bond."""
        from golem_loop_modules import initiative
        base = {"tick": {"psychosomatic_snapshot": {
            "affective_state": {"emotions": {}},
            "appraisal_effects": {"attraction": 65},
            "autonomic_state": {},
        }}}
        # Stranger bond, but the character feels the pull.
        stranger_ctx = {"contacts": [{"id": "x", "available": True}],
                        "relational_context": {"x": {"attraction_physical": 0, "attraction_emotional": 0}}}
        wants = initiative._romantic_wants(base, stranger_ctx)
        self.assertTrue(any(w[0] == "contact:x:intimate" for w in wants),
                        "attraction appraisal alone should offer an intimate want")
        # Boredom + modest attraction also counts — people act on impulse.
        bored_ctx = {"contacts": [{"id": "y", "available": True}],
                     "relational_context": {"y": {"attraction_emotional": 30}},
                     "drives": {"boredom": {"level": 70}}}
        base2 = {"tick": {"psychosomatic_snapshot": {
            "affective_state": {"emotions": {}},
            "appraisal_effects": {"attraction": 30},
            "autonomic_state": {},
        }}}
        wants2 = initiative._romantic_wants(base2, bored_ctx)
        self.assertTrue(any(w[0] == "contact:y:intimate" for w in wants2),
                        "boredom plus attraction should offer an intimate want")

    def test_intimate_act_blocked_under_threat(self):
        """The act is gated: no intimate pursuit while threat is present."""
        from golem_loop_modules import initiative
        from golem_loop_modules.decision_packet import PacketError
        request = {
            "event": {"stimulus": {"threat_level": 80}},
            "behavior_context": {
                "opportunities": [{"id": "opportunity:1", "want": "contact:ari:intimate",
                                    "branch": "contact", "recipient": "ari", "step": "..."}],
            },
        }
        choice = {"choice": "select", "branch": "contact", "recipient": "ari", "opportunity": "opportunity:1"}
        with self.assertRaises(PacketError) as cm:
            initiative.selected(request, choice, {})
        self.assertIn("threat", str(cm.exception).lower())

    def test_intimate_act_blocked_after_prior_refusal(self):
        """A prior refuse/withdraw from the recipient blocks repeat intimate approaches."""
        from golem_loop_modules import initiative
        from golem_loop_modules.decision_packet import PacketError
        request = {
            "event": {"stimulus": {}},
            "behavior_context": {
                "opportunities": [{"id": "opportunity:1", "want": "contact:ari:intimate",
                                    "branch": "contact", "recipient": "ari", "step": "..."}],
                "previous_judgment": {"choice": "refuse"},
            },
        }
        choice = {"choice": "select", "branch": "contact", "recipient": "ari", "opportunity": "opportunity:1"}
        with self.assertRaises(PacketError) as cm:
            initiative.selected(request, choice, {})
        self.assertIn("declined", str(cm.exception).lower())

    def test_intimate_act_allowed_when_consent_present(self):
        """No threat, no prior refusal → the character may pursue; recipient can still decline."""
        from golem_loop_modules import initiative
        request = {
            "event": {"stimulus": {"threat_level": 10}},
            "behavior_context": {
                "opportunities": [{"id": "opportunity:1", "want": "contact:ari:intimate",
                                    "branch": "contact", "recipient": "ari", "step": "..."}],
            },
        }
        choice = {"choice": "select", "branch": "contact", "recipient": "ari", "opportunity": "opportunity:1"}
        record = initiative.selected(request, choice, {})
        self.assertEqual(record["recipient"], "ari")

    def test_jealousy_surfaces_relationship_want(self):
        from golem_loop_modules import initiative
        request = {
            "tick": {"psychosomatic_snapshot": {"affective_state": {"emotions": {"jealousy": 45}}}},
            "behavior_context": {
                "contacts": [{"id": "ari", "available": True}],
                "relational_context": {"ari": {"attraction_emotional": 60}},
            },
        }
        wants = initiative._romantic_wants(request, request["behavior_context"])
        self.assertTrue(any("jealousy" in w[0] for w in wants))

    def test_drives_respect_rest_absorption_and_book_progress(self):
        config = {"history": {"activity": "awake"}}
        book = {"id": "verse", "title": "Collected Verse", "next_chunk": 0, "finished": False}
        request = {"event": {"trigger": "behavior_timer"}, "behavior_context": {},
                   "tick": {"golem_meta": {"elapsed_ms": 3_600_000}}, "reading_shelf": {"books": [book]}}
        snapshot = {"autonomic_state": {"activity": "awake"}}
        drives.advance(config, request, snapshot)
        for state in ("sleeping", "resting"):
            config["history"]["activity"] = state
            snapshot["autonomic_state"]["activity"] = state
            drives.advance(config, request, snapshot)
            self.assertEqual(config["autonomy_drives"]["boredom"], 6)
            self.assertEqual(config["autonomy_drives"]["targets"]["book:verse"]["level"], 20)
        config["history"] = {"activity": "awake", "appraisal_effects": {"interest": 70}}
        snapshot["autonomic_state"]["activity"] = "awake"
        request["activity"] = {"id": "reading", "kind": "reading"}
        drives.advance(config, request, snapshot, observations=["Someone mentions Collected Verse."])
        self.assertEqual(config["autonomy_drives"]["boredom"], 0)
        self.assertGreater(config["autonomy_drives"]["targets"]["book:verse"]["level"], 30)
        book["next_chunk"] = 1
        drives.advance(config, request, snapshot)
        self.assertLess(config["autonomy_drives"]["targets"]["book:verse"]["level"], 20)
        book["finished"] = True
        drives.advance(config, request, snapshot)
        self.assertEqual(request["behavior_context"]["drives"]["curiosity"], [])

    def test_body_only_timer_decision_can_be_corrected_without_counting_as_inactivity(self):
        self.configure(interval_seconds=30)
        first_packets = []

        def omit_choice(request):
            first_packets.append(request)
            return self.resolve(request)

        def correct(request, correction):
            self.assertEqual(request, first_packets[0])
            self.assertIn("needs behavior.choice or a private report", correction)
            return self.resolve(request, action="Drafts a riddle.", outcome="Finishes the first verse.")

        result, = loop.wake_character(self.db, omit_choice, regenerate=correct, max_events=1)["events"]
        self.assertTrue(result["resolved"])
        self.assertNotIn("reply", result)
        with loop.transaction(self.db) as conn:
            # Simulate a body-only decision already accepted by an older runtime.
            conn.execute("UPDATE events SET decision=? WHERE id=?",
                         (json.dumps(self.resolve(first_packets[0])), result["id"]))
        metrics = self.operation("behavior-metrics")
        self.assertEqual(metrics["timer_evaluations"], 1)
        self.assertEqual(metrics["resolved_evaluations"], 1)
        self.assertEqual(metrics["inactive_evaluations"], 0)

    def test_inactive_narration_stays_in_ledger_and_does_not_mask_active_residue(self):
        self.configure(interval_seconds=30)
        narration = "She waits beside the unlit lamp without touching the wick."
        with loop.transaction(self.db) as conn:
            for seconds, fields in (
                (30, {"behavior": {"choice": "select", "branch": "write"},
                      "action": "Drafts a riddle.", "outcome": "Finishes the first verse."}),
                (60, {"behavior": {"choice": "inactive", "reason": "She wants time to think."},
                      "action": narration, "outcome": "The wick stays unlit."}),
            ):
                at = self.start + timedelta(seconds=seconds)
                loop.advance(conn, loop.runtime_config(conn), at)
                request = loop.pending_request(conn)
                loop.resolve(conn, self.resolve(request, **fields), request["tick"]["next_history"], at)
            self.assertIn(narration, conn.execute(
                "SELECT chosen FROM decision_residue ORDER BY id DESC LIMIT 1"
            ).fetchone()["chosen"])

            at = self.start + timedelta(seconds=90)
            loop.advance(conn, loop.runtime_config(conn), at)
            pending = loop.pending_request(conn)
            packet = loop.decision_context(pending)
            self.assertIn("Finishes the first verse.", packet["decision_residue"]["consequence"])
            self.assertEqual(packet["recent"][-1]["why_you_chose_it"], "She wants time to think.")
            self.assertNotIn(narration, json.dumps(packet))
            pending["decision_residue"] = {"event_id": pending["recent"][-1]["id"], "chosen": narration}
            self.assertNotIn("decision_residue", loop.decision_context(pending))

    def test_inactive_timer_uses_a_short_prompt_and_preserves_its_next_wake_on_retry(self):
        self.card.write_text(
            "name: Mira\npleasure_sources: [woodcarving]\n"
            "goals:\n  ferry: {objective: Repair the ferry}\n"
            "  past: {objective: Clean the shop, status: completed}\n",
            encoding="utf-8",
        )
        self.configure(interval_seconds=60)
        at = self.start + timedelta(seconds=60)
        with loop.transaction(self.db) as conn:
            config = loop.runtime_config(conn)
            loop.advance(conn, config, at)
            full = loop.pending_request(conn)
            packet = loop.prompt_cache_split(full)["dynamic_turn"]
            guidance = packet["goal_guidance"]
            self.assertLess(len(guidance), len(full["goal_guidance"]) / 2)
            self.assertIn("return behavior.choice=inactive", guidance)
            self.assertIn("A body check alone is incomplete", guidance)
            packet_tiers = packet["packet_tiers"]
            self.assertIn("goal_guidance", packet_tiers["must_respect"]["fields"])
            self.assertNotIn("goal_guidance", packet_tiers["optional"]["fields"])
            self.assertIn("body_check", guidance)
            self.assertIn("must_respect", packet["packet_tiers"])
            self.assertEqual(packet["behavior_context"]["interests"], ["woodcarving"])
            self.assertEqual(packet["behavior_context"]["projects"], [
                {"id": "ferry", "objective": "Repair the ferry"},
            ])
            decision = self.resolve(packet, behavior={"choice": "inactive"})
            expected = (at + timedelta(seconds=60)).isoformat()
            self.assertEqual(loop.resolve(conn, decision, full["tick"]["next_history"], at)["next_wake_at"],
                             expected)
        with loop.transaction(self.db) as conn:
            self.assertEqual(loop.completed_event(conn, decision["id"])["next_wake_at"], expected)
            retry = loop.resolve(conn, decision, full["tick"]["next_history"], at)
            self.assertEqual(retry, {"id": decision["id"], "resolved": False, "next_wake_at": expected})
            self.assertEqual(loop.advance(conn, loop.runtime_config(conn), at), {"status": "idle"})
            self.assertEqual(loop.advance(conn, loop.runtime_config(conn), at + timedelta(seconds=60))["status"],
                             "pending")
