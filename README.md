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

**Total: ~29,000 lines of Rust, 409 tests, 0 failures.**

## MFP — Model Function Protocol

The `mfp` crate defines the tool protocol (requests, dispatcher, tool traits).
**It is not yet wired into the decision grammar** — no turn calls these tools
automatically; a host drives `MfpDispatcher` explicitly.

| Tool | Actions | Backend trait |
|---|---|---|
| `imaging` | `generate` | `ImageGenerator` |
| `web_search` | `search` | `WebSearcher` |
| `file_io` | `read`, `write`, `list`, `delete` | `FileIo` (sandboxed) |
| `tts_stt` | `tts`, `stt` | `SpeechEngine` |
| `calendar` | `list`, `create`, `delete` | `CalendarBackend` |
| `notifications` | `send` | `NotificationChannel` (gated) or `Notifier` (mock) |

Each tool has a trait for host-implemented backends plus a mock for testing.
Use `mfp::dispatcher::mock_dispatcher()` for a ready-made registry, or build
your own with `MfpRegistry::new()` + `register(tool)`.

Policy (enforced by a governed dispatcher, `MfpDispatcher::with_policy`):

- **Identity** — every request carries a host-supplied `RequestIdentity`
  (character/event/turn). Identity in the payload is stripped; the model
  cannot spoof whose room it is in.
- **Grants** — per character, per tool, per action (`GrantPolicy`, `"*"` for
  all actions of a tool). Default deny; refusals return `unauthorized`,
  `quiet_hours`, or `rate_limited` — distinct from tool failures.
- **Sandbox** — `file_io` confines to a root; symlink escapes (including
  dangling links) fail closed; reads and writes are size-capped; delete moves
  to `.trash` (recoverable); roots containing character profiles are refused.
- **Timeouts** — `with_timeout` bounds every call; a slow backend returns
  `timeout` and the turn continues.
- **Provenance & side effects** — with a `ToolLedger` attached, every call is
  recorded with runtime-stamped provenance (`source: "runtime"`, never from
  the payload). Side-effecting actions (`send`, `write`, `delete`, …) are
  queued and only executed by `execute_accepted` after the turn's decision is
  accepted; the request id is the idempotency key, so retries execute once.
- **Mocks** — mock backends report `is_mock()` and their results are stamped
  `_mock: true`, so mock data can't pass as a direct observation.
- **Notifications** — `notifications.send` only exists as `GatedNotifier`,
  which routes through a host-supplied `NotificationChannel` (the behavior
  gates: authorized contacts, quiet hours, claim-once). There is no raw
  model-callable send path.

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

# Dispatch an MFP call (payload, not args)
echo '{"id":"00000000-0000-0000-0000-000000000001","tool":"web_search","action":"search","payload":{"query":"rust lang"}}' | simulacra-cli mfp-call
```
