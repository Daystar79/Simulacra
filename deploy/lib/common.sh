# Shared helpers for Simulacra deploy scripts. Source this file; do not run it.

# Repo root = parent of deploy/
DEPLOY_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

# Allow callers to point at an existing checkout; default to this repo.
export SIMULACRA_DIR="${SIMULACRA_DIR:-$DEPLOY_ROOT}"
# Durable data root (characters, venv extras). Override per target.
export SIMULACRA_DATA="${SIMULACRA_DATA:-$HOME/simulacra}"
export CHARACTERS_DIR="${CHARACTERS_DIR:-$SIMULACRA_DATA/characters}"
# CHARACTER_ID stays unset unless the caller sets it; each setup script applies
# its own default so the default card and character ID always match.
export CHARACTER_ID="${CHARACTER_ID:-}"

log()  { printf '[setup] %s\n' "$*"; }
fail() { printf '[setup] ERROR: %s\n' "$*" >&2; exit 1; }

require_python() {
  if command -v python3 >/dev/null 2>&1; then
    PY=python3
  elif command -v python >/dev/null 2>&1; then
    PY=python
  else
    fail "Python 3 not found on PATH. Install Python 3.12+ first."
  fi
  "$PY" -c 'import sys; sys.exit(0 if sys.version_info >= (3, 10) else 1)' \
    || fail "Python 3.10+ required (3.12 recommended); found $("$PY" -V 2>&1)."
  log "Using $("$PY" -V 2>&1): $PY"
}

require_repo() {
  [ -f "$SIMULACRA_DIR/scripts/run.py" ] || fail "Simulacra checkout not found at SIMULACRA_DIR=$SIMULACRA_DIR"
  [ -f "$SIMULACRA_DIR/requirements.txt" ] || fail "requirements.txt missing in $SIMULACRA_DIR"
  log "Simulacra checkout: $SIMULACRA_DIR"
}

make_venv() {
  # make_venv <venv-path>
  local venv="$1"
  if [ ! -x "$venv/bin/python" ]; then
    log "Creating venv at $venv"
    "$PY" -m venv "$venv" || fail "venv creation failed"
  fi
  "$venv/bin/python" -m pip install --quiet -r "$SIMULACRA_DIR/requirements.txt" \
    || fail "pip install -r requirements.txt failed"
  export SIM_PY="$venv/bin/python"
  log "Dependencies installed into $venv"
}

run_tests() {
  log "Running test suite and validator"
  (cd "$SIMULACRA_DIR" && "$SIM_PY" -m unittest discover -s tests) || fail "unittest discover failed"
  (cd "$SIMULACRA_DIR" && "$SIM_PY" scripts/run.py validate) || fail "run.py validate failed"
  log "Tests and validator passed"
}

golem() {
  # golem <args...> — run the loop CLI with the venv python.
  (cd "$SIMULACRA_DIR" && "$SIM_PY" scripts/run.py golem loop "$@")
}

provision_character() {
  # provision_character <character-id> <card-path>
  local cid="$1" card="$2"
  if [ -f "$CHARACTERS_DIR/$cid/runtime.sqlite3" ]; then
    log "Character '$cid' already provisioned at $CHARACTERS_DIR/$cid — keeping existing state"
    return 0
  fi
  golem --characters-dir "$CHARACTERS_DIR" --character-id "$cid" init --card "$card" \
    || fail "init failed for character '$cid'"
  log "Provisioned character '$cid'"
}

verify_character() {
  # verify_character <character-id>
  local cid="$1"
  golem --characters-dir "$CHARACTERS_DIR" --character-id "$cid" status  >/dev/null || fail "status failed for '$cid'"
  golem --characters-dir "$CHARACTERS_DIR" --character-id "$cid" pending >/dev/null || fail "pending failed for '$cid'"
  golem --characters-dir "$CHARACTERS_DIR" --character-id "$cid" wake-status >/dev/null || fail "wake-status failed for '$cid'"
  log "Verified loop status for '$cid' (status/pending/wake-status OK)"
}
