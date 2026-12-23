#!/usr/bin/env bash
# setup_pc.sh — local PC deployment (Linux / macOS / Windows via Git Bash or WSL).
# Sets up the deterministic runtime plus the stdlib CLI host driver.
#
# Usage:
#   deploy/setup_pc.sh [--with-characters] [--slm]
#
# Environment overrides:
#   SIMULACRA_DIR, SIMULACRA_DATA, CHARACTERS_DIR  (see lib/common.sh)
set -euo pipefail
SOURCE="${BASH_SOURCE[0]}"
# shellcheck source=lib/common.sh
source "$(cd "$(dirname "$SOURCE")" && pwd)/lib/common.sh"

WITH_CHARACTERS=0
WITH_SLM=0
for arg in "$@"; do
  case "$arg" in
    --with-characters) WITH_CHARACTERS=1 ;;
    --slm) WITH_SLM=1 ;;
    *) fail "unknown argument: $arg" ;;
  esac
done

export CHARACTER_ID="${CHARACTER_ID:-rowan_chen}"
require_python
require_repo
make_venv "$SIMULACRA_DIR/.venv"
run_tests

mkdir -p "$SIMULACRA_DATA" "$CHARACTERS_DIR"

if [ "$WITH_CHARACTERS" -eq 1 ]; then
  provision_character mira_vale "$SIMULACRA_DIR/Examples/characters/mira_vale.yaml"
  provision_character rowan_chen "$SIMULACRA_DIR/Examples/characters/rowan_chen.yaml"
  verify_character mira_vale
  verify_character rowan_chen
fi

cat > "$SIMULACRA_DATA/pc-host.sh" <<EOF
#!/usr/bin/env bash
# Drive one wake cycle for a character with the stdlib CLI host.
# Replace the default mock decide with --decide-cmd pointing at your LLM/SLM adapter.
set -euo pipefail
$SIMULACRA_DIR/.venv/bin/python $DEPLOY_ROOT/deploy/hosts/cli_host.py \\
  --repo $SIMULACRA_DIR --characters-dir $CHARACTERS_DIR \\
  --character-id "\${1:-$CHARACTER_ID}" --once "\${@:2}"
EOF
chmod +x "$SIMULACRA_DATA/pc-host.sh"

if [ "$WITH_SLM" -eq 1 ]; then
  "$DEPLOY_ROOT/deploy/setup_slm.sh" --characters-dir "$CHARACTERS_DIR"
fi

log "PC setup complete."
log "  host driver: $SIMULACRA_DATA/pc-host.sh (try: $SIMULACRA_DATA/pc-host.sh mira_vale)"
log "  CLI loop:    $SIMULACRA_DIR/.venv/bin/python $SIMULACRA_DIR/scripts/run.py golem loop --characters-dir $CHARACTERS_DIR --character-id <id> status"
