# Python contract plan for model independence

Reviewed against Simulacra main `06cd3bc`. Read the [handoff](Framework/LLM_SLM_Contract_Handoff.md), [current contract](Framework/LLM_SLM_CONTRACT.md), [psychology notes](Framework/Psychology/realm_psychology_notes.md) and [work queue](todo/todolist.md) together. Use synthetic profiles, fixed clocks and temporary databases. Keep Executive v2 retired.

## What the review changed

The ten Realms are restored in [realm_psychology.yaml](Framework/Psychology/realm_psychology.yaml). The old Markdown profiles are historical sources. The earlier restoration draft would expose Realm keys and use the legacy catalog during a tick. Leave that draft out. The live path uses `golem_psychology.py`, the stage pipeline and a single model projection in `golem_loop_modules/projection.py`. Keep `run_golem` compatible with callers passing `realm_data` and continue ignoring that argument.

| Boundary | What to preserve and verify |
| --- | --- |
| Stored request | Golem owns the complete body. Read the exact regional map, telemetry, psychology and arbitration from the snapshot. Read event type and routing from the stored event. See contract §2.6 for host migrations. |
| Model input | Build with `decision_context`, including on retry. `prompt_cache_split` partitions this projection. Compare every populated body region and value with `body.where_you_feel_it` and the corresponding measures with `body.body_readings`. A touch with pressure 6 on the left hand must reach that hand before inference. |
| Identity and experience | Keep latent influences in `other_routes_you_know`, plain pressures and competing pulls, and the person's original biography, memories and words. Preserve host-supplied scene details. Keep internal classifications out of generated keys, prose, correction messages and cache prefixes. Preserve identifiers required to respond. |
| Context capacity | Follow §2.3. Resolve tier references to exact fields, people and list entries across both halves of the split before removing anything. Keep mandatory references valid after any reindexing. Never slice serialized JSON. Use a larger context or defer if mandatory material cannot fit. |
| Operator tools | Keep pending and status available to operators. Never send either to a model, including on a cache miss. Rebuild from the saved turn through the projection. |
| Resolution | Preserve consent, refusal, explicit body reports, identity checks, activity ordering, durable history and exactly-once effects. A sensed contact does not determine how it felt or what happens next. |

## Eight constraints on every change

1. Leave available shapes unranked and unchosen. No inference, decision field, grammar option or telemetry for a chosen shape.
2. Quiet is lived time. No psychological state triggered by user absence. Follow chosen activity. Quiet carries no leading pull or implicit winner through weights.
3. Remainder is general. Only personal evidence can supply contents. No invented biography, quantity or extra shape.
4. Letting a fire die can be passive. Give quiet its own words in every Realm without implying a hidden struggle.
5. Let situation, personal language and history set register. No intensity variants or judgments supplied by the catalog.
6. Fear stays at full value. Handling can change through experience. No mastery counters, fear discounts or waiting timers.
7. Preserve continuity through the body, relationships and ledger. No shape transitions or diagnostic labels in model input. Never censor authored prose to pass a label scan.
8. Use measured bodily evidence and personal habits for expression. Never introduce default Realm tells or a second source of sensation.

The person outranks the catalog. Treat failures in [the Realm regression suite](tests/test_realm_psychology.py) as design regressions to investigate. Keep the existing rules unless Rob changes them.

## Next two independent checks

**Host reliability.** Reproduce rejected need deferrals before changing code. Contract §5.4 illustrates a broad retry pattern. The actual Python callback catches `PacketError` only. Invalid and unmet need branches currently raise plain `ValueError`. Classify only these correctable conditions, using bounded, plain feedback with the current unmet needs. Preserve the original request and roll back before asking again. Keep identifiers, host binding, provider failures and storage errors outside the retry path. No private text or raw exception echo.

The packet presents `sleep` where the ledger uses `sleep_debt`. Resolve already accepts both. Test both spellings, plus hunger and fatigue. Any future constrained decoder should support the name a person sees. Generate legal choices from the stored turn and expose only what the decision requires. Keep existing output IDs and the signed body report. Evaluate optional host assistance for omitted IDs separately. Never replace conflicting supplied IDs.

**Gwen evaluation.** Capture a synthetic multi-turn scenario for each Realm. Include quiet, threat, simultaneous physical contact, relief, conflicting pulls, a contradiction between card and catalog, and a new conversation without host memory. Run Gwen first with the full projected packet. Record the exact model, template, sampling, context, adapter, cache state and revision. Compare flat and split delivery, including a cold restart. Check the message actually submitted to the backend. A scripted callback can verify transport only.

Use blinded review for bodily grounding, agency, recognizable voice, continuity, emotional complexity, unsolicited diagnostic language and the freedom to refuse or stay quiet. Examine whether the six available responses alongside four pulls overwhelm Gwen. Never score which shape she chose. Keep both relief descriptions and caution, and the leading pull alongside competing pulls, unless Rob reviews the evidence and changes the ruling. Avoid training conclusions from a single run.

## Deferred decisions

Keep appraisal with the host to avoid double weighting. Leave remainder accrual, internal mode hysteresis, speculative history, positional clients and changes to operator surfaces outside the current implementation. Any proposal must address provenance, personal agency and the applicable ruling first. A model-safe inspection tool could reuse the existing projection without changing operator access.

## Historical performance reference

A preliminary Python 3.12 cloud run at pre-restoration revision `0bf64bf` used one synthetic character, 1,000 warmed isolated ticks per condition and 120 measured resident turns per condition after ten warm-ups. A fixed callback ran without a model.

| Median measurement | No touch | Left-hand pressure |
| --- | ---: | ---: |
| Isolated run_golem | 0.327 ms | 0.342 ms |
| Golem inside wake | 0.498 ms | 0.564 ms |
| Complete wake with mock callback | 7.21 ms | 7.78 ms |
| Serialized map value with empty-object fallback | 2 bytes | 28 bytes |
| Serialized decision request | 11,719 bytes | 11,884 bytes |

The 28 bytes describe one active map value, excluding the key and telemetry. These measurements do not isolate the cost of maintaining the map or predict dense scenes, inference speed, tokens, battery use or other platforms. The earlier 68.6% request reduction came from a reverted projection that discarded information. Retire that target.

## Verification and later optimization

### 1. Capture the reference

Extend `benchmarks/bench_runtime.py` and add portable JSON cases under `tests/fixtures/`. Use Python 3.12+, the standard library, existing PyYAML, synthetic cards, fixed clocks and fresh temporary databases. Keep model dependencies external. Record the revision and field paths. Compare the following boundaries for each case.

1. Capture the stimulus, `scripts/golem.py` result, full snapshot and next history before inference.
2. Capture the saved pending request, `projection.decision_context`, reconstructed split-cache request, CLI output and actual callback input. Audit each transition for omissions, including those already present in the baseline.
3. Apply identical scripted decisions. Compare body response, subsequent ticks, memory retrieval, relationship state, goals, pending work and committed effects after restart. Separate model output from observed consequences.

| Case | Required evidence |
| --- | --- |
| No contact, left hand, right hand | Change only the stimulus. Assert the correct region and pressure 6 for the existing hand test. Verify the no-contact control and unaffected side. |
| Light contact and simultaneous stimuli | Preserve weak signals alongside stronger ones, concurrent regions and conflicting sensations. Exercise both typical and densely populated maps. |
| Sustained contact, release and later recall | Compare temporal traces, persistence, decay and memory associations through a database restart. |
| Same touch under different relationship histories | Preserve physical input and the relevant context. Compare deterministic differences without requiring a particular spoken reaction. |
| Chosen time alone, interrupted activity, sleep, dream, wake and autonomous contact | Preserve order, elapsed time, decision opportunities, refusal and exactly-once consequences across retries and outages. |

Publish expected normalized observations and persisted outcomes for Rust. Require exact equality for identifiers, regions, discrete values, evidence sources and transitions. Declare any floating-point tolerance per field before testing. Compare against the actual stimulus as well as the baseline so matching omissions cannot pass.

### 2. Measure the whole turn

Inventory fields as experiential, cognitive or administrative. Treat uncertain fields as protected. Trace repeated instructions, envelope IDs, JSON encoding, SQLite work, prompt construction, provider prefill, decoding and retries separately. Measure cold and warm runs, median and p95, memory, calls, bytes and provider-reported tokens per resolved event. Keep timing separate from allocation tracing. Use `python3 benchmarks/bench_runtime.py --events 100 --json /tmp/baseline.json` as the starting workload. Add the cases above before drawing conclusions.

### 3. Optimize one administrative cost at a time

Start with exact repeated instructions, stable prompt prefixes, redundant serialization and measured database work. Preserve context-dependent guidance and verification of identity, event and host bindings. Keep the signed report and existing resolver authoritative. Retain the balanced private-block handling from PR #38. Any further packet repair must be unambiguous, separately tested and pass existing validation. Never infer a physical event from dialogue.

Use the complete model projection as the fallback. Cache reuse must reconstruct equivalent model context. Invalidate on character, model, adapter, template or content changes. Test stale, missing and corrupted cache entries. On insufficient context, report capacity and keep work pending. Never silently drop sensations, memories or conflicts. A future directed-attention feature can expose additional detail without reducing baseline access.

### 4. Validate interchangeable hosts

Test the custom 4B baseline and two stock instruction models from different families with the same scenarios, including model swaps mid-conversation. Keep tokenizer, chat template, constrained decoding and sampling in the host. Evaluate optional per-person LoRA only after stock-model evaluation. Verify base compatibility, cache isolation and removal. Keep personal history and permissions in runtime storage.

Run `python3 -m unittest discover -s tests`, deployment smoke tests and cross-runtime replay. Require deterministic parity, no lost cues or duplicate actions, and blinded review of sensory grounding, agency, emotional complexity, voice and continuity. Check for invented sensations and forced reactions. Establish review criteria before comparing outputs. Report quality and efficiency separately. Reject any regression even if tokens fall. Keep experiments opt-in and independently reversible.
