#!/usr/bin/env python3
"""Provision lock-safe host wrappers for one Simulacra character.

Host wiring is infrastructure only: character id, directories, speaker key,
lock path, optional library_root, optional adult_partners, optional world-poll
hook, and heartbeat interval. Personality and behavior stay in the card, log,
and Golem runtime.
"""

from __future__ import annotations

import argparse
import json
import re
import sqlite3
import stat
import sys
from contextlib import closing
from pathlib import Path

import yaml

_SCRIPTS_DIR = str(Path(__file__).resolve().parent)
if _SCRIPTS_DIR not in sys.path:
    sys.path.insert(0, _SCRIPTS_DIR)

from golem_somatic import SENSE_PROFILES, sensory_sample  # noqa: E402
from golem_loop_modules import world  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
CHARACTER_ID_RE = re.compile(r"[a-z0-9][a-z0-9_-]*")
EVENT_ID_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._:-]{0,159}")
DEPICTIONS = ("explicit", "fade_to_black", "sfw", "none")
MEDIUMS = ("text", "voice")
WIRING_KEYS = {
    "character_id", "root", "characters_dir", "speaker_key", "lock_file",
    "library_root", "adult_partners", "world_poll", "heartbeat_interval",
    "context_file", "simulacra_dir", "python",
}
AUDIT_CHANNELS = (
    ("appraisal", "$.appraisal"),
    ("experience.appraisal", "$.experience.appraisal"),
    ("experience.relationship_change", "$.experience.relationship_change"),
    ("relationship_change", "$.relationship_change"),
    ("activity", "$.activity"),
    ("plans", "$.plans"),
    ("focus", "$.focus"),
    ("goal_events", "$.goal_events"),
    ("goal_updates", "$.goal_updates"),
    ("motivation_events", "$.motivation_events"),
    ("learning", "$.learning"),
    ("notebook", "$.notebook"),
    ("remember", "$.remember"),
    ("need_deferral", "$.need_deferral"),
    ("dream", "$.dream"),
    ("behavior", "$.behavior"),
    ("experience.stimulus.tactile_contact", "$.experience.stimulus.tactile_contact"),
    ("experience.stimulus.thermal_contact", "$.experience.stimulus.thermal_contact"),
    ("experience.stimulus.senses", "$.experience.stimulus.senses"),
    ("experience.stimulus.food_intake", "$.experience.stimulus.food_intake"),
    ("presentation", "$.presentation"),
    ("reply", "$.reply"),
)
CHAT_SCRIPTS = (
    "common.sh", "state.sh", "say.sh", "resolve.sh", "status.sh", "queue.sh", "audit.sh",
)
HEARTBEAT_SCRIPTS = ("start.sh", "stop.sh", "status.sh", "tick.sh")


def _die(message, code=1):
    print(message, file=sys.stderr)
    raise SystemExit(code)


def _abs(path):
    return Path(path).expanduser().resolve()


def _load_yaml(path):
    data = yaml.safe_load(Path(path).read_text(encoding="utf-8"))
    if data is None:
        return {}
    if not isinstance(data, dict):
        raise ValueError(f"Wiring file must be a YAML mapping: {path}")
    unknown = set(data) - WIRING_KEYS - {"meta"}
    if unknown:
        raise ValueError("Unknown wiring keys: " + ", ".join(sorted(unknown)))
    return data


def _character_id(value):
    if not isinstance(value, str) or not CHARACTER_ID_RE.fullmatch(value):
        raise ValueError("Use a lowercase character ID containing letters, digits, underscores or hyphens")
    return value


def _speaker_key(value):
    if not isinstance(value, str) or not value.strip() or len(value) > 160:
        raise ValueError("speaker_key must be a nonempty identifier of at most 160 characters")
    return value


def _partners(value):
    if value is None:
        return None
    if isinstance(value, str):
        items = [part.strip() for part in value.split(",") if part.strip()]
    elif isinstance(value, list):
        items = value
    else:
        raise ValueError("adult_partners must be a list of speaker keys")
    cleaned = []
    for item in items:
        key = _speaker_key(item)
        if key not in cleaned:
            cleaned.append(key)
    return cleaned


def _interval(value):
    if value is None:
        return 300
    if type(value) is bool or not isinstance(value, int) or value < 1:
        raise ValueError("heartbeat_interval must be an integer >= 1")
    return value


def _read_runtime(db):
    database = Path(db).resolve(strict=True)
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as connection:
        connection.row_factory = sqlite3.Row
        row = connection.execute("SELECT data FROM runtime WHERE id=1").fetchone()
        if row is None:
            raise ValueError("Initialize the character database first")
        return json.loads(row["data"])


def _snapshot_identity(db, profile_dir):
    """Capture files and runtime keys that wiring must never rewrite."""
    profile_dir = Path(profile_dir)
    runtime = _read_runtime(db)
    reading = runtime.get("reading") or {}
    durable = None
    with closing(sqlite3.connect(Path(db).as_uri() + "?mode=ro", uri=True)) as connection:
        has_durable = connection.execute(
            "SELECT 1 FROM sqlite_master WHERE name='durable_state' AND type='table'"
        ).fetchone()
        if has_durable:
            row = connection.execute("SELECT data FROM durable_state WHERE id=1").fetchone()
            if row:
                durable = json.loads(row[0])
    files = {}
    for name in ("character.yaml", "character_log.yaml"):
        path = profile_dir / name
        files[name] = path.read_bytes() if path.is_file() else None
    return {
        "files": files,
        "character_id": runtime.get("character_id"),
        "host_context_guid": runtime.get("host_context_guid"),
        "history": runtime.get("history"),
        "reading_books": reading.get("books"),
        "reading_progress": reading.get("progress"),
        "durable": durable,
    }


def resolve_wiring(args):
    file_data = _load_yaml(args.wiring_file) if args.wiring_file else {}
    character_id = args.character_id or file_data.get("character_id")
    if not character_id:
        raise ValueError("Provide --character-id or character_id in the wiring file")
    character_id = _character_id(character_id)
    root = args.root or file_data.get("root")
    if not root:
        raise ValueError("Provide --root or root in the wiring file")
    root = _abs(root)
    characters_dir = _abs(args.characters_dir or file_data.get("characters_dir") or (root / "characters"))
    speaker = args.speaker_key or file_data.get("speaker_key")
    if not speaker:
        raise ValueError("Provide --speaker-key or speaker_key in the wiring file")
    speaker = _speaker_key(speaker)
    lock_file = _abs(args.lock_file or file_data.get("lock_file") or (root / "locks" / f"{character_id}.lock"))
    context_file = args.context_file or file_data.get("context_file") or (root / "host-context" / character_id / "context.json")
    context_file = _abs(context_file)
    library_root = args.library_root if args.library_root is not None else file_data.get("library_root")
    if library_root:
        library_root = _abs(library_root)
        if not library_root.is_dir():
            raise ValueError(f"library_root is not a directory: {library_root}")
    else:
        library_root = None
    partners = _partners(args.adult_partners if args.adult_partners is not None else file_data.get("adult_partners"))
    world_poll = args.world_poll if args.world_poll is not None else file_data.get("world_poll")
    if world_poll:
        world_poll = _abs(world_poll)
    else:
        candidate = root / f"{character_id}-chat" / "world-poll.sh"
        world_poll = candidate if candidate.is_file() else None
    interval = _interval(args.heartbeat_interval if args.heartbeat_interval is not None
                         else file_data.get("heartbeat_interval"))
    simulacra_dir = _abs(args.simulacra_dir or file_data.get("simulacra_dir") or ROOT)
    python = args.python or file_data.get("python")
    db = characters_dir / character_id / "runtime.sqlite3"
    if not db.is_file():
        raise ValueError(
            f"Character database not found: {db}. Initialize the profile first; "
            "host wiring never runs init or bind-context."
        )
    runtime = _read_runtime(db)
    if runtime.get("character_id") != character_id:
        raise ValueError("Character ID does not match the selected database")
    if runtime.get("lifecycle"):
        raise ValueError("This character runtime is closed")
    bound = bool(runtime.get("host_context_guid"))
    if bound and not context_file.is_file():
        raise ValueError(
            f"Bound profile requires an existing context file: {context_file}. "
            "Host wiring never runs bind-context."
        )
    chat_dir = root / f"{character_id}-chat"
    heartbeat_dir = root / f"heartbeat-{character_id}"
    return {
        "character_id": character_id,
        "root": str(root),
        "characters_dir": str(characters_dir),
        "database": str(db),
        "profile_dir": str(db.parent),
        "speaker_key": speaker,
        "lock_file": str(lock_file),
        "context_file": str(context_file) if bound else None,
        "require_context": bound,
        "library_root": str(library_root) if library_root else None,
        "adult_partners": partners,
        "world_poll": str(world_poll) if world_poll else None,
        "heartbeat_interval": interval,
        "simulacra_dir": str(simulacra_dir),
        "python": str(_abs(python)) if python else None,
        "chat_dir": str(chat_dir),
        "heartbeat_dir": str(heartbeat_dir),
        "host_yaml": str(chat_dir / "host.yaml"),
    }


def _host_yaml(wiring):
    payload = {
        "meta": {
            "generated_by": "scripts/host_wiring.py",
            "version": 1,
            "note": "Host infrastructure wiring only. Do not put personality or behavior here.",
        },
        "character_id": wiring["character_id"],
        "root": wiring["root"],
        "characters_dir": wiring["characters_dir"],
        "speaker_key": wiring["speaker_key"],
        "lock_file": wiring["lock_file"],
        "heartbeat_interval": wiring["heartbeat_interval"],
        "simulacra_dir": wiring["simulacra_dir"],
    }
    if wiring["context_file"]:
        payload["context_file"] = wiring["context_file"]
    if wiring["library_root"]:
        payload["library_root"] = wiring["library_root"]
    if wiring["adult_partners"] is not None:
        payload["adult_partners"] = wiring["adult_partners"]
    if wiring["world_poll"]:
        payload["world_poll"] = wiring["world_poll"]
    if wiring["python"]:
        payload["python"] = wiring["python"]
    return yaml.safe_dump(payload, sort_keys=False, allow_unicode=True)


def _bash_quote(value):
    return "'" + str(value).replace("'", "'\"'\"'") + "'"


def render_common(wiring):
    context = wiring["context_file"] or ""
    world_poll = wiring["world_poll"] or ""
    python = wiring["python"] or ""
    return f"""#!/usr/bin/env bash
# Generated by scripts/host_wiring.py — host infrastructure only.
# Shared paths, Python resolution, and the per-character flock around Golem.
set -euo pipefail

CHAT_DIR="$(cd "$(dirname "${{BASH_SOURCE[0]}}")" && pwd)"
CHARACTER_ID={_bash_quote(wiring["character_id"])}
SPEAKER_KEY={_bash_quote(wiring["speaker_key"])}
if [[ -z "${{SIMULACRA_DIR:-}}" ]]; then SIMULACRA_DIR={_bash_quote(wiring["simulacra_dir"])}; fi
_DEFAULT_ROOT={_bash_quote(wiring["root"])}
_DEFAULT_CHARACTERS_DIR={_bash_quote(wiring["characters_dir"])}
_DEFAULT_LOCK_FILE={_bash_quote(wiring["lock_file"])}
_DEFAULT_CONTEXT_FILE={_bash_quote(context)}
_DEFAULT_WORLD_POLL={_bash_quote(world_poll)}
_DEFAULT_PYTHON={_bash_quote(python)}
REQUIRE_CONTEXT={"1" if wiring["require_context"] else "0"}
if [[ -z "${{HEARTBEAT_INTERVAL:-}}" ]]; then HEARTBEAT_INTERVAL={wiring["heartbeat_interval"]}; fi
if [[ -z "${{HEARTBEAT_DIR:-}}" ]]; then HEARTBEAT_DIR={_bash_quote(wiring["heartbeat_dir"])}; fi
export HEARTBEAT_INTERVAL HEARTBEAT_DIR CHARACTER_ID SIMULACRA_DIR

if [[ -n "${{SIM_ROOT:-}}" ]]; then
  ROOT="$SIM_ROOT"
  CHARACTERS_DIR="${{CHARACTERS_DIR:-$SIM_ROOT/characters}}"
  CONTEXT_FILE="${{CONTEXT_FILE:-$SIM_ROOT/host-context/$CHARACTER_ID/context.json}}"
  LOCK_FILE="${{LOCK_FILE:-$SIM_ROOT/locks/$CHARACTER_ID.lock}}"
else
  ROOT="$_DEFAULT_ROOT"
  CHARACTERS_DIR="${{CHARACTERS_DIR:-$_DEFAULT_CHARACTERS_DIR}}"
  CONTEXT_FILE="${{CONTEXT_FILE:-$_DEFAULT_CONTEXT_FILE}}"
  LOCK_FILE="${{LOCK_FILE:-$_DEFAULT_LOCK_FILE}}"
fi
WORLD_POLL="${{WORLD_POLL:-$_DEFAULT_WORLD_POLL}}"
DATABASE="$CHARACTERS_DIR/$CHARACTER_ID/runtime.sqlite3"

if [[ -n "${{SIMULACRA_PYTHON:-}}" ]]; then
  PY="$SIMULACRA_PYTHON"
elif [[ -n "$_DEFAULT_PYTHON" && -x "$_DEFAULT_PYTHON" ]]; then
  PY="$_DEFAULT_PYTHON"
elif [[ -x "$SIMULACRA_DIR/.venv/bin/python" ]]; then
  PY="$SIMULACRA_DIR/.venv/bin/python"
elif command -v python3 >/dev/null 2>&1; then
  PY=python3
elif command -v python >/dev/null 2>&1; then
  PY=python
else
  echo "Python 3 not found" >&2
  exit 127
fi

if [[ "$REQUIRE_CONTEXT" == "1" && ! -f "$CONTEXT_FILE" ]]; then
  echo "Bound profile requires context file: $CONTEXT_FILE" >&2
  exit 1
fi

host_python() {{
  "$PY" "$SIMULACRA_DIR/scripts/host_wiring.py" "$@"
}}

golem_locked() {{
  mkdir -p "$(dirname "$LOCK_FILE")"
  local context_args=()
  if [[ -n "$CONTEXT_FILE" && -f "$CONTEXT_FILE" ]]; then
    context_args=(--context-file "$CONTEXT_FILE")
  elif [[ "$REQUIRE_CONTEXT" == "1" ]]; then
    echo "Bound profile requires context file: $CONTEXT_FILE" >&2
    exit 1
  fi
  flock -x "$LOCK_FILE" "$PY" "$SIMULACRA_DIR/scripts/golem_loop.py" \\
    --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" \\
    "${{context_args[@]}}" "$@"
}}

poll_world() {{
  local dest="$1"
  if [[ -z "$WORLD_POLL" || ! -x "$WORLD_POLL" ]]; then
    return 1
  fi
  if ! "$WORLD_POLL" --golem >"$dest"; then
    return 1
  fi
  host_python world-check "$dest" >/dev/null
}}
"""


def render_state():
    return """#!/usr/bin/env bash
# Inspect the pending request, or carried state when nothing is pending.
set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/common.sh"
pending="$(golem_locked pending)"
if [[ "$pending" != "null" && -n "$pending" ]]; then
  printf '%s\\n' "$pending"
else
  golem_locked status
fi
"""


def render_say():
    return r"""#!/usr/bin/env bash
# Incoming turn wrapper. Validates flags before mutating character state.
set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/common.sh"

EVENT_ID=""
MEDIUM="text"
SENSES=""
DEPICTION=""
SCENE_CHARACTERS=""
NOTE_HOST=""
WANT_WORLD=0
MESSAGE_PARTS=()

usage() {
  echo "Usage: say.sh --id ID [--medium text|voice] [--senses JSON] [--depiction explicit|fade_to_black|sfw|none] [--scene-characters JSON] [--note-host TEXT] [--world] [--] [message...]" >&2
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --id) EVENT_ID="${2:-}"; shift 2 ;;
    --medium) MEDIUM="${2:-}"; shift 2 ;;
    --senses) SENSES="${2:-}"; shift 2 ;;
    --depiction) DEPICTION="${2:-}"; shift 2 ;;
    --scene-characters) SCENE_CHARACTERS="${2:-}"; shift 2 ;;
    --note-host) NOTE_HOST="${2:-}"; shift 2 ;;
    --world) WANT_WORLD=1; shift ;;
    -h|--help) usage; exit 0 ;;
    --) shift; MESSAGE_PARTS+=("$@"); break ;;
    -*) echo "Unknown flag: $1" >&2; usage; exit 2 ;;
    *) MESSAGE_PARTS+=("$1"); shift ;;
  esac
done

if [[ ${#MESSAGE_PARTS[@]} -eq 0 && ! -t 0 ]]; then
  MESSAGE="$(cat)"
else
  MESSAGE="${MESSAGE_PARTS[*]}"
fi

event_args=(event --speaker-key "$SPEAKER_KEY" --medium "$MEDIUM" --message "$MESSAGE")
[[ -n "$EVENT_ID" ]] && event_args+=(--id "$EVENT_ID")
[[ -n "$SENSES" ]] && event_args+=(--senses "$SENSES")
[[ -n "$DEPICTION" ]] && event_args+=(--depiction "$DEPICTION")
[[ -n "$SCENE_CHARACTERS" ]] && event_args+=(--scene-characters "$SCENE_CHARACTERS")
[[ -n "$NOTE_HOST" ]] && event_args+=(--note-host "$NOTE_HOST")

# Validate before taking the lock or writing the event queue.
EVENT_JSON="$(host_python "${event_args[@]}")"
EVENT_ID="$(printf '%s' "$EVENT_JSON" | "$PY" -c 'import json,sys; print(json.load(sys.stdin)["id"])')"

pending="$(golem_locked pending)"
if [[ "$pending" != "null" && -n "$pending" ]]; then
  pending_id="$(printf '%s' "$pending" | "$PY" -c 'import json,sys; data=json.load(sys.stdin); print((data or {}).get("event",{}).get("id",""))')"
  if [[ -n "$pending_id" && "$pending_id" != "$EVENT_ID" ]]; then
    echo "Finish the pending turn $pending_id before sending $EVENT_ID" >&2
    exit 1
  fi
fi

world_file=""
prepare_args=(prepare --event -)
if [[ "$WANT_WORLD" == "1" ]]; then
  world_file="$(mktemp)"
  trap 'rm -f "$world_file"' EXIT
  if poll_world "$world_file"; then
    prepare_args+=(--world "$world_file")
  fi
fi

printf '%s' "$EVENT_JSON" | golem_locked "${prepare_args[@]}"
"""


def render_resolve():
    return """#!/usr/bin/env bash
# Resolve the pending turn. Validation errors stay visible; receipts include
# body_feedback_warnings when Golem held an unusable bodily channel.
set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/common.sh"

decision="${1:--}"
if [[ "$decision" != "-" && ! -f "$decision" ]]; then
  echo "Decision file not found: $decision" >&2
  exit 2
fi
golem_locked resolve --receipt --body-feedback "$decision"
"""


def render_status():
    return """#!/usr/bin/env bash
set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/common.sh"
golem_locked status
"""


def render_queue():
    return """#!/usr/bin/env bash
set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/common.sh"
golem_locked pending >/dev/null
host_python queue --db "$DATABASE"
"""


def render_audit():
    return """#!/usr/bin/env bash
# Report Golem decision-channel utilization over recent resolved turns.
set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/common.sh"
limit="${1:-50}"
host_python audit --db "$DATABASE" --limit "$limit"
"""


def render_tick():
    return """#!/usr/bin/env bash
# Free local heartbeat tick. Prepares due work and never resolves or calls a model.
set -euo pipefail
HB_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
HB_NAME="$(basename "$HB_DIR")"
CHAR_ID="${HB_NAME#heartbeat-}"
ROOT_DIR="$(cd "$HB_DIR/.." && pwd)"
source "$ROOT_DIR/${CHAR_ID}-chat/common.sh"

INSTANCE_LOCK="$HB_DIR/instance.lock"
mkdir -p "$HB_DIR"
if [[ "${HEARTBEAT_OWNS_LOCK:-}" != "1" ]]; then
  exec 9>"$INSTANCE_LOCK"
  if ! flock -n 9; then
    echo "Heartbeat tick already running for $CHARACTER_ID" >&2
    exit 0
  fi
fi

status_json="$(golem_locked wake-status)"
maintenance_due="$(printf '%s' "$status_json" | "$PY" -c 'import json,sys; print("1" if json.load(sys.stdin).get("maintenance_due") else "0")')"
wake="$(printf '%s' "$status_json" | "$PY" -c 'import json,sys; data=json.load(sys.stdin); print("1" if data.get("wake") else "0")')"
reason="$(printf '%s' "$status_json" | "$PY" -c 'import json,sys; print(json.load(sys.stdin).get("reason") or "")')"

if [[ "$maintenance_due" == "1" ]]; then
  golem_locked maintenance >/dev/null
  status_json="$(golem_locked wake-status)"
  wake="$(printf '%s' "$status_json" | "$PY" -c 'import json,sys; data=json.load(sys.stdin); print("1" if data.get("wake") else "0")')"
  reason="$(printf '%s' "$status_json" | "$PY" -c 'import json,sys; print(json.load(sys.stdin).get("reason") or "")')"
fi

if [[ "$wake" != "1" ]]; then
  printf '%s\\n' "$status_json"
  exit 0
fi
if [[ "$reason" == "pending_decision" ]]; then
  printf '%s\\n' "$status_json"
  exit 0
fi

world_file=""
prepare_args=(prepare)
if [[ -n "$WORLD_POLL" ]]; then
  world_file="$(mktemp)"
  trap 'rm -f "$world_file"' EXIT
  if poll_world "$world_file"; then
    prepare_args+=(--world "$world_file")
  fi
fi
golem_locked "${prepare_args[@]}"
"""


def render_heartbeat_start():
    return """#!/usr/bin/env bash
set -euo pipefail
HB_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
HB_NAME="$(basename "$HB_DIR")"
CHAR_ID="${HB_NAME#heartbeat-}"
ROOT_DIR="$(cd "$HB_DIR/.." && pwd)"
source "$ROOT_DIR/${CHAR_ID}-chat/common.sh"

PID_FILE="$HB_DIR/heartbeat.pid"
INSTANCE_LOCK="$HB_DIR/instance.lock"
mkdir -p "$HB_DIR"
if [[ -f "$PID_FILE" ]] && kill -0 "$(cat "$PID_FILE")" 2>/dev/null; then
  echo "Heartbeat already running for $CHARACTER_ID (pid $(cat "$PID_FILE"))" >&2
  exit 1
fi

nohup setsid bash -c '
  set -euo pipefail
  HB_DIR="$1"
  INTERVAL="$2"
  exec 8>"$HB_DIR/instance.lock"
  if ! flock -n 8; then
    echo "Heartbeat already running" >&2
    exit 1
  fi
  echo $$ > "$HB_DIR/heartbeat.pid"
  trap "rm -f \"$HB_DIR/heartbeat.pid\"" EXIT
  while true; do
    HEARTBEAT_OWNS_LOCK=1 "$HB_DIR/tick.sh" >>"$HB_DIR/heartbeat.log" 2>&1 || true
    sleep "$INTERVAL"
  done
' heartbeat-loop "$HB_DIR" "$HEARTBEAT_INTERVAL" >/dev/null 2>&1 &
echo $! > "$PID_FILE"
sleep 0.1
if ! kill -0 "$(cat "$PID_FILE")" 2>/dev/null; then
  echo "Heartbeat failed to start for $CHARACTER_ID" >&2
  exit 1
fi
echo "Started heartbeat for $CHARACTER_ID (pid $(cat "$PID_FILE"), interval ${HEARTBEAT_INTERVAL}s)"
"""


def render_heartbeat_stop():
    return """#!/usr/bin/env bash
set -euo pipefail
HB_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PID_FILE="$HB_DIR/heartbeat.pid"
if [[ ! -f "$PID_FILE" ]]; then
  echo "Heartbeat is not running"
  exit 0
fi
pid="$(cat "$PID_FILE")"
if kill -0 "$pid" 2>/dev/null; then
  # The loop runs in its own process group (setsid in start.sh), so kill the
  # whole group: this also reaps the child `sleep` that inherits the lock fd.
  kill -TERM -- -"$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null || true
  sleep 0.2
  kill -KILL -- -"$pid" 2>/dev/null || kill -9 "$pid" 2>/dev/null || true
fi
rm -f "$PID_FILE"
echo "Stopped heartbeat"
"""


def render_heartbeat_status():
    return """#!/usr/bin/env bash
set -euo pipefail
HB_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PID_FILE="$HB_DIR/heartbeat.pid"
if [[ -f "$PID_FILE" ]] && kill -0 "$(cat "$PID_FILE")" 2>/dev/null; then
  echo "running pid=$(cat "$PID_FILE")"
  exit 0
fi
echo "stopped"
exit 1
"""


RENDERERS = {
    "common.sh": lambda wiring: render_common(wiring),
    "state.sh": lambda wiring: render_state(),
    "say.sh": lambda wiring: render_say(),
    "resolve.sh": lambda wiring: render_resolve(),
    "status.sh": lambda wiring: render_status(),
    "queue.sh": lambda wiring: render_queue(),
    "audit.sh": lambda wiring: render_audit(),
}
HEARTBEAT_RENDERERS = {
    "start.sh": render_heartbeat_start,
    "stop.sh": render_heartbeat_stop,
    "status.sh": render_heartbeat_status,
    "tick.sh": render_tick,
}


def _write_executable(path, text, dry_run, planned):
    planned.append(str(path))
    if dry_run:
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def wire_runtime(wiring, dry_run):
    """Apply adult_partners and library_root without touching shelf books or identity."""
    changes = {}
    if wiring["adult_partners"] is None and not wiring["library_root"]:
        return changes
    db = Path(wiring["database"])
    before = _snapshot_identity(db, wiring["profile_dir"])
    runtime = _read_runtime(db)
    if wiring["adult_partners"] is not None and runtime.get("adult_partners") != wiring["adult_partners"]:
        changes["adult_partners"] = wiring["adult_partners"]
    if wiring["library_root"]:
        current_root = (runtime.get("reading") or {}).get("library_root")
        if current_root != wiring["library_root"]:
            changes["library_root"] = wiring["library_root"]
    if dry_run or not changes:
        after = before
    else:
        from golem_loop import transaction
        from golem_loop_modules.cache import runtime_config

        with transaction(db) as connection:
            config = runtime_config(connection, wiring["character_id"])
            if "adult_partners" in changes:
                config["adult_partners"] = list(changes["adult_partners"])
            if "library_root" in changes:
                reading = dict(config.get("reading") or {})
                books = reading.get("books")
                progress = reading.get("progress")
                reading["library_root"] = changes["library_root"]
                if books is not None:
                    reading["books"] = books
                if progress is not None:
                    reading["progress"] = progress
                config["reading"] = reading
            connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        after = _snapshot_identity(db, wiring["profile_dir"])
    for key in ("files", "character_id", "host_context_guid", "reading_books", "reading_progress", "durable"):
        if before[key] != after[key]:
            raise RuntimeError(f"Host wiring mutated protected character state: {key}")
    return changes


def provision(args):
    wiring = resolve_wiring(args)
    planned = []
    chat_dir = Path(wiring["chat_dir"])
    heartbeat_dir = Path(wiring["heartbeat_dir"])
    yaml_text = _host_yaml(wiring)
    planned.append(wiring["host_yaml"])
    if not args.dry_run:
        chat_dir.mkdir(parents=True, exist_ok=True)
        Path(wiring["host_yaml"]).write_text(yaml_text, encoding="utf-8")
        Path(wiring["lock_file"]).parent.mkdir(parents=True, exist_ok=True)
    for name in CHAT_SCRIPTS:
        _write_executable(chat_dir / name, RENDERERS[name](wiring), args.dry_run, planned)
    for name in HEARTBEAT_SCRIPTS:
        _write_executable(heartbeat_dir / name, HEARTBEAT_RENDERERS[name](), args.dry_run, planned)
    changes = wire_runtime(wiring, args.dry_run)
    result = {
        "status": "dry_run" if args.dry_run else "wired",
        "character_id": wiring["character_id"],
        "chat_dir": wiring["chat_dir"],
        "heartbeat_dir": wiring["heartbeat_dir"],
        "lock_file": wiring["lock_file"],
        "files": planned,
        "runtime_updates": changes,
        "initialized": False,
        "bound_context": False,
    }
    print(json.dumps(result, indent=2))
    return 0


def build_event(args):
    if not args.id or not EVENT_ID_RE.fullmatch(args.id) or args.id.startswith("idle:"):
        raise ValueError("Event id must be nonempty, cannot begin with idle:, and may use letters, digits, . _ : -")
    if args.medium not in MEDIUMS:
        raise ValueError("medium must be text or voice")
    if not isinstance(args.message, str) or not args.message.strip():
        raise ValueError("Incoming message text is required")
    event = {
        "id": args.id,
        "kind": "incoming",
        "context": args.message,
        "relationship_target": _speaker_key(args.speaker_key),
        "medium": args.medium,
    }
    if args.depiction:
        if args.depiction not in DEPICTIONS:
            raise ValueError("depiction must be explicit, fade_to_black, sfw, or none")
        if args.depiction != "none":
            event["depiction"] = args.depiction
    if args.scene_characters:
        roster = json.loads(args.scene_characters)
        if not isinstance(roster, list) or not roster or not all(isinstance(item, str) and item.strip() for item in roster):
            raise ValueError("scene_characters must be a nonempty JSON array of ids")
        event["scene_characters"] = roster
    if args.senses:
        senses = json.loads(args.senses)
        _validate_senses(senses)
        event["stimulus"] = {"senses": senses}
    if args.note_host:
        if not isinstance(args.note_host, str) or not args.note_host.strip():
            raise ValueError("note-host must be nonempty text")
        event["host_notes"] = args.note_host
    print(json.dumps(event, ensure_ascii=False, separators=(",", ":")))
    return 0


def _validate_senses(senses):
    if not isinstance(senses, dict) or senses.keys() - SENSE_PROFILES.keys():
        raise ValueError("senses must map sight, hearing, smell, taste, or touch to observations")
    extras = {"taste": ("aroma",), "touch": ("region", "contact")}
    for sense, observation in senses.items():
        extra = extras.get(sense, ())
        sensory_sample(observation, f"senses.{sense}", SENSE_PROFILES[sense][3], extra=extra)
        if sense == "taste" and isinstance(observation, dict) and "aroma" in observation:
            sensory_sample(observation["aroma"], "senses.taste.aroma", SENSE_PROFILES["smell"][3])
        if sense == "touch" and isinstance(observation, dict):
            contact = observation.get("contact")
            if contact is not None and contact not in ("person", "object", "unspecified"):
                raise ValueError("senses.touch.contact must be person, object, or unspecified")


def world_check(path):
    snapshot = json.loads(Path(path).read_text(encoding="utf-8"))
    print(json.dumps(world.inventory(snapshot), ensure_ascii=False, separators=(",", ":")))
    return 0


def audit(db, limit):
    if limit < 1:
        raise ValueError("--limit must be positive")
    database = Path(db).resolve(strict=True)
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as connection:
        rows = connection.execute(
            """SELECT decision FROM events
               WHERE status='resolved' AND decision IS NOT NULL
               ORDER BY due DESC, rowid DESC LIMIT ?""",
            (limit,),
        ).fetchall()
    decisions = [json.loads(row[0]) for row in rows]
    report = []
    for name, path in AUDIT_CHANNELS:
        filed = 0
        for decision in decisions:
            if _json_path(decision, path) is not None:
                filed += 1
        report.append({"channel": name, "filed": filed, "resolved_turns": len(decisions)})
    silent = [row["channel"] for row in report if row["filed"] == 0]
    ignored = [row["channel"] for row in report
               if row["channel"] in ("relationship_change", "goal_updates") and row["filed"]]
    print(json.dumps({
        "resolved_turns": len(decisions),
        "channels": report,
        "silent_channels": silent,
        "ignored_key_hits": ignored,
    }, indent=2))
    return 0


def _json_path(data, path):
    current = data
    for part in path[2:].split("."):
        if not isinstance(current, dict) or part not in current:
            return None
        current = current[part]
    return current


def queue_report(db):
    database = Path(db).resolve(strict=True)
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as connection:
        connection.row_factory = sqlite3.Row
        pending = connection.execute("SELECT id FROM events WHERE status='pending'").fetchone()
        queued = [dict(row) for row in connection.execute(
            "SELECT id, due, json_extract(input, '$.kind') AS kind FROM events WHERE status='queued' ORDER BY due, rowid"
        )]
        parked = []
        if connection.execute("SELECT 1 FROM sqlite_master WHERE name='operator_queue_state' AND type='table'").fetchone():
            parked = [dict(row) for row in connection.execute(
                "SELECT event_id, failures, parked, last_error FROM operator_queue_state ORDER BY event_id"
            )]
    print(json.dumps({
        "pending": pending["id"] if pending else None,
        "queued": queued,
        "operator_queue": parked,
    }, indent=2))
    return 0


def build_parser():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command")

    provision_parser = commands.add_parser("provision", help="Generate host wrappers for one initialized character")
    provision_parser.add_argument("--root", type=Path, help="Host folder that holds characters/, helpers, and heartbeat/")
    provision_parser.add_argument("--character-id")
    provision_parser.add_argument("--speaker-key")
    provision_parser.add_argument("--characters-dir", type=Path)
    provision_parser.add_argument("--lock-file", type=Path)
    provision_parser.add_argument("--context-file", type=Path)
    provision_parser.add_argument("--library-root", type=Path)
    provision_parser.add_argument("--adult-partners", help="Comma-separated verified adult human speaker keys")
    provision_parser.add_argument("--world-poll", type=Path)
    provision_parser.add_argument("--heartbeat-interval", type=int)
    provision_parser.add_argument("--wiring-file", type=Path, help="Optional infrastructure-only YAML wiring file")
    provision_parser.add_argument("--simulacra-dir", type=Path)
    provision_parser.add_argument("--python", type=Path)
    provision_parser.add_argument("--dry-run", action="store_true")

    event_parser = commands.add_parser("event", help="Validate say.sh flags and print the incoming event JSON")
    event_parser.add_argument("--id", required=True)
    event_parser.add_argument("--speaker-key", required=True)
    event_parser.add_argument("--medium", default="text")
    event_parser.add_argument("--message", required=True)
    event_parser.add_argument("--senses")
    event_parser.add_argument("--depiction")
    event_parser.add_argument("--scene-characters")
    event_parser.add_argument("--note-host")

    world_parser = commands.add_parser("world-check", help="Validate a world-poll inventory JSON file")
    world_parser.add_argument("inventory", type=Path)

    audit_parser = commands.add_parser("audit", help="Report decision-channel utilization")
    audit_parser.add_argument("--db", type=Path, required=True)
    audit_parser.add_argument("--limit", type=int, default=50)

    queue_parser = commands.add_parser("queue", help="Show pending, queued, and operator-queue events")
    queue_parser.add_argument("--db", type=Path, required=True)
    return parser


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    parser = build_parser()
    # Default to provision so `python scripts/run.py host-wiring --root ...` works.
    if not argv or argv[0] in ("-h", "--help"):
        parser.print_help()
        return 0 if argv else 1
    if argv and argv[0] not in ("provision", "event", "world-check", "audit", "queue", "-h", "--help"):
        argv = ["provision", *argv]
    args = parser.parse_args(argv)
    try:
        if args.command == "provision":
            return provision(args)
        if args.command == "event":
            return build_event(args)
        if args.command == "world-check":
            return world_check(args.inventory)
        if args.command == "audit":
            return audit(args.db, args.limit)
        if args.command == "queue":
            return queue_report(args.db)
        parser.print_help()
        return 1
    except (OSError, ValueError, json.JSONDecodeError, sqlite3.Error, yaml.YAMLError) as exc:
        print(str(exc), file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
