# Research and evaluation

The Great Wheel Project explores identity, embodiment, agency and continuity through philosophy, literature and functional computational research. Simulacra and Golem are the engineering expression. Subjective experience is neither assumed nor required.

## Testable questions

| Question | Proposed controlled test | Evidence to retain |
| --- | --- | --- |
| Does continuity survive restart? | Same synthetic profile, matched histories with/without a prior commitment; restart before decision | Event/decision IDs, recalled facts, chosen action, resulting durable state |
| Does bodily state matter? | Hold event and feasible actions fixed, vary body state | Input projection, actions and accepted consequences per condition |
| Can a choice oppose a dominant pressure? | Present competing explicit pulls; compare pressure with actual selected action and subsequent consequences | Body state, competing motives, accepted deferral/action, follow-up state |
| Are hosts interchangeable? | Replay the same stored input across documented hosts under controlled settings | Actual model input/output, failures, coverage, comparable scoring |
| Does quiet remain lived time? | Compare scheduled wakes without user prompts, including sleep and activity | Event history, silence, goal/activity state and time advancement |

## Reporting

Record commit ID, host/model and version, prompt/adapter, sampling or scripted policy, initial card and clock, source stimulus, actual decision outputs, validation/retries, accepted effects and final state. Distinguish observations from interpretation. Publish controlled comparisons separately from exploratory demonstrations; avoid causal or human-equivalence claims from a single trajectory. Report null results and failures.

Use synthetic profiles and redact private information. The [model independence plan](MODEL_INDEPENDENCE.md) includes historical timing observations and planned verification; those are not current model-performance claims. The [Great Wheel research site](https://thegreatwheel.com/research/) explains the larger project.

## Reproduce

Run the test suite and validator described in [README](README.md#development). For a behavioral comparison, record the exact revision and use temporary databases, fixed clocks and independently varied inputs. A scripted callback can establish the expected plumbing and persistence, not autonomous agency.

## Worked example: a day in Noor's workshop

A 30-turn fixed-clock demonstration using a fresh synthetic profile, actual Python Golem/Simulacra state transitions and agent-authored scripted host decisions. It checks identity continuity, a persisted hunger deferral, later memory recall and goal state across connections; it does not test spontaneous agency. See the [report](Examples/slice_of_life/slice_of_life_report.md), [reproducible harness](Examples/slice_of_life/slice_of_life.py) and [JSON trace](Examples/slice_of_life/slice_of_life_trace.json). The report pins the source revision and states its limitations.

### Full-card follow-up

The [full Noor card comparison](Examples/slice_of_life/card_comparison_report.md) preserves the original scripted fixture, compares projection and voice enforcement with a template-complete card, and records two independent contextual agent-host trajectories with replayable decision packets. The runs are exploratory, not proof of autonomous agency or an Icarus benchmark.
