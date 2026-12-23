#!/usr/bin/env bash
# setup_muse.sh — configure this machine as a Muse.AI host for Simulacra/Golem.
#
# Follows Muse.AI/INSTALLATION.md: audited persistent workspace ~/workspace,
# checkout at ~/workspace/repos/Simulacra, character data under
# ~/workspace/simulacra. Idempotent; never overwrites existing character state.
#
# Environment overrides:
#   SIMULACRA_DIR   checkout (default: ~/workspace/repos/Simulacra, falls back to this repo)
#   CHARACTER_ID    character to provision/verify (default: rowan)
#   CARD          card YAML for init (default: Examples rowan_chen.yaml)
set -euo pipefail
SOURCE="${BASH_SOURCE[0]}"
PRE_CHARACTERS_DIR="${CHARACTERS_DIR:-}"
# shellcheck source=lib/common.sh
source "$(cd "$(dirname "$SOURCE")" && pwd)/lib/common.sh"

if [ -z "${SIMULACRA_DIR_OVERRIDE:-}" ] && [ ! -f "$HOME/workspace/repos/Simulacra/scripts/run.py" ]; then
  export SIMULACRA_DIR="$DEPLOY_ROOT"
else
  export SIMULACRA_DIR="${SIMULACRA_DIR:-$HOME/workspace/repos/Simulacra}"
fi
export SIMULACRA_DATA="$HOME/workspace/simulacra"
export CHARACTERS_DIR="${PRE_CHARACTERS_DIR:-$SIMULACRA_DATA/characters}"
CARD="${CARD:-$SIMULACRA_DIR/Examples/characters/rowan_chen.yaml}"
export CHARACTER_ID="${CHARACTER_ID:-rowan_chen}"

require_python
require_repo
make_venv "$SIMULACRA_DIR/.venv"
run_tests

mkdir -p "$CHARACTERS_DIR"
provision_character "$CHARACTER_ID" "$CARD"
verify_character "$CHARACTER_ID"

PROFILE_DIR="$CHARACTERS_DIR/$CHARACTER_ID"
mkdir -p "$PROFILE_DIR/host-context"
CONTEXT_FILE="$PROFILE_DIR/host-context/context.json"

cat > "$SIMULACRA_DATA/muse-commands.sh" <<EOF
# Muse.AI scheduled-job commands (source this in a Muse job or scheduler).
# Bind the character context with --context-file on every bound call.
export SIMULACRA_DIR="$SIMULACRA_DIR"
export CHARACTERS_DIR="$CHARACTERS_DIR"
export CHARACTER_ID="$CHARACTER_ID"
export CONTEXT_FILE="$CONTEXT_FILE"
export SIM_PY="$SIMULACRA_DIR/.venv/bin/python"

# Readiness check (run before starting a bound agent job):
#   \$SIM_PY \$SIMULACRA_DIR/scripts/run.py golem loop --characters-dir \$CHARACTERS_DIR --character-id \$CHARACTER_ID wake-status

# Scheduled wake (bound):
#   \$SIM_PY \$SIMULACRA_DIR/scripts/run.py golem loop --characters-dir \$CHARACTERS_DIR --character-id \$CHARACTER_ID --context-file \$CONTEXT_FILE prepare --split-cache

# Incoming message (event JSON on stdin):
#   echo '{"id":"<transport-id>","kind":"incoming","context":"<text>"}' | \$SIM_PY \$SIMULACRA_DIR/scripts/run.py golem loop --characters-dir \$CHARACTERS_DIR --character-id \$CHARACTER_ID --context-file \$CONTEXT_FILE prepare --event - --split-cache

# Resolve (decision JSON on stdin):
#   \$SIM_PY \$SIMULACRA_DIR/scripts/run.py golem loop --characters-dir \$CHARACTERS_DIR --character-id \$CHARACTER_ID --context-file \$CONTEXT_FILE resolve --receipt -

# Status / recovery after VM replacement:
#   \$SIM_PY \$SIMULACRA_DIR/scripts/run.py golem loop --characters-dir \$CHARACTERS_DIR --character-id \$CHARACTER_ID --context-file \$CONTEXT_FILE status
EOF

log "Muse.AI host setup complete."
log "  checkout:     $SIMULACRA_DIR"
log "  data root:    $SIMULACRA_DATA"
log "  profile:      $PROFILE_DIR"
log "  job commands: $SIMULACRA_DATA/muse-commands.sh"
log "Load $SIMULACRA_DIR/Muse.AI/SKILL.md as the character instruction source in Muse; keep desk SOUL.md/IDENTITY.md/MEMORY.md auto-load off for character turns."
