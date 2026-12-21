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

**Decision:** Repair lives host-side in `icarus-host`
(`parse_decision_with_repairs`) and records every mutation in
`TurnStats.repairs`. `simulacra-loop::lifecycle::resolve` stays strict so
cross-runtime replay and diagnostics validate exact contracts.

**Remaining disagreement (separate repo, `Simulacra` at `f6123cb`):**
- `Simulacra/scripts/golem_loop_modules/lifecycle.py:129-141` (`render_presentation`)
  still accepts only `{"does", "feels", "says"}` and rejects `emotion` / `tell`.
  Until that separate repo is updated to match Rob's Step 0 decision, a Rust
  decision using `emotion` or `tell` cannot replay verbatim through Python.

## 2026-12-20 — Cache and stream status (Step 7)

- **`split_cache` wired:** `LoopHost::wake` now passes
  `split_cache: self.config.split_cache` into `WakeOptions`, activating the
  latched static prefix and frozen goals.
- **Surfaced timings:** `icarus wake` now prints `{ "result": ..., "stats": ... }`
  with per-attempt `prefill_ms`, `decode_ms`, `decode_tokens_per_second`,
  token counts, and `repairs`.
- **Stream prompt injection waits:** `LoopHost::record_stream_turn` persists
  `StreamState`, but `build_messages` does **not** yet read from the stream.
  Wiring it waits on switching compaction from a byte ceiling to a token ceiling
  so compaction past the trigger cannot drop history beyond the state block.
