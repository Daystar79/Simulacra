#!/usr/bin/env python3
"""Verify saved contextual agent decisions against the real runtime.

Usage: python replay_packets.py /path/to/Simulacra
Replay is deterministic input, not fresh model inference. Compare meaningful state
and decisions, not database file bytes or wall-clock bookkeeping timestamps.
"""
import argparse, importlib.util, json, os, tempfile
from pathlib import Path
here=Path(__file__).resolve().parent
p=argparse.ArgumentParser(description=__doc__);p.add_argument("root",type=Path);a=p.parse_args()
os.environ["SIMULACRA_ROOT"]=str(a.root.resolve())
for name, card in (("minimal",here/"minimal_card.yaml"),("full",here.parent/"noor_bell.yaml")):
    expected=json.loads((here/(name+"_trace.json")).read_text())
    with tempfile.TemporaryDirectory() as temp:
        os.environ["SIMULACRA_RUN_DIR"]=temp
        spec=importlib.util.spec_from_file_location("driver", here/"driver.py")
        d=importlib.util.module_from_spec(spec);spec.loader.exec_module(d)
        d.initialize(card)
        assert d.hash_(card)==expected["card_sha256"]
        from scripts.validate_state import validate
        schema=json.loads((a.root/"Framework/Schemas/psychosomatic_state.json").read_text())
        for row in expected["rows"]:
            context=d.prepare()
            assert not validate(d.read(d.STATE/f'request-{row["turn"]:02d}.json')["tick"]["psychosomatic_snapshot"],schema)
            assert context["event"]["id"]==row["event_id"]
            result=d.submit(row["submitted"])
            new=d.read(d.PROGRESS)["rows"][-1]
            for field in ("hunger_before","hunger_after","deferrals","recall_ids","goal_events","identity_verified"):
                assert new[field]==row[field],(name,row["turn"],field,new[field],row[field])
            assert result["accepted"]
        stats=d.finish()
        assert stats["status_counts"]==expected["status_counts"] and stats["rejections"]==0
        print(name,stats,"30/30 psychosomatic snapshots valid; tested state and memory fields match")
