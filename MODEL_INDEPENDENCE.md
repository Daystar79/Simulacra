# Model independence while preserving embodiment

Python implementation plan. The reference is Simulacra main at `0bf64bf`, after the rollback of PR #39. Executive v2 is retired. Preserve the existing CLI, callback, SQLite and body-report contracts. The first deliverable is a reproducible fidelity suite. No change to simulation behavior is proposed here.

## What must survive a model change

Golem owns the complete bodily state and advances it deterministically. Simulacra integrates sensations with affect, memory, goals, relationships and expectations. The model interprets this experience and chooses what to do or express. A hand contact must already have a location, quality, strength and physiological consequences before the callback runs. The character can notice it, ignore it, welcome it or withdraw. Never prescribe a reaction to demonstrate fidelity.

Preserve every supported region, simultaneous channels, subtle signals, provenance, persistence and decay. Keep the existing `somatic_map` and `somatic_telemetry` available to the model. Preserve all existing cognitive inputs and paths for accessing detail. Summaries may supplement the evidence. They cannot substitute for it. Preserve the meaning of absent, resting, unknown and explicitly denied values. Keep existing `body_check` validation and wake timing, including autonomous choices, dreams and idle reflection.

## Why this order

A preliminary Python 3.12 cloud run at the reference revision used one synthetic character, 1,000 warmed isolated ticks per condition and 120 measured resident turns per condition after ten warm-ups. A fixed callback ran without a model.

| Median measurement | No touch | Left-hand pressure |
| --- | ---: | ---: |
| Isolated run_golem | 0.327 ms | 0.342 ms |
| Golem inside wake | 0.498 ms | 0.564 ms |
| Complete wake with mock callback | 7.21 ms | 7.78 ms |
| Serialized map value with empty-object fallback | 2 bytes | 28 bytes |
| Serialized decision request | 11,719 bytes | 11,884 bytes |

The 28 bytes describe one active map value, excluding the key and telemetry. These measurements do not isolate the cost of maintaining the map or predict dense scenes, inference speed, tokens, battery use or other platforms. The earlier 68.6% request reduction came from a reverted projection that discarded information. Retire that target.

## Work in order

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
| Idle, interrupted activity, sleep, dream, wake and autonomous contact | Preserve order, elapsed time, decision opportunities, refusal and exactly-once consequences across retries and outages. |

Publish expected normalized observations and persisted outcomes for Rust. Require exact equality for identifiers, regions, discrete values, evidence sources and transitions. Declare any floating-point tolerance per field before testing. Compare against the actual stimulus as well as the baseline so matching omissions cannot pass.

### 2. Measure the whole turn

Inventory fields as experiential, cognitive or administrative. Treat uncertain fields as protected. Trace repeated instructions, envelope IDs, JSON encoding, SQLite work, prompt construction, provider prefill, decoding and retries separately. Measure cold and warm runs, median and p95, memory, calls, bytes and provider-reported tokens per resolved event. Keep timing separate from allocation tracing. Use `python3 benchmarks/bench_runtime.py --events 100 --json /tmp/baseline.json` as the starting workload. Add the cases above before drawing conclusions.

### 3. Optimize one administrative cost at a time

Start with exact repeated instructions, stable prompt prefixes, redundant serialization and measured database work. Preserve context-dependent guidance and verification of identity, event and host bindings. Keep the signed report and existing resolver authoritative. Retain the balanced private-block handling from PR #38. Any further packet repair must be unambiguous, separately tested and pass existing validation. Never infer a physical event from dialogue.

Use the original full request as the fallback. Cache reuse must reconstruct equivalent model context. Invalidate on character, model, adapter, template or content changes. Test stale, missing and corrupted cache entries. On insufficient context, report capacity and keep work pending. Never silently drop sensations, memories or conflicts. A future directed-attention feature can expose additional detail without reducing baseline access.

### 4. Validate interchangeable hosts

Test the custom 4B baseline and two stock instruction models from different families with the same scenarios, including model swaps mid-conversation. Keep tokenizer, chat template, constrained decoding and sampling in the host. Evaluate optional per-person LoRA only after stock-model evaluation. Verify base compatibility, cache isolation and removal. Keep personal history and permissions in runtime storage.

Run `python3 -m unittest discover -s tests`, deployment smoke tests and cross-runtime replay. Require deterministic parity, no lost cues or duplicate actions, and blinded review of sensory grounding, agency, emotional complexity, voice and continuity. Check for invented sensations and forced reactions. Establish review criteria before comparing outputs. Report quality and efficiency separately. Reject any regression even if tokens fall. Keep experiments opt-in and independently reversible.
