# State model

The persistent runtime uses SQLite per character. Do not confuse its state with manuscript drafting ledgers.

| Lifetime | Record | Intended use |
| --- | --- | --- |
| Authored | Character card (YAML) | Starting identity, biography, voice, initial motivations and baselines |
| Durable | SQLite `durable_state` and runtime tables | Evolved identity snapshot, memories, relationships, goals, learned expectations, event history, pending requests and plans |
| Live | Golem snapshot | Current physiology, somatic/affective state, appraisal inputs and operating context |
| Legacy | YAML character log | One-time migration source for a live profile; separate manuscript ledger remains a drafting workflow |

Provision a new character once; reopen their existing database on future wakes. The model-facing projection is not a backup of the full state. Operator diagnostics are not a model input. Use the stored pending event and its matching IDs for retries; preserve the distinction between observed effects and generated descriptions.

## Migration and recovery

Back up a paused profile before migration. For an existing SQLite database, use the documented profile initialization/migration commands instead of recreating the individual from a card. A legacy YAML log can seed the database once; the engine then reads the database. Check pending events and state after restart, including duplicate delivery and queue behavior.

See [Installation](INSTALLATION.md), [runtime integration](scripts/README.md#always-on-golem-loop), [contract](Framework/LLM_SLM_CONTRACT.md) and [state schema](Framework/Schemas/psychosomatic_state.json).
