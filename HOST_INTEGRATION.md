# Host integration

Use the [installation guide](INSTALLATION.md) for the supported CLI and Python interfaces. This overview is not a replacement for the [LLM/SLM contract](Framework/LLM_SLM_CONTRACT.md).

## Boundary checklist

- Provision one profile per character; use persistent writable storage and bind host context to the same identity.
- On incoming events, pass a stable event identifier and context. Schedule quiet wakes independently from incoming messages.
- Use the runtime's model-facing decision context, preserving required packet fields, identity/event references, projection tiers and experiential information. Do not pass operator snapshots or raw pending/status diagnostics to a model.
- Resolve an accepted decision through the runtime; respect explicitly reported body/action outcomes and retry only correctable packet failures. Do not overwrite conflicting IDs or fabricate observed effects.
- Preserve pending work, history and exactly-once behavior across restarts. Tools and delivery remain the host's responsibility and must be permission-gated.
- A host can choose to render speech or silence. Quiet time is not a mandate to contact the user.

## Validation

Use a synthetic profile and temporary database. Verify a new event, quiet wake, invalid packet, retry, restart, and repeated event ID. Confirm no cross-character identity leak and no duplicate committed effect. A mock callback tests transport and runtime state; it does not establish model behavior.

For exact CLI and callback examples: [scripts/README.md](scripts/README.md), [Setup](SETUP.md), [SKILL.md](SKILL.md), [model independence](MODEL_INDEPENDENCE.md).
