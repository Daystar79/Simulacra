# Architectural & Contract Decisions

Source: `threshold-build-check-2026-12-20.md` (Rust `71dde9d`, Python `f6123cb`).

## 2026-12-20 — Goals freeze at the morning reload (Decided by Rob)

**Decision:** Goals freeze into the cached core at the morning reload (the
24-hours-after-sleep reload directed on 2026-12-19). Growth folds in overnight
instead of churning the cached prefix mid-day.

**Consequence:** Do not re-litigate mid-day prefix churn for goals. The daily
saving is intentional.

## 2026-12-20 — `feels` split into `emotion` and `tell` (Decided by Rob)

**Decision:** `presentation` carries `emotion` and `tell` as separate fields,
each rendered as its own marked line. The somatic tell is the first thing a
small model drops under pressure; giving it its own field protects it.

**Consequence:**
- Rust `presentation` keeps `does`, `emotion`, `tell`, and `says`.
- Legacy `feels` keeps converting on the way in during repair (never silently
  dropped).
- Python (`Simulacra`) needs the matching `emotion` + `tell` split (tracked in
  Step 6) so a Rust decision using `tell` can replay cleanly through Python.

## 2026-12-20 — Repair contract & cross-runtime disagreement note (Step 6)

**Decision:** Repair lives host-side (in the host's decision parser, e.g.
`parse_decision_with_repairs`) and records every mutation in
`TurnStats.repairs`. `simulacra-loop::lifecycle::resolve` stays strict so
cross-runtime replay and diagnostics validate exact contracts. (The bundled
Icarus host crate was later removed; the runtime is host-agnostic.)

**Parity status (separate repo, `Simulacra` PR #51):**
- `Simulacra/scripts/golem_loop_modules/lifecycle.py` `render_presentation`
  now accepts `does` / `emotion` / `tell` / `says` with legacy `feels`, matching
  this crate field-for-field (same rejection message, same render order, same
  `none`/`n/a`/`null` skip), so a Rust decision using `emotion` or `tell`
  replays verbatim through Python once PR #51 merges.

## 2026-12-20 — Cache and stream status (Step 7)

- **`split_cache` wired:** `LoopHost::wake` now passes
  `split_cache: self.config.split_cache` into `WakeOptions`, activating the
  latched static prefix and frozen goals.
- **Surfaced timings:** a host wake now prints `{ "result": ..., "stats": ... }`
  with per-attempt `prefill_ms`, `decode_ms`, `decode_tokens_per_second`,
  token counts, and `repairs`.
- **Stream prompt injection waits:** `LoopHost::record_stream_turn` persists
  `StreamState`, but `build_messages` does **not** yet read from the stream.
  Wiring it waits on switching compaction from a byte ceiling to a token ceiling
  so compaction past the trigger cannot drop history beyond the state block.

## 2026-12-23 — Simulacra alignment port cb4e725..4b79214 (Vibe)

Ported Python `cb4e725`, `e29e2b7`, `0ad12bc`, `4b79214` (PRs #46-#48 + HEAD).
Behavioral parity except the standing deviations below; each port commit
message lists its full scope.

**Deviations kept (Rust intentional):**
- `presentation` keeps `does`/`emotion`/`tell`/`says`; the 2026-12-20
  `emotion` vs `feels` disagreement with Python is resolved by Simulacra
  PR #51, which ports the same split.
- `build_voice_guidance` carries no `active_mode`/`stance_cue`, so Python's
  constrained-mode removal and the `pending_request` voice_guidance rebuild
  have no Rust counterpart.
- `decision_context` projects repetition patterns raw (flags + opener)
  rather than through Python's `_plain_pattern` sentences; the new
  `repeated_voice_label` flag rides the same raw path.
- `appraisal_effects` lives on `tick.next_history` and `endocrine_state`
  under `autonomic_state`; `initiative::romantic_wants` reads both snapshot
  locations so either runtime shape works.
- `simulacra-core` and the (since-removed) host crate gained a `simulacra-voice` path
  dependency (for `split_reply_segments` and the pressure predicates),
  mirroring `lifecycle.py`'s import of `golem_voice`.
- Python 4b79214's `operator_queue.py` mirrors the existing Rust
  `simulacra_loop::operator_queue`; schemas and retry/clear/snapshot
  semantics verified identical, no Rust change.
- Python 4b79214's `ValueError` -> `PacketError` regeneration change was
  already Rust behavior (`LoopError::invalid` regenerates in the wake loop).

**Coordinate with Codex:** Rust `render_presentation` (HEAD 2c50a85) drops
whole marked beat lines inside `says`; if Python needs the same hardening,
it is a Python-side change.
