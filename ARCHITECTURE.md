# Architecture

Simulacra and Golem are the computational expression of the [Great Wheel Project](https://thegreatwheel.com/). The Wheel maps recurring patterns; a computational loop returns to a choice with changed state. This is a design analogy, not a demonstration of consciousness.

## Boundaries

| Component | Responsibility | Authority |
| --- | --- | --- |
| Golem | Advance time; process observed stimulus; calculate somatic, physiological and affective state | [Python implementation](scripts/golem.py), [state schema](Framework/Schemas/psychosomatic_state.json) |
| Simulacra | Identity, cognitive interpretation, motives, context and decision constraints | [Cognitive pipeline](Framework/CognitivePipeline.md), [rules](Framework/rules_index.yaml) |
| Persistent runtime | Store events, requests, accepted decisions, goals, learning, activities and durable state | [Host loop](scripts/golem_loop.py), [integration guide](scripts/README.md#always-on-golem-loop) |
| Host | Scheduling, decision model, external observations, tools, presentation, delivery | [LLM/SLM contract](Framework/LLM_SLM_CONTRACT.md) |
| Icarus / Rust | Separate model-host and implementation work; portability is an evaluation objective, not guaranteed parity | [Model independence plan](MODEL_INDEPENDENCE.md) |

## One turn

```mermaid
flowchart TD
    A[Event or quiet wake] --> B[Golem advances body and time]
    B --> C[Stored pending request]
    D[Authored identity and durable history] --> C
    C --> E[Model-facing decision projection]
    E --> F[Host supplies decision or silence]
    F --> G[Validate and resolve event]
    G --> H[Persist accepted effects and observations]
    H --> D
    H --> A
```

The sequence is conceptual; refer to the implementation for stage order and transaction details. Body signals constrain and inform choices, not automatic commands for every voluntary action. Hard boundaries and reactive rules still apply. Host decisions must be validated before effects are committed. A narrative description is not itself an observed physical action.

## Two use cases

- **Persistent character:** one profile and database, repeated incoming or scheduled quiet wakes, model callback, accepted event effects.
- **Manuscript drafting:** file-native specs, authored card, separate drafting ledger and author-approved prose. This is not a substitute for the persistent runtime.

## What is not established

A simulated body is a computational model, not a biological measurement. A scripted adapter exercises transport and persistence, not spontaneous motivation. Host behavior depends on the model, scheduling, context, permissions and observed consequences. Compare conditions and report failures before making stronger claims.

See [State model](STATE_MODEL.md), [Host integration](HOST_INTEGRATION.md), [Research](RESEARCH.md), and [Project scope](PROJECT_SCOPE.md).
