#!/usr/bin/env python3
"""Run a synthetic 30-turn daily-life scenario against a Simulacra checkout.

Usage: python slice_of_life.py /path/to/Simulacra
Writes sanitized Markdown and JSON beside this script. All database state lives
in a temporary directory. No LLM API, live tools, contacts or private profiles.
"""
from pathlib import Path
from datetime import datetime, timezone, timedelta
from argparse import Namespace
from tempfile import TemporaryDirectory
import sys, json, subprocess
import yaml

ROOT = Path(sys.argv[1]).resolve()
sys.path.insert(0, str(ROOT))
from scripts import golem_loop as loop  # noqa: E402
from scripts.golem_loop_modules import behavior  # noqa: E402
from scripts.golem_loop_modules.decision_packet import parse_decision_packet  # noqa: E402

CARD = {
    "character_id": "noor_example",
    "name": "Noor Bell",
    "age": 34,
    "birthday": "1992-03-14",
    "canon_adult": True,
    "physical": "Usually has a pencil behind one ear and wears a patched canvas apron.",
    "timezone": "UTC",
    "cognitive_bias": "When rushed, she checks the mechanical problem twice instead of admitting she needs a break.",
    "cognitive_gift": "She notices small discrepancies and explains them plainly.",
    "voice": {"baseline": "Plainspoken, wry, patient about practical matters."},
    "history_anchors": ["Runs a neighborhood bicycle repair workshop."],
    "pleasure_sources": ["reading", "repairing bicycles", "tea", "a short walk"],
    "motivations": {
        "useful_work": {"reason": "Neighbors rely on the workshop for transport."},
        "personal_time": {"reason": "A promise to herself to leave room for life away from work."}
    },
    "goals": {
        "repair": {"objective": "Finish the blue bicycle's brake repair safely", "motivation":"useful_work"},
        "read": {"objective": "Read a chapter at the end of the day", "motivation":"personal_time"},
    },
    "physiology_calibration": {"hunger_awake_per_hour": 6.0},
}
# Each authored "world" observation or simulated incoming utterance represents
# an ordinary-life event. None is a real person or real tool action.
# Idle means no event is enqueued; the runtime generates its own idle event.
SCENE = [
 ("06:00","world","Open eyes at home.","Gets dressed and opens the curtains.",{}),
 ("06:20","world","Tea is ready.","Drinks tea by the window.",{}),
 ("06:45","world","Breakfast before the shop.","Eats breakfast.",{"eat":10}),
 ("07:15","world","Walk to the workshop.","Walks to the workshop.",{}),
 ("07:40","world","Blue bicycle on the stand; loose cable.","Inspects the brake housing.",{"goal":{"repair":{"choice":"pursued","progress":"Inspect housing","evidence":"Inspected housing and found a loose cable."}}}),
 ("08:00","incoming","Jo: I need the blue bicycle by late afternoon for a shift.","Notes Jo needs the bicycle by late afternoon.",{"remember":{"id":"jo-shift","summary":"Jo needs the blue bicycle by late afternoon for a shift.","cues":["Jo","shift","blue bicycle"]},"reply":"I'll check the brakes before I promise a time."}),
 ("08:25","world","Find a compatible replacement cable.","Selects and measures the replacement cable.",{}),
 ("09:00","incoming","Jo: Could you rush it out now?","Declines to skip the brake test.",{"reply":"Not before the brakes are tested."}),
 ("09:20","world","Cable fitted to the blue bicycle.","Tightens the new cable.",{}),
 ("09:45","world","Test run reveals a rubbing brake shoe.","Marks the rubbing shoe for adjustment.",{}),
 ("10:10","world","Other customers wait for simple service.","Places their bicycles on the work list.",{}),
 ("10:40","world","A short break at the bench.","Sits with tea for a few minutes.",{}),
 ("11:00","world","Blue bicycle adjustment can be continued.","Rechecks wheel alignment.",{}),
 ("11:30","world","A delivery arrives while the wheel is apart.","Puts the delivery away.",{}),
 ("12:00","world","Still needs to complete the brake adjustment.","Returns to the wheel stand.",{}),
 ("12:30","idle","No incoming event; scheduled quiet wake.","Keeps working on the brake instead of eating yet.",{"defer":True,"goal":{"repair":{"choice":"pursued","progress":"Finish shoe adjustment","evidence":"Chose to finish the brake adjustment before lunch."}}}),
 ("13:00","idle","No incoming event; scheduled quiet wake.","Sets the tools down and eats lunch.",{"eat":35}),
 ("13:30","world","Blue bicycle ready for final test.","Tests the front and rear brakes.",{}),
 ("14:00","world","Both brakes pass the test.","Records the successful test.",{"goal":{"repair":{"status":"completed","evidence":"Brake repair completed and verified."}}}),
 ("14:30","incoming","Jo: Is the blue bicycle ready for my shift?","Checks whether the earlier deadline is recalled.",{"recall":"jo-shift","reply":"Yes, the brake test passed. You can collect it before your shift."}),
 ("15:00","world","Jo collects the repaired bicycle.","Clears the workbench.",{}),
 ("15:30","world","A customer asks about tomorrow's appointment.","Writes tomorrow's appointment on the work list.",{}),
 ("16:00","world","Sweep the workshop.","Sweeps and stores the tools.",{}),
 ("16:30","world","Workshop closed for the day.","Locks the workshop.",{}),
 ("17:00","world","Walk home past the bookshop.","Walks home and looks in the bookshop window.",{}),
 ("17:30","world","Dinner at home.","Eats dinner.",{"eat":40}),
 ("18:00","incoming","Jo: Thanks, the bike worked on the way to my shift.","Acknowledges the message.",{"reply":"I'm glad it got you there."}),
 ("18:30","world","A new repair request arrives for tomorrow.","Leaves tomorrow's work until tomorrow.",{}),
 ("19:00","idle","No incoming event; scheduled quiet wake.","Reads the promised chapter without sending a message.",{"defer":True,"goal":{"read":{"choice":"pursued","status":"completed","evidence":"Read the chapter after closing the shop."}}}),
 ("19:30","world","Put the book away for the evening.","Closes the book and tidies the table.",{}),
]

def main():
    rev = subprocess.check_output(["git","-C",str(ROOT),"rev-parse","HEAD"],text=True).strip()
    rows=[]
    start = datetime(2026,12,29,6,tzinfo=timezone.utc)
    with TemporaryDirectory(prefix="simulacra-noor-") as tmp:
        work=Path(tmp)
        card=work/"card.yaml"
        card.write_text(yaml.safe_dump(CARD,sort_keys=False),encoding="utf-8")
        history=work/"initial.json"
        history.write_text(json.dumps({"hunger":40,"fatigue":0,"sleep_debt":0}),encoding="utf-8")
        db=work/"runtime.sqlite3"
        # Fixed clock at setup. The initial hunger is supplied by the fixture,
        # not retroactively altered after a decision.
        args=Namespace(card=card,log=None,slug=None,character_id=CARD["character_id"],
                       idle_seconds=1800,import_history=history,history_at=start.isoformat())
        with loop.transaction(db) as con:
            loop.setup(con,args,start)
            behavior.configure(con, loop.runtime_config(con), {"enabled":False}, start)
        for index,(clock,kind,observation,action,spec) in enumerate(SCENE,1):
            hour,minute=map(int,clock.split(":"))
            at=start.replace(hour=hour,minute=minute)
            # A fresh SQLite connection on each turn deliberately prevents
            # reliance on a long-lived host cache.
            with loop.transaction(db) as con:
                config=loop.runtime_config(con)
                if kind!="idle":
                    event={"id":f"life-{index:02d}","character_id":CARD["character_id"],
                           "kind":kind,"context":observation,"at":at.isoformat()}
                    loop.enqueue(con,event,config["history"],at)
                advance=loop.advance(con,loop.runtime_config(con),at)
                if advance["status"]!="pending":
                    raise RuntimeError(f"{index}: {advance}")
                request=loop.pending_request(con)
            p=loop.decision_context(request)
            eid=p["event"]["id"]
            assert request["event"]["kind"]==kind
            assert p["identity_anchor"]["name"] == CARD["name"]
            assert p["identity_anchor"]["age"] == CARD["age"]
            assert p["identity_anchor"]["birthday"] == CARD["birthday"]
            decision={"id":eid,"character_id":CARD["character_id"],"action":action,
                      "body_check":{"ate":False,"slept":False,"sensation":"none","peaked":False}}
            if "eat" in spec:
                decision["body_check"]["ate"]=True
                decision["experience"]={"food_intake":spec["eat"]}
            if "goal" in spec: decision["goal_events"]=spec["goal"]
            if "remember" in spec: decision["remember"]=spec["remember"]
            if "reply" in spec: decision["reply"]=spec["reply"]
            if spec.get("defer") or (kind=="idle" and request.get("pressing_needs")):
                deferrals=[]
                for need in request.get("pressing_needs",[]):
                    if need["need"]=="hunger" and spec.get("eat"): continue
                    reason=("Finish the safe brake adjustment, then eat at the next wake."
                            if index==16 else "Finish the chapter before the evening rest."
                            if index==29 else "Continue the brief current activity.")
                    deferrals.append({"need":need["need"],"reason":reason})
                if deferrals: decision["need_deferral"]=deferrals
            # When the later prompt contains the explicit cue, verify actual
            # retrieval before the scripted callback returns its reply.
            recalled=[m.get("id") for m in p.get("recalled_memories",[])]
            if "recall" in spec: assert spec["recall"] in recalled, (index,recalled)
            with loop.transaction(db) as con:
                result=loop.resolve(con,parse_decision_packet(decision),loop.runtime_config(con)["history"],at)
                config=loop.runtime_config(con)
                assert result["resolved"], result
                raw=con.execute("SELECT decision,status FROM events WHERE id=?",(eid,)).fetchone()
                assert raw["status"]=="resolved"
                stored=json.loads(raw["decision"])
                before=request["tick"]["next_history"]
                after=config["history"]
                rows.append({"turn":index,"clock":clock,"kind":kind,"event_id":eid,
                             "observation":observation,"decision":stored.get("action"),
                             "reply":stored.get("reply"),"hunger_before":round(before["hunger"],2),
                             "hunger_after":round(after["hunger"],2),"sleep_debt":round(after["sleep_debt"],2),
                             "pressing":[n["need"] for n in request.get("pressing_needs",[])],
                             "deferrals":stored.get("need_deferral",[]),"recall_ids":recalled,
                             "current_goals":request.get("current_goals",{}),
                             "goal_events":stored.get("goal_events",{}),"identity_verified":True})
                print(index,clock,kind,rows[-1]["hunger_before"],rows[-1]["hunger_after"],rows[-1]["pressing"],recalled,flush=True)
        with loop.transaction(db) as con:
            final=loop.runtime_config(con)
            status_counts={r[0]:r[1] for r in con.execute("SELECT status, count(*) FROM events GROUP BY status")}
            ledger=final.get("need_deferrals",[])
            durable=loop.load_durable(con)
        assert status_counts=={"resolved":30}, status_counts
        assert rows[15]["kind"]=="idle" and "hunger" in rows[15]["pressing"]
        assert any(d["event_id"]==rows[15]["event_id"] and d["need"]=="hunger" for d in ledger)
        assert rows[16]["hunger_after"]<rows[16]["hunger_before"]
        assert rows[16]["hunger_before"]>rows[15]["hunger_after"]
        assert "jo-shift" in rows[19]["recall_ids"]
        assert rows[19]["current_goals"]["repair"]["status"]=="completed"
        assert rows[29]["current_goals"]["read"]["status"]=="completed"
        assert "jo-shift" in json.dumps(durable)
        assert card.read_text(encoding="utf-8")==yaml.safe_dump(CARD,sort_keys=False)
    out=Path(__file__).resolve().parent
    (out/"slice_of_life_trace.json").write_text(json.dumps({"revision":rev,"configuration":{"clock":start.isoformat(),"hunger_awake_per_hour":6,"initial_hunger":40,"idle_interval_seconds":1800,"autonomous_behavior_timer":False,"adapter":"scripted host decisions authored by agent"},"status_counts":status_counts,"deferral_ledger":ledger,"rows":rows},indent=2),encoding="utf-8")
    header=f"""# A day in Noor's workshop

**Synthetic runtime demonstration — not a consciousness, autonomy or model-quality test.**

Revision: [`{rev[:12]}`](https://github.com/Daystar79/Simulacra/commit/{rev}). Thirty scripted host decisions interact with the actual Python Simulacra/Golem runtime in a fresh temporary SQLite database. No live model API, private character, or external actions. Noor Bell is an original hypothetical bicycle mechanic. The observations, dialogue and decisions are authored by a demonstration agent; the numerical states, event receipts, remembered cues and goal carry-forward are generated/stored by the runtime.

A fixed UTC clock advances 06:00–19:30. Hunger is a dimensionless simulation score, not a biological measurement. Fixture: initial hunger 40, awake hunger accrual 6 per hour (custom test calibration), 30-minute idle interval, autonomous behavior timer disabled to isolate ordinary quiet wakes. The harness calls the same setup, enqueue, advance, projection, packet-validation and resolve functions used by the host loop with an explicit clock. A new database connection is opened on every turn. All data stays temporary other than this sanitized report and its JSON trace.

## Trace

| Turn | UTC | Event | Scripted decision recorded | Hunger before → after |
|---:|---|---|---|---:|
"""
    lines=[header]
    for r in rows:
        lines.append(f"| {r['turn']} | {r['clock']} | {r['kind']} | {r['decision']} | {r['hunger_before']:.2f} → {r['hunger_after']:.2f} |")
    lines.append(f"""

## Verified checks

- Event receipt count: {status_counts['resolved']} resolved, 0 pending or failed.
- Identity name, age and birthday match the authored card in all 30 projected requests; card bytes unchanged.
- Turn 16 is a runtime-generated quiet event: hunger reaches {rows[15]['hunger_before']:.2f} and the agent defers the need with a reason in the persisted ledger, rather than treating the signal as an enforced action.
- At turn 17 hunger rises to {rows[16]['hunger_before']:.2f} before the meal decision and drops to {rows[16]['hunger_after']:.2f} after the runtime applies the recorded food-intake effect. The cost of waiting is visible in state.
- The shift deadline explicitly remembered at turn 6 is retrieved by ID in the turn-20 request. The repair goal is present as completed; the chapter-reading goal is completed on a quiet wake and remains complete on turn 30.
- Three turns are runtime-generated idle events (turns 16, 17 and 29), without an incoming message.

## Limitations

This is one deterministic worked example, not independent evidence of spontaneous initiative, natural-language reasoning, human physiological fidelity, or metaphysical agency. The adapter selected all decisions; it was not a blinded LLM evaluation. The initialized state and calibration are test conditions, not claims about real people. Further research should run matched, randomized scenarios across multiple host models and compare against a stateless control with independent evaluation.

Run with `python slice_of_life.py /path/to/Simulacra` from a Python 3.12 environment with the repository requirements installed.
""")
    (out/"slice_of_life_report.md").write_text("\n".join(lines),encoding="utf-8")
if __name__=="__main__": main()
