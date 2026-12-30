# Design principles

These explanations summarize the intent of the existing normative specifications. They do not alter their rules or establish new runtime constraints.

1. **Function before ontology.** Evaluate identity continuity, state-dependent choices and behavior; subjective experience is outside acceptance criteria.
2. **Embodiment informs, not puppeteers.** Hunger, fatigue, stress and time provide pressures; feasible options remain unless explicit safety or state constraints rule them out.
3. **The person outranks the catalog.** The ten Realms are a philosophical reference, not personality classes, rank or a mandated response. Read the [model independence plan](MODEL_INDEPENDENCE.md) for the current projection constraints.
4. **Identity persists, history evolves.** Distinguish authored identity from accumulated state. A restart must not silently erase prior commitments.
5. **Choice has consequences.** Establish what happened and what changed; don't confuse generated narrative with an accepted runtime effect.
6. **Quiet is lived time.** A scheduled wake need not generate dialogue or contact. Hosts own scheduling and permission gates.
7. **Separate simulation from presentation.** Host, model, storage and UI responsibilities must not leak into one another. Preserve internal state privacy and identity binding.
8. **Measure before optimizing.** Compare observable outcomes and input fidelity across hosts. Test regression paths, including rejected decisions, duplicate events and restarts.

## Failure criteria

A feature may be functional in isolation and still fail an integration test. Look for identity drift, dropped bodily signals, invalid references, duplicated side effects, state loss, user-absence dependence, goal starvation, or a model-facing label replacing individual experience. Record failing cases instead of smoothing them away.

The [project scope](PROJECT_SCOPE.md), [contract](Framework/LLM_SLM_CONTRACT.md), schemas and implemented tests remain authoritative.
