#!/usr/bin/env bash
# setup_vm.sh — full Simulacra/Golem persistent-runtime setup on a Linux VM.
#
# Usage:
#   deploy/setup_vm.sh [--with-characters]
#
# Environment overrides:
#   SIMULACRA_DIR   existing checkout (default: this repo)
#   SIMULACRA_DATA  durable data root (default: ~/simulacra)
#   CHARACTERS_DIR  profiles root    (default: $SIMULACRA_DATA/characters)
#
# What it does:
#   1. venv + pinned deps + test suite + validator
#   2. provisions starter characters (optional) without touching existing state
#   3. writes a cron heartbeat snippet and verifies status/pending/wake-status
set -euo pipefail
SOURCE="${BASH_SOURCE[0]}"
# shellcheck source=lib/common.sh
source "$(cd "$(dirname "$SOURCE")" && pwd)/lib/common.sh"

WITH_CHARACTERS=0
for arg in "$@"; do
  case "$arg" in
    --with-characters) WITH_CHARACTERS=1 ;;
    *) fail "unknown argument: $arg" ;;
  esac
done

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

HEARTBEAT="$SIMULACRA_DATA/heartbeat.cron"
cat > "$HEARTBEAT" <<EOF
# Simulacra heartbeat — install with: crontab $HEARTBEAT
# Runs the stdlib host driver once per hour; it wakes due characters and
# resolves pending decisions. Use deploy/hosts/cli_host.py --help for options.
0 * * * * $SIMULACRA_DIR/.venv/bin/python $DEPLOY_ROOT/deploy/hosts/cli_host.py --repo $SIMULACRA_DIR --characters-dir $CHARACTERS_DIR --all --once >> $SIMULACRA_DATA/heartbeat.log 2>&1
EOF
log "Wrote heartbeat snippet to $HEARTBEAT (install with: crontab $HEARTBEAT)"

log "VM setup complete."
log "  checkout:    $SIMULACRA_DIR (venv: $SIMULACRA_DIR/.venv)"
log "  data root:   $SIMULACRA_DATA"
log "  characters:  $CHARACTERS_DIR"
log "Next: provision a character (see deploy/README.md) and wire your host's decide() callback per INSTALLATION.md."
