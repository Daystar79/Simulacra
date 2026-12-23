#!/usr/bin/env bash
# setup_grokbot.sh — prepare a Grok Bot (or any AI agent with a persistent VM)
# to install the Simulacra/Golem stack on its own machine.
#
# The bot does the actual installation on its VM using the audited prompt in
# GrokBot.md. This script verifies local prerequisites and prints/exports the
# exact prompt to paste into the bot.
#
# Usage:
#   deploy/setup_grokbot.sh            # print the prompt to stdout
#   deploy/setup_grokbot.sh --check    # only verify this machine's prerequisites
#   deploy/setup_grokbot.sh --out FILE # write the prompt to FILE
set -euo pipefail
SOURCE="${BASH_SOURCE[0]}"
REPO_ROOT="$(cd "$(dirname "$SOURCE")/.." && pwd)"

OUT=""
CHECK_ONLY=0
for arg in "$@"; do
  case "$arg" in
    --check) CHECK_ONLY=1 ;;
    --out) shift_needed=1 ;;
    *) if [ "${shift_needed:-0}" = "1" ]; then OUT="$arg"; shift_needed=0; else echo "unknown argument: $arg" >&2; exit 2; fi ;;
  esac
done

check() {
  local ok=1
  command -v python3 >/dev/null 2>&1 || { echo "MISSING: python3" >&2; ok=0; }
  command -v git >/dev/null 2>&1 || { echo "MISSING: git" >&2; ok=0; }
  python3 -c 'import yaml' 2>/dev/null || echo "NOTE: PyYAML not installed for $(command -v python3 || echo python3) — the venv step in the prompt installs it." >&2
  [ "$ok" -eq 1 ] && echo "Prerequisites OK on this machine."
  return 0
}

if [ "$CHECK_ONLY" -eq 1 ]; then
  check
  exit 0
fi

check

PROMPT_FILE="$(mktemp /tmp/grokbot-prompt.XXXXXX.md)"
# Extract the fenced prompt block from GrokBot.md (the ```text ... ``` block).
awk '/^```text$/{flag=1;next}/^```$/{if(flag){flag=0}}flag' "$REPO_ROOT/GrokBot.md" > "$PROMPT_FILE"
[ -s "$PROMPT_FILE" ] || { echo "ERROR: could not extract prompt from $REPO_ROOT/GrokBot.md" >&2; exit 1; }

if [ -n "$OUT" ]; then
  cp "$PROMPT_FILE" "$OUT"
  echo "Prompt written to $OUT"
else
  echo "----- Paste the following into the Grok Bot -----"
  cat "$PROMPT_FILE"
  echo "------------------------------------------------"
fi
rm -f "$PROMPT_FILE"
echo "After the bot finishes, verify on its VM with: deploy/setup_vm.sh (already idempotent) and 'golem loop ... status/pending'."
