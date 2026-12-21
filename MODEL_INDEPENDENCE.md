# Model-independent cognition in Python

Implementation proposal for the Python 3.12+ runtime. Preserve the file-based CLI, SQLite profiles, resident hosts and existing `decide(request)` callbacks. Use the standard library and existing PyYAML dependency. Keep model libraries, accelerators and training tools outside the installed framework.

## Operating rule

Golem advances the body. Simulacra maintains the mind and handles subconscious selection. The SLM or LLM handles deliberate interpretation, competing desires, choices, subjective feelings and expression. A stock instruction model should be sufficient to run a character. Retain the custom-trained 4B model for compatibility and comparison.

For example, Golem can report fatigue while Simulacra recalls a promise to stay. The model can choose to break the promise, keep it, ask for help or stay silent. The runtime records what actually happens and preserves any unresolved tension.

## Phase 1 — Establish the baseline

Trace these paths using synthetic profiles, fixed timestamps and temporary SQLite databases.

| Path | Audit |
| --- | --- |
| `scripts/golem_loop.py` prepare and resolve | Inspect the exact JSON crossing stdin or a file and the receipt returned |
| `wake_character` and its callback | Compare resident and fresh-process decisions, including split cache mode |
| `scripts/golem_loop_modules/projection.py` | Inventory every projected key, its source, when it matters and its byte cost |
| `lifecycle.py` and `behavior.py` | Record required fields, defaults, side effects, rejection rules and replay behavior |

For each field mark whether it is a body observation, a mind-generated cue, a model choice or host bookkeeping. Record the cost of repeating unchanged data. Start with `python3 benchmarks/bench_runtime.py --events 100 --json /tmp/before.json`. Add callback counts and per-turn request/response byte counts. Record model token counts separately when the host supplies them.

## Phase 2 — Make attention selective

1. In `lifecycle.advance`, keep routine physiology, sleep progression, activity clocks and maintenance deterministic. Preserve existing pending events and the ordering of due events. Avoid model calls for unchanged idle state.
2. In `projection.build_packet_tiers` and `decision_context`, retain identity, boundaries, immediate stimulus, urgent needs and permitted choices. Use `recall.py`, `residue.py` and goal context to rank relevant associations and unfinished intentions. Deduplicate memories and omit low-priority repetition first. Preserve conflicting motives.
3. Give `prompt_cache_split` a stable identity prefix and a small changing turn. Support a complete standalone request for stateless hosts. Cache invalidation must be safe after edits, sleep, model changes and restarts.
4. Exercise awake idle → scheduled sleep → waking, an unsolicited initiative, a new message and an unavailable callback. Routine ticks must progress without a host. Leave a consequential choice pending when no host is available. Never generate a default reply.

## Phase 3 — Reduce what the host must return

Introduce an opt-in versioned projection for the CLI and resident path. Keep existing callers on the current contract. Use `TypedDict` for documented Python shapes and explicit runtime validation for untrusted JSON. Keep event ID, character binding, version and timestamps in a host-owned envelope. For file handoff require a matching pending receipt. Never attach a stale file to whichever event is currently pending.

An example of the proposed model-facing exchange follows. The callback adapter holds the receipt separately.

```json
{"perception":"A friend asks me to stay.","body":["exhausted"],"memory":["I promised to help."],"choices":["speak","act","decline","silence"]}
```

```json
{"says":"Give me a minute.","feels":"conflicted","does":"Pulls up a chair."}
```

Translate observable speech and movement to presentation. Treat feelings as subjective reports. Keep a deliberate silence distinct from empty output. Support new goals, memories, deferrals and plans when relevant. Require explicit validated behavior choices before dispatching effects. A statement about eating cannot trigger a physiological update by itself.

Keep `validated_body_check` strict for legacy callers. Introduce separate versioned validation, statistics and persistence for sparse reports. Distinguish unknown, explicitly denied and confirmed observations. Preserve their source. Test missing channels, contradictory evidence, duplicate delivery and replay before relaxing mandatory reporting. Update both `resolve` and `wake_character` in the same release.

## Phase 4 — Keep provider details in the host

Define a small optional `typing.Protocol` for host capabilities. Wrap existing callables with conservative defaults. Hosts choose chat templates, tokenizer budgets, stop sequences, reasoning delimiters, structured generation and caching. Allow plain JSON text or decoded dictionaries without requiring a provider SDK. Fail explicitly if mandatory context cannot fit.

Keep recovery scoped to `parse_decision_packet` in `db.py`. Separate complete private blocks first. Use `json.loads` with `object_pairs_hook` to detect duplicate keys before conversion. For decoded dictionaries require the supplying host to check duplicates during decoding. Permit only deterministic punctuation corrections outside strings and documented unambiguous aliases or wrappers. Reject conflicting fields, multiple decisions and truncation. Bound regeneration and return a concise error to file-based callers. Do not change generic settings or event readers.

Validate outside long-running inference calls, then recheck the pending event and host binding inside the existing staged transaction. Commit once. Keep raw private blocks out of receipts, memory and diagnostic logs.

## Phase 5 — Evaluate portability and personalization

- Run identical scenarios with the existing custom 4B model and at least two stock instruction models from different families, initially without LoRA. Include an offline interval and a model swap on a continuing profile.
- Compare the legacy and compact paths per model. Count tokens including retries, callback frequency, latency percentiles, first-pass validity and SQLite effects. Review continuity, agency and voice against the same scenario rubric. Require lower median token cost, zero idle callbacks, no duplicate effects, no leaked private text and no loss of required context before changing defaults.
- If an individual still needs voice tuning, evaluate an optional per-person LoRA on held-out examples using consented data. The host verifies the base model revision and adapter digest, isolates caches per person and unloads the adapter on switch. Test switching people and removing the adapter. Keep identity, relationships, memories and permissions in profile storage. Never require custom training for protocol compliance.

## Release and rollback

Extend `tests/test_golem_loop.py` with fake callbacks, subprocess CLI round trips, old database fixtures and interrupted wakes. Run `python3 -m unittest discover -s tests` and repeat the baseline benchmark with `--json /tmp/after.json`. Verify the deployed framework runs without an inference package. Exchange JSON fixtures with the Rust implementation and compare committed outcomes, including unknown body channels. Preserve the contract version of pending events during rollback. Route new events back to the legacy projection if a release gate fails.
