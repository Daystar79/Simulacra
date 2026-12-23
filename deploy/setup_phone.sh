#!/usr/bin/env bash
# setup_phone.sh — phone-based deployment probe and partial setup.
#
# STATUS: no mobile host exists in this repo. The deterministic Golem runtime is
# pure Python 3.10+ + PyYAML, so on Termux (Android) the loop itself can run
# on-device; this script sets that up. What is MISSING (new submodules needed):
#   1. On-device SLM adapter (quantized 3B–7B via llama.cpp/MLC/ollama-mobile)
#      implementing Framework/LLM_SLM_CONTRACT.md section 5.
#   2. Mobile host adapter: message intake, delivery, and wakelock-aware
#      scheduling (Android kills background processes; iOS is stricter still).
#   3. iOS: no supported path at all (no sideloadable long-running Python
#      runtime) — would need a native app or a companion server.
set -euo pipefail
SOURCE="${BASH_SOURCE[0]}"
PRE_CHARACTERS_DIR="${CHARACTERS_DIR:-}"
# shellcheck source=lib/common.sh
source "$(cd "$(dirname "$SOURCE")" && pwd)/lib/common.sh"

OS_NAME="$(uname -s 2>/dev/null || echo unknown)"
log "Detected OS: $OS_NAME"

case "$OS_NAME" in
  Linux)
    if [ -n "${PREFIX:-}" ] && [ -d "$PREFIX/com.termux" ]; then
      log "Termux (Android) detected."
      if ! command -v python3 >/dev/null 2>&1; then
        log "Run: pkg install python python-pip && pip install pyyaml"
        fail "python3 missing in Termux"
      fi
      require_python
      require_repo
      export SIMULACRA_DATA="$HOME/simulacra"
      export CHARACTERS_DIR="${PRE_CHARACTERS_DIR:-$SIMULACRA_DATA/characters}"
      export CHARACTER_ID="${CHARACTER_ID:-rowan_chen}"
      mkdir -p "$SIMULACRA_DATA" "$CHARACTERS_DIR"
      "$PY" -c 'import yaml' 2>/dev/null || "$PY" -m pip install --quiet -r "$SIMULACRA_DIR/requirements.txt"
      provision_character "$CHARACTER_ID" "$SIMULACRA_DIR/Examples/characters/rowan_chen.yaml"
      log "On-device loop ready: golem loop --characters-dir $CHARACTERS_DIR --character-id $CHARACTER_ID status"
      log "GAPS: on-device SLM adapter + wakelock-aware scheduler (see header)."
      log "Use 'termux-wake-lock' during sessions; expect background suspension otherwise."
    else
      log "Linux phone/handheld without Termux: install Termux (F-Droid) first, then rerun."
      fail "Termux environment not detected (\$PREFIX/com.termux missing)"
    fi
    ;;
  Darwin)
    # iPhone/iPad via a-Shell / iSH; no long-running background execution.
    log "iOS detected — no supported deployment path (see header gap 3)."
    fail "iOS: use a companion server (setup_vm.sh) and deliver over the network, or run a native app submodule."
    ;;
  *)
    fail "Unsupported phone OS: $OS_NAME. Use setup_pc.sh on a desktop, or run setup_vm.sh on a server."
    ;;
esac
