# SimulacraRust

Rust port of [Simulacra](https://github.com/) Golem + Icarus SLM host, with
MFP (Model Function Protocol) hooks for external tooling.

## Crates

| Crate | Lines | Tests | Ported from |
|---|---|---|---|
| `simulacra-physiology` | 1,466 | 30 | `golem_physiology.py`, `golem_time.py` |
| `simulacra-core` | 2,377 | 45 | `golem_somatic.py`, decision validation from `lifecycle.py` |
| `simulacra-voice` | 2,056 | 47 | `golem_voice.py` |
| `simulacra-memory` | 2,569 | 21 | `golem_memory.py`, `recall.py`, `learning.py`, `residue.py` |
| `simulacra-goals` | 712 | 7 | `goal_evolution.py`, `relationship_memory.py` |
| `simulacra-loop` | ~13,000 | 99 | `golem_loop.py`, `golem_loop_modules/*`, `golem.py`, `golem_stages/*` |
| `icarus-host` | ~3,500 | 44 | `icarus/*.py` (config, contract, decision, loop_host, slm_client) |
| `mfp` | ~2,000 | 56 | **New** — Model Function Protocol |
| `simulacra-cli` | ~180 | — | CLI binary |

**Total: ~28,000 lines of Rust, 349 tests, 0 failures.**

## MFP — Model Function Protocol

The `mfp` crate provides hooks that let the SLM call external tools during a turn:

| Tool | Actions | Backend trait |
|---|---|---|
| `imaging` | `generate` | `ImageGenerator` |
| `web_search` | `search` | `WebSearcher` |
| `file_io` | `read`, `write`, `list`, `delete` | `FileIo` (sandboxed) |
| `tts_stt` | `tts`, `stt` | `SpeechEngine` |
| `calendar` | `list`, `create`, `delete` | `CalendarBackend` |
| `notifications` | `send` | `Notifier` |

Each tool has a trait for host-implemented backends plus a mock for testing.
Use `mfp::dispatcher::mock_dispatcher()` for a ready-made registry, or build
your own with `MfpRegistry::new()` + `register(tool)`.

## Build & Test

```bash
cargo build --workspace
cargo test --workspace
```

## CLI

```bash
# Initialize a character
simulacra-cli --characters-dir ./characters --character-id maren init --card maren.yaml

# Check status / pending events
simulacra-cli --db ./characters/maren/runtime.sqlite3 status
simulacra-cli --db ./characters/maren/runtime.sqlite3 pending

# Validate a decision JSON
simulacra-cli validate-decision --event-id evt_123 decision.json

# Validate a somatic map
simulacra-cli validate-somatic somatic.json

# List MFP tools
simulacra-cli mfp-tools

# Dispatch an MFP call
echo '{"id":"...","tool":"web_search","action":"search","args":{"query":"rust lang"}}' | simulacra-cli mfp-call
```
