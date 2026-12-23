# Deployment setup scripts

One-command setup for each supported host target. All scripts are idempotent,
use the repository's own entry points (`scripts/run.py golem loop ...`), and
never overwrite existing character state (SQLite DBs, cards, logs).

These scripts deploy the **runtime** (Simulacra/Golem). To distribute the
writing framework into book folders, use the separate `deploy_framework.py`
(`python3 scripts/run.py deploy`) — different concern.

## Target matrix

| Target | Script | Status |
|---|---|---|
| Linux VM (any AI agent with a VM: GrokBot, Muse on VM, generic) | `setup_vm.sh` | Works today |
| Muse.AI host | `setup_muse.sh` | Works today (docs-driven, `Muse.AI/INSTALLATION.md`) |
| Grok Bot / AI agent with a persistent computer | `setup_grokbot.sh` | Works today — prints the audited prompt from `GrokBot.md` |
| PC (Linux/macOS/Windows WSL/Git Bash), CLI host | `setup_pc.sh` | Works today with stdlib `hosts/cli_host.py` |
| PC with local SLM (Ollama / llama.cpp) | `setup_slm.sh` | Loop wiring works; **SLM inference adapter is a missing submodule** |
| Phone (Android/Termux) | `setup_phone.sh` | Runtime partially works on Termux; **mobile host + on-device SLM are missing submodules** |
| Phone (iOS) | `setup_phone.sh` | **Not supported** — needs native app or companion server |

## Quick start

```bash
# Linux VM, full runtime + starter characters + cron heartbeat snippet:
deploy/setup_vm.sh --with-characters

# Muse.AI host (run inside Muse's workspace machine):
deploy/setup_muse.sh

# Grok Bot: print the prompt to paste into the bot:
deploy/setup_grokbot.sh

# Local PC with CLI host:
deploy/setup_pc.sh --with-characters

# Local SLM wiring (mock decider until the adapter submodule lands):
deploy/setup_pc.sh --with-characters --slm
```

Common environment overrides: `SIMULACRA_DIR` (checkout), `SIMULACRA_DATA`
(data root), `CHARACTERS_DIR` (profiles), `CHARACTER_ID`.

## How a host drives the loop

```
wake-status → prepare [--event -] → decide(request) → resolve --receipt -
```

`deploy/hosts/cli_host.py` implements this with the stdlib only. Its default
`decide` is a wiring-proof mock; pass `--decide-cmd '<command>'` to plug in a
model adapter that reads the packet JSON on stdin and writes decision JSON on
stdout (see `Framework/LLM_SLM_CONTRACT.md` §4–5).

## Gaps requiring new code / submodules

These segments are intentionally **not** built here; they are owned by the
Threshhold / Rust Layer projects. This repo stays scoped to the deterministic
runtime and host wiring.

1. **SLM inference adapter** — nothing in this repo runs a local model and
   returns contract-valid decision JSON. Handled in the Rust Layer. Until it
   lands, `setup_slm.sh` proves the loop with a mock decider and
   `--decide-cmd '<adapter>'` is the plug-in point; contract and
   `--split-cache` packet are ready (`Framework/LLM_SLM_CONTRACT.md` §5).
2. **Mobile host adapter (Android)** — message intake, delivery dedupe, and
   wakelock-aware scheduling on Termux. Handled in Threshhold. The
   deterministic loop itself runs on-device.
3. **iOS deployment** — no long-running Python runtime; requires a native app
   (Threshhold) or a companion server (`setup_vm.sh`) with network delivery.
4. **Muse.AI / GrokBot one-shot automation** — today these targets receive
   docs/prompts, not a scripted install; the bot performs the install using
   `SETUP.md` phases.
