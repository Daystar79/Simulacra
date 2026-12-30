#!/usr/bin/env python3
"""Run the original 30-turn experiment with two cards, measuring projection sizes.
Usage: python compare_cards.py /checkout --output comparison.json
Default inputs are the adjacent original experiment and full card.
"""
import argparse, contextlib, importlib.util, io, json, statistics, sys, tempfile
from pathlib import Path
import yaml

here=Path(__file__).resolve().parent
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument("root",type=Path)
parser.add_argument("--original",type=Path,default=here/"slice_of_life.py")
parser.add_argument("--card",type=Path,default=here/"noor_bell.yaml")
parser.add_argument("--output",type=Path,required=True)
a=parser.parse_args()
root=a.root.resolve()
sys.argv=[str(a.original),str(root)]
spec=importlib.util.spec_from_file_location("original",a.original.resolve())
demo=importlib.util.module_from_spec(spec)
spec.loader.exec_module(demo)
from scripts.validate_state import validate
from scripts.golem_cards import missing_card_fields
from scripts.golem_voice import voice_consistency_violation
schema=json.loads((root/"Framework/Schemas/psychosomatic_state.json").read_text())
full=yaml.safe_load(a.card.read_text())
assert not list(missing_card_fields(full))
assert set(yaml.safe_load((root/"Characters/_template.yaml").read_text()))<=set(full)
loop=demo.loop
projection=loop.decision_context
transaction=loop.transaction
def size(obj): return len(json.dumps(obj,ensure_ascii=False,separators=(",",":")).encode())
results={}
voice_checks=[]
minimal=demo.CARD
def run(card):
    rows=[]
    db_bytes=0
    def measure(req):
        p=projection(req)
        assert not validate(req["tick"]["psychosomatic_snapshot"],schema)
        s=loop.prompt_cache_split(req)
        if card is full and len(rows)==7:
            for reply in ("Certainly. I'll get it done.","Thank you for your patience.",
                          "My bandwidth is low and I need to calibrate my parameters.",
                          "No. Not till both brakes work."):
                statuses={}
                for label,c in (("minimal",minimal),("full",full)):
                    issue=voice_consistency_violation(req,reply,c)
                    statuses[label]=issue["code"] if issue else "allowed"
                voice_checks.append({"reply":reply,**statuses})
        rows.append(dict(raw_bytes=size(req),projected_bytes=size(p),
                         prefix_bytes=size(s["static_prefix"]),dynamic_bytes=size(s["dynamic_turn"]),
                         prefix_hash=s["prefix_hash"],identity_fields=len(p["identity_anchor"]),
                         voice_fields=len(p["voice_contract"]),attention=p["psychology"].get("where_attention_goes_first")))
        return p
    @contextlib.contextmanager
    def tracked(path,*args,**kwargs):
        nonlocal db_bytes
        with transaction(path,*args,**kwargs) as con: yield con
        if Path(path).is_file(): db_bytes=Path(path).stat().st_size
    loop.decision_context=measure
    loop.transaction=tracked
    demo.CARD=card
    try:
        with tempfile.TemporaryDirectory() as tmp:
            demo.__file__=str(Path(tmp)/"slice_of_life.py")
            with contextlib.redirect_stdout(io.StringIO()): demo.main()
            trace=json.loads((Path(tmp)/"slice_of_life_trace.json").read_text())
    finally:
        loop.decision_context=projection
        loop.transaction=transaction
    assert len(rows)==30
    return dict(revision=trace["revision"],resolved=trace["status_counts"]["resolved"],
                schema_validated=len(rows),db_bytes=db_bytes,
                mean_bytes={k:statistics.mean(r[k] for r in rows) for k in
                            ("raw_bytes","projected_bytes","prefix_bytes","dynamic_bytes")},
                rows=rows)
for name,card in (("minimal",demo.CARD),("full",full)):
    results[name]=run(card)
a.output.write_text(json.dumps({"method":"Same scripted actions, world events, clock and runtime. Compact UTF-8 JSON bytes, not tokens; database file size, not I/O; no live model.", "conditions":results, "voice_checks_same_full_card_incoming_request":voice_checks},ensure_ascii=False,indent=2)+"\n")
