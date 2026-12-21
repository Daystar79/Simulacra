# Python executive decisions (opt-in v2)

The default host and CLI still use the legacy decision contract. Enable v2 for **new** events. Every pending event keeps the contract it started with, including across restarts. Finish outstanding v2 events before moving a database to a legacy-only host. There is no table migration.

## Run a turn

Use the same initialized database, boundary checks and context manifest as for a normal wake. A host can return a dictionary or JSON text.

```python
from scripts import golem_loop

def decide(view):
    # Replace this deterministic example with a provider call.
    return {"does": "Looks up.", "says": "Hello.", "feels": "curious"}

decide.capabilities = {"max_request_bytes": 8192, "format_retries": 1}
result = golem_loop.wake_character(db, decide, event=event, executive_mode=True)
```

A plain callable needs no capabilities. Set `split_cache=True` on the wake or in the capabilities dictionary to receive `static_prefix`, `prefix_hash` and `dynamic_turn`. Scope a provider cache by character, model revision, optional adapter revision and contract version as well as the prefix hash. Reload the prefix after a cache miss. Budgeting uses compact UTF-8 JSON bytes including the split wrapper. The smaller of the host and wake limits wins. The host still needs to check its tokenizer, template, context window and output reserve.

For the CLI, run these on an initialized database.

```sh
python3 scripts/run.py golem loop --db body.sqlite3 prepare --executive --event event.json
python3 scripts/run.py golem loop --db body.sqlite3 resolve answer.json --receipt
```

On a pending v2 turn, pass only `request` to the model. Retain `receipt` in host code. Construct `answer.json` with the exact returned receipt and the model's decision. The following receipt is illustrative.

```json
{"receipt":{"version":2,"id":"visitor","nonce":"copy-from-prepare"},"decision":{"says":"Hello."}}
```

Use `prepare` again without a new event to resume. A pending legacy event has no receipt and still requires the original IDs and complete body check. A stale v2 nonce fails even when event IDs match. A duplicate accepted decision returns the existing result without running effects twice. Treat receipts as correlation data. Existing host identity and profile checks still apply.

## Responsibility audit

| Authority | Sources and fields | Projection or resolution |
| --- | --- | --- |
| Host | Event ID, character ID, version, nonce, time, routing and delivery | Bind identity from the database. Keep the current receipt outside the prompt. Check the pending record inside the committing transaction. |
| Golem | Body, maintenance needs, acute cues, sleep, scheduled intake, activity | Preserve current body pressures and urgent needs. Omit the raw somatic map and telemetry. Honor existing dream, contact and due-event ordering before finishing scheduled sleep. |
| Simulacra | Identity, voice, dialect, constraints, goals, motivations, affect, impulse, relationship stance, prior choice | Use the existing ranked packet tiers and recall order. Keep the most relevant cue, then offer up to two recent events, distinct weaker memories and advisory context as space permits. Mandatory overflow fails explicitly. |
| Executive model | `says`, `does`, `feels`, `silence` and structured choices | Render speech and visible action. Keep subjective feeling in the private ledger and carry it into the next eligible perception. A feeling alone cannot resolve an empty choice. |
| Resolver | Behavior, activity, appraisal, experience, plans, goals, motivation, learning, recall, dreams, notebook and deferrals | Keep the existing structured validators, authorization and delivery rules. Dialogue alone never dispatches a tool. See `CHOICES` in `scripts/golem_loop_modules/executive.py` for accepted field names. |

For v2, a sparse `body_check` can explicitly report `ate` and `slept` as booleans and `sensation` as `felt` or `none`. Missing channels remain unknown unless structured evidence supplies a fact. The request stores evidence separately from the model report. Unknown channels have individual counters and do not count as all quiet. Legacy reports remain strict.

## Recovery and offline operation

- The decision reader removes balanced private blocks, rejects duplicate keys and permits trailing commas or a missing separator before a quoted key. The v2 adapter accepts a single decision wrapper and the legacy reply alias. Reject conflicting representations and truncated or multiple objects. For already-decoded dictionaries, check duplicates at the original decoder.
- Resident hosts may opt into zero to two format retries. Each retries the same event with a short correction and no previous output. Provider errors and resolver failures leave the choice pending. Keep external effects out of callbacks. A CLI host controls its own retry budget.
- Pass `decide=None` with `executive_mode=True` for offline advancement. The loop stops at a pending choice. After explicit silence on an uneventful idle timer, at most three equivalent ticks can advance without a model call. Changes in the tracked state, urgent cues, scheduled behavior and incoming events receive normal evaluation.
- Disable executive mode for new events to roll back. The committed ledger and ongoing profile remain authoritative.

## Verification and handoff

Run `python3 -m unittest discover -s tests` and `python3 benchmarks/bench_runtime.py --events 100 --json /tmp/after.json`. The benchmark compares both projections on the same stored requests and replays resident turns against separate profiles with deterministic callbacks. It measures serialized bytes and runtime work, without model inference. The portable cases in `tests/fixtures/executive-v2.json` describe normalized choices before host identity is attached.

Keep v2 opt-in until stock models and the custom 4B baseline have been evaluated on the same scenarios. Measure tokens including retries, latency, choice validity, continuity and voice. Per-person LoRA evaluation belongs in the provider host and remains optional. No weights or training data are required by this runtime.

### Initial reference run

Python 3.12.14, 100 incoming events, deterministic replies, compact UTF-8 JSON. The paired columns use the same serializer. Receipts stay with the host and are excluded from model traffic.

| Measure | Legacy | Executive v2 |
| --- | ---: | ---: |
| Median projected input, bytes | 13,901.5 | 4,368 |
| Resident input, total bytes | 1,347,039 | 430,822 |
| Resident response, total bytes | 21,150 | 19,660 |
| Resident callbacks | 100 | 100 |

The resident script reports the same body channels in both modes. The separate quiet-idle regression uses five timer ticks with two deliberate decisions and three automatic maintenance ticks. Do not extrapolate that ratio to active conversations.
