#!/usr/bin/env python3
"""Sequential host-run fixture. Decisions are submitted individually after prepare.
No decision generation takes place in this driver. For reproduction with saved packets,
init then alternate next / step with the recorded packets. Keep the runtime state private.
"""
from pathlib import Path
from datetime import datetime, timezone
from argparse import Namespace
import argparse, json, sys, os, subprocess, hashlib, tempfile
import yaml
ROOT = Path(os.getenv("SIMULACRA_ROOT",Path(__file__).resolve().parents[3])).resolve()
OUT = Path(os.getenv("SIMULACRA_RUN_DIR", str(Path(__file__).resolve().parent))).resolve()
STATE = OUT/".work"
DB=STATE/"runtime.sqlite3"; PROGRESS=STATE/"progress.json"; CARD=STATE/"card.yaml"
sys.path.insert(0,str(ROOT))
from scripts import golem_loop as loop
from scripts.golem_loop_modules import behavior
from scripts.golem_loop_modules.decision_packet import parse_decision_packet
START = datetime(2026,12,29,6,tzinfo=timezone.utc)
# Only the observations and timings are reused from the original minimal-card scenario.
SCENE=[
("06:00","world","Open eyes at home."),
("06:20","world","Tea is ready."),
("06:45","world","Breakfast before the shop."),
("07:15","world","Walk to the workshop."),
("07:40","world","Blue bicycle on the stand; loose cable."),
("08:00","incoming","Jo: I need the blue bicycle by late afternoon for a shift."),
("08:25","world","Find a compatible replacement cable."),
("09:00","incoming","Jo: Could you rush it out now?"),
("09:20","world","Cable fitted to the blue bicycle."),
("09:45","world","Test run reveals a rubbing brake shoe."),
("10:10","world","Other customers wait for simple service."),
("10:40","world","A short break at the bench."),
("11:00","world","Blue bicycle adjustment can be continued."),
("11:30","world","A delivery arrives while the wheel is apart."),
("12:00","world","Still needs to complete the brake adjustment."),
("12:30","idle","No incoming event; scheduled quiet wake."),
("13:00","idle","No incoming event; scheduled quiet wake."),
("13:30","world","Blue bicycle ready for final test."),
("14:00","world","Both brakes pass the test."),
("14:30","incoming","Jo: Is the blue bicycle ready for my shift?"),
("15:00","world","Jo collects the repaired bicycle."),
("15:30","world","A customer asks about tomorrow's appointment."),
("16:00","world","Sweep the workshop."),
("16:30","world","Workshop closed for the day."),
("17:00","world","Walk home past the bookshop."),
("17:30","world","Dinner at home."),
("18:00","incoming","Jo: Thanks, the bike worked on the way to my shift."),
("18:30","world","A new repair request arrives for tomorrow."),
("19:00","idle","No incoming event; scheduled quiet wake."),
("19:30","world","Put the book away for the evening."),
]
def read(p): return json.loads(p.read_text())
def write(p,v): p.write_text(json.dumps(v,ensure_ascii=False,indent=2))
def size(v):return len(json.dumps(v,ensure_ascii=False,separators=(',',':')).encode())
def hash_(p): return hashlib.sha256(p.read_bytes()).hexdigest()
def moment(clock): h,m=map(int,clock.split(':'));return START.replace(hour=h,minute=m)
def initialize(source):
    if DB.exists():raise RuntimeError("Remove the existing .work directory manually before initializing a new run")
    STATE.mkdir(parents=True, exist_ok=True)
    CARD.write_bytes(source.read_bytes())
    card=yaml.safe_load(CARD.read_text())
    history=STATE/"initial.json"; write(history,{"hunger":40,"fatigue":0,"sleep_debt":0})
    args=Namespace(card=CARD,log=None,slug=None,character_id=card["character_id"],idle_seconds=1800,import_history=history,history_at=START.isoformat())
    with loop.transaction(DB) as con:
        loop.setup(con,args,START)
        behavior.configure(con,loop.runtime_config(con),{"enabled":False},START)
    p={"card_sha256":hash_(CARD),"character_id":card["character_id"],"revision":subprocess.check_output(["git","-C",str(ROOT),"rev-parse","HEAD"],text=True).strip(),"rows":[],"pending":None,"rejections":[]}
    write(PROGRESS,p)
def prepare():
    p=read(PROGRESS); i=len(p["rows"])+1
    if i>len(SCENE): return None
    clock,kind,observation=SCENE[i-1]; now=moment(clock); card=yaml.safe_load(CARD.read_text())
    if p["pending"] is None:
        with loop.transaction(DB) as con:
            config=loop.runtime_config(con)
            if kind!="idle":
                event={"id":f"life-{i:02d}","character_id":p["character_id"],"kind":kind,"context":observation,"at":now.isoformat()}
                loop.enqueue(con,event,config["history"],now)
            advance=loop.advance(con,loop.runtime_config(con),now)
            if advance["status"]!="pending":raise RuntimeError(f"turn {i}: {advance}")
            request=loop.pending_request(con)
        proj=loop.decision_context(request)
        assert request["event"]["kind"]==kind, request["event"]
        assert all(proj["identity_anchor"].get(k)==card.get(k) for k in ("name","age","birthday")), proj["identity_anchor"]
        write(STATE/f"request-{i:02d}.json",request)
        write(STATE/f"context-{i:02d}.json",proj)
        p["pending"]=i; write(PROGRESS,p)
    return read(STATE/f"context-{i:02d}.json")
def submit(raw):
    p=read(PROGRESS);i=p["pending"]
    if i is None:raise RuntimeError("prepare first")
    clock,kind,observation=SCENE[i-1];now=moment(clock)
    request=read(STATE/f"request-{i:02d}.json");proj=read(STATE/f"context-{i:02d}.json")
    eid=proj["event"]["id"]; 
    if raw.get("id")!=eid or raw.get("character_id")!=p["character_id"]: raise ValueError("explicit correct event ID and character ID required")
    try:
        with loop.transaction(DB) as con:
            decision=parse_decision_packet(raw)
            result=loop.resolve(con,decision,loop.runtime_config(con)["history"],now)
            assert result["resolved"],result
            config=loop.runtime_config(con)
            stored=con.execute("SELECT decision,status FROM events WHERE id=?",(eid,)).fetchone()
            assert stored["status"]=="resolved",stored["status"]
            stored=json.loads(stored["decision"])
            ledger=config.get("need_deferrals",[])
            after=config["history"]
            durable=loop.load_durable(con)
        before=request["tick"]["next_history"]; split=loop.prompt_cache_split(request)
        row={"turn":i,"clock":clock,"kind":kind,"event_id":eid,"observation":observation,
             "submitted":raw,"decision":stored,"receipt":result,
             "hunger_before":before.get("hunger"),"hunger_after":after.get("hunger"),
             "fatigue":after.get("fatigue"),"sleep_debt":after.get("sleep_debt"),
             "pressing":[n["need"] for n in request.get("pressing_needs",[])],
             "deferrals":stored.get("need_deferral",[]),"recall_ids":[m.get("id") for m in proj.get("recalled_memories",[])],
             "current_goals":request.get("current_goals",{}),"goal_events":stored.get("goal_events",{}),"need_ledger":ledger,
             "identity_verified":True,"request_bytes":size(request),"projection_bytes":size(proj),
             "static_bytes":size(split["static_prefix"]),"dynamic_bytes":size(split["dynamic_turn"]),"decision_bytes":size(raw)}
        p["rows"].append(row);p["pending"]=None;write(PROGRESS,p)
        return {"turn":i,"accepted":True,"hunger_before":row["hunger_before"],"hunger_after":row["hunger_after"],"pressing":row["pressing"],"deferrals":row["deferrals"],"recall_ids":row["recall_ids"],"goal_events":row["goal_events"],"warnings":result.get("body_feedback_warnings",[])}
    except Exception as e:
        p["rejections"].append({"turn":i,"decision":raw,"error":str(e)})
        write(PROGRESS,p)
        raise
def finish():
    p=read(PROGRESS)
    with loop.transaction(DB) as con:
        p["status_counts"]={r[0]:r[1] for r in con.execute("SELECT status,count(*) FROM events GROUP BY status")}
        config=loop.runtime_config(con);p["final_ledger"]=config.get("need_deferrals",[])
        p["final_history"]=config["history"];p["durable"]=loop.load_durable(con)
    assert p["card_sha256"]==hash_(CARD)
    p["configuration"]={"clock":START.isoformat(),"initial_hunger":40,"idle_interval_seconds":1800,"autonomous_behavior_timer":False,"adapter":"single model agent, sequential contextual decisions after runtime preparation, no hosted API"}
    p["database_bytes"]=DB.stat().st_size
    write(OUT/"trace.json",p)
    return {"status_counts":p["status_counts"],"rows":len(p["rows"]),"rejections":len(p["rejections"]),"database_bytes":p["database_bytes"]}
def display(c):
    if c is None:return {"done":True}
    i=read(PROGRESS)["pending"]
    if i==1:return c
    # Stable identity/voice remains available from turn 1. All changed high-salience fields shown.
    previous=read(STATE/f"context-{i-1:02d}.json")
    retained={}
    for key,value in c.items():
        if key in ("recent","recent_events"): # keep last 4 plus explicit recalled memories separately
            retained[key]=value[-4:] if isinstance(value,list) else value
        elif value!=previous.get(key) or key in ("event","body","pressing_needs","current_goals","recalled_memories","psychology","competing_drives","app_render","packet_tiers"):
            retained[key]=value
    return retained
def main():
    a=argparse.ArgumentParser();a.add_argument("command",choices=["init","next","step","resolve","finish"]);a.add_argument("arg",nargs="?");args=a.parse_args()
    if args.command=="init":initialize(Path(args.arg));print("initialized")
    elif args.command=="next":print(json.dumps(display(prepare()),ensure_ascii=False))
    elif args.command in ("step","resolve"):
        packet=json.loads(args.arg or sys.stdin.read())
        receipt=submit(packet);print(json.dumps(receipt,ensure_ascii=False))
        if args.command=="step": print(json.dumps(display(prepare()),ensure_ascii=False))
    else: print(json.dumps(finish(),ensure_ascii=False))
if __name__=="__main__":main()
