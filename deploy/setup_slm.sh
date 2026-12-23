#!/usr/bin/env bash
# setup_slm.sh — wire a local SLM (3B–14B, e.g. via Ollama or llama.cpp) as the
# decision model on a PC or VM.
#
# STATUS: the deterministic Golem loop, the SLM packet contract
# (Framework/LLM_SLM_CONTRACT.md section 5), and the split-cache CLI
# (prepare --split-cache) all work today. What is MISSING is the inference
# adapter submodule that runs the model and returns contract-valid decision
# JSON. Until that exists, this script wires the loop with the mock decider so
# the full prepare -> decide -> resolve path is proven, and reports what the
# SLM adapter must implement.
#
# Usage:
#   deploy/setup_slm.sh [--characters-dir DIR]
set -euo pipefail
SOURCE="${BASH_SOURCE[0]}"
# shellcheck source=lib/common.sh
source "$(cd "$(dirname "$SOURCE")" && pwd)/lib/common.sh"

CHARACTERS_DIR="${CHARACTERS_DIR:-$SIMULACRA_DATA/characters}"
for arg in "$@"; do
  case "$arg" in
    --characters-dir) shift_needed=1 ;;
    *) if [ "${shift_needed:-0}" = "1" ]; then CHARACTERS_DIR="$arg"; shift_needed=0; fi ;;
  esac
done

export CHARACTER_ID="${CHARACTER_ID:-rowan_chen}"
require_python
require_repo

if [ ! -x "$SIMULACRA_DIR/.venv/bin/python" ]; then
  make_venv "$SIMULACRA_DIR/.venv"
fi
export SIM_PY="$SIMULACRA_DIR/.venv/bin/python"

log "Detecting local model runtimes..."
FOUND=0
if command -v ollama >/dev/null 2>&1; then
  log "  ollama found: $(ollama --version 2>/dev/null || echo '?')"
  FOUND=1
fi
if command -v llama-cli >/dev/null 2>&1 || command -v llama-server >/dev/null 2>&1; then
  log "  llama.cpp found"
  FOUND=1
fi
[ "$FOUND" -eq 1 ] || log "  no local runtime detected (install Ollama or llama.cpp to run an SLM)"

cat > "$SIMULACRA_DATA/slm-host.sh" <<EOF
#!/usr/bin/env bash
# SLM host driver. The mock decider proves loop wiring; replace --decide-cmd
# with your adapter command (reads packet JSON on stdin, writes decision JSON
# on stdout) once the SLM adapter submodule exists.
set -euo pipefail
$SIM_PY $DEPLOY_ROOT/deploy/hosts/cli_host.py \\
  --repo $SIMULACRA_DIR --characters-dir $CHARACTERS_DIR \\
  --character-id "\${1:-$CHARACTER_ID}" --once "\${@:2}"
EOF
chmod +x "$SIMULACRA_DATA/slm-host.sh"

log "SLM loop wired (mock decider): $SIMULACRA_DATA/slm-host.sh <character-id>"
log ""
log "GAP — SLM adapter submodule required for real inference. It must:"
log "  1. read the Compact Decision Packet (or static_prefix/dynamic_turn with --split-cache)"
log "  2. run the local model per Framework/LLM_SLM_CONTRACT.md section 5 (SLM playbook)"
log "  3. return decision JSON with id, character_id, signed body_check, optional reply"
log "  4. be passed as: cli_host.py --decide-cmd '<adapter command>'"
log "Until then, --decide-cmd accepts any compatible command; the mock proves the loop."
