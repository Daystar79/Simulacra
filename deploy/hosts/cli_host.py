#!/usr/bin/env python3
"""Minimal stdlib-only host driver for the Simulacra/Golem persistent loop.

Drives the documented CLI contract end to end:

    wake-status -> prepare (optionally with an incoming event)
                -> decide(request) -> resolve --receipt -

The default decide() is a wiring-proof mock (no model). Point --decide-cmd at
any command that reads the decision packet JSON on stdin and writes a decision
JSON object on stdout to plug in an LLM/SLM adapter without changing this file:

    deploy/hosts/cli_host.py --repo . --characters-dir /srv/characters \
        --character-id rowan --decide-cmd "ollama run slm --format json"

A decision must include the pending event "id" and "character_id", plus the
signed "body_check" ({"ate": bool, "slept": bool, "sensation": "none"|"felt"}).
See Framework/LLM_SLM_CONTRACT.md section 4.

Usage:
  cli_host.py --repo REPO --characters-dir DIR --character-id ID [--once]
  cli_host.py --repo REPO --characters-dir DIR --all [--once]
  cli_host.py ... --event '{"id":"msg-1","kind":"incoming","context":"hi"}' --actor-id user-42
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path


def run_loop(repo: Path, py: Path, characters_dir: str, character_id: str, args: list[str],
             stdin: str | None = None) -> dict:
    cmd = [str(py), str(repo / "scripts" / "run.py"), "golem", "loop",
           "--characters-dir", characters_dir, "--character-id", character_id, *args]
    proc = subprocess.run(cmd, cwd=repo, input=stdin, capture_output=True, text=True)
    if proc.returncode != 0:
        raise RuntimeError(f"golem loop {' '.join(args)} failed: {proc.stderr.strip() or proc.stdout.strip()}")
    out = proc.stdout.strip()
    return json.loads(out) if out else {}


def unwrap(packet: dict) -> dict:
    # `prepare` returns {"status": "pending", "request": {...}}; `pending`
    # returns the request object directly. Normalize to the request.
    return packet.get("request", packet)


def mock_decide(packet: dict, character_id: str) -> dict:
    event = unwrap(packet)["event"]
    return {
        "id": event["id"],
        "character_id": character_id,
        "body_check": {"ate": False, "slept": False, "sensation": "none"},
    }


def decide(packet: dict, decide_cmd: str | None, character_id: str) -> dict:
    if not decide_cmd:
        decision = mock_decide(packet, character_id)
    else:
        proc = subprocess.run(decide_cmd, shell=True, input=json.dumps(packet),
                              capture_output=True, text=True)
        if proc.returncode != 0:
            raise RuntimeError(f"decide-cmd failed: {proc.stderr.strip()}")
        decision = json.loads(proc.stdout.strip().splitlines()[-1])
    decision.setdefault("character_id", character_id)
    return decision


def drive_character(repo: Path, py: Path, characters_dir: str, character_id: str,
                    decide_cmd: str | None, event_json: str | None, actor_id: str | None) -> dict | None:
    status = run_loop(repo, py, characters_dir, character_id, ["wake-status"])
    pending = run_loop(repo, py, characters_dir, character_id, ["pending"])
    if pending:
        packet = pending  # finish earlier pending work first
    elif event_json is not None:
        prepare_args = ["prepare", "--event", "-"]
        if actor_id:
            prepare_args += ["--actor-id", actor_id]
        packet = run_loop(repo, py, characters_dir, character_id,
                          prepare_args, stdin=event_json)
    elif status.get("wake"):
        packet = run_loop(repo, py, characters_dir, character_id, ["prepare"])
    else:
        return None  # nothing due
    if "event" not in unwrap(packet):
        return packet
    decision = decide(packet, decide_cmd, character_id)
    receipt = run_loop(repo, py, characters_dir, character_id,
                       ["resolve", "--receipt", "-"], stdin=json.dumps(decision))
    return receipt


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--repo", required=True, help="Simulacra checkout root")
    ap.add_argument("--characters-dir", required=True)
    ap.add_argument("--character-id", help="single character to drive")
    ap.add_argument("--all", action="store_true", help="drive every profile under --characters-dir")
    ap.add_argument("--once", action="store_true", help="run one wake cycle and exit")
    ap.add_argument("--event", help="incoming event JSON (kind=incoming); omit for idle wake")
    ap.add_argument("--actor-id", help="stable speaker ID for --event; fills relationship_target")
    ap.add_argument("--decide-cmd", help="command reading packet JSON on stdin, writing decision JSON on stdout")
    ap.add_argument("--python", help="python executable (default: sys.executable)")
    args = ap.parse_args()

    repo = Path(args.repo).resolve()
    py = Path(args.python or sys.executable)
    if not (repo / "scripts" / "run.py").is_file():
        print(f"error: {repo} is not a Simulacra checkout", file=sys.stderr)
        return 2

    ids = []
    if args.all:
        root = Path(args.characters_dir)
        ids = sorted(p.name for p in root.iterdir() if (p / "runtime.sqlite3").is_file()) if root.is_dir() else []
        if not ids:
            print(f"no provisioned characters under {args.characters_dir}", file=sys.stderr)
            return 1
    elif args.character_id:
        ids = [args.character_id]
    else:
        ap.error("pass --character-id or --all")

    receipts = {}
    for cid in ids:
        try:
            r = drive_character(repo, py, args.characters_dir, cid, args.decide_cmd, args.event, args.actor_id)
        except RuntimeError as exc:
            print(f"[{cid}] error: {exc}", file=sys.stderr)
            receipts[cid] = {"error": str(exc)}
            continue
        receipts[cid] = r
        print(f"[{cid}] {json.dumps(r, default=str)[:400]}")
        if args.once:
            break
    return 0 if all(not isinstance(v, dict) or "error" not in v for v in receipts.values()) else 1


if __name__ == "__main__":
    raise SystemExit(main())
