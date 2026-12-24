# Identity and Experiential Continuity

Architecture note covering four continuity mechanisms of the Simulacra/Golem runtime:
persistent identity core, chronological memory, mandatory embodied processing, and the
portable identity container. These extend existing systems; none replaces associative
memory, the endogenous loop, or the host/Simulacra/Golem separation.

## 1. Persistent identity core

`build_identity_anchor` hydrates the turn packet's `identity_anchor` (static prefix,
`must_respect` tier) on every initialization with canonical identity facts: `name`,
`call_name`, `birthday`, `age` (against the simulation clock), `physical`, `voice`,
`cultural_bias`, `depth_of_knowledge`, `history_anchors`, pleasure sources, and
`intimacy_boundaries`. Identity never depends on memory recall: after a cold start,
context reset, or host migration the synthetic can state who it is without a semantic
memory search. Immutable canonical identity stays distinct from mutable development,
which lives in durable state and the character log.

## 2. Chronological experiential memory

Associative memory (cues matched against event text) is unchanged. Complementary
chronological retrieval reads the durable `events` table directly:

- `timeline::chronological_events(conn, from, to)` — recorded experiences in
  simulation-time order within a window.
- `timeline::recent_days(conn, now, days)` — rolling view of the last N full days.
- `timeline::record_consolidation` / `consolidation_status` — a durable
  `consolidation_log` marks which days completed consolidation.

Experienced events persist in `events` regardless of consolidation, so an interrupted
consolidation cycle never loses records. Missing days are reported as unconsolidated,
never back-filled by inference or fabricated narrative. Interior privacy boundaries are
unchanged: chronological retrieval serves the character's own recall, not the host's.

## 3. Mandatory embodied experience processing

Every decision passes `resolve`, which fail-closes: a decision without a valid
`body_check` is rejected and the event stays pending, and a decision for a non-pending
event is rejected. Re-submitting the same decision for a resolved event returns
`resolved: false` with the stored decision and applies no duplicate physiological
effects (idempotent event processing). Golem remains authoritative over physiological
state; Simulacra over appraisal; the host cannot invent internal state by omitting a
field. A neutral or negligible response is valid, provided the stimulus was evaluated
(`body_check.sensation`).

## 4. Portable identity container

`container::export_container` / `import_container` (Rust `simulacra-loop`) snapshot all
persisted tables of one character — runtime config, events, activities, memories,
memory log queue, durable state, request archive, consolidation log — into a single
versioned, sha256-checksummed JSON document bound to the character's UUID
(`character_id`). Import validates schema version and checksum, then restores inside
one transaction: a corrupt, tampered, or newer-version container is rejected and leaves
the target database unchanged. The container is a logical ownership boundary; it does
not expose restricted interior state to the host any more than the live database does.

## Governing invariants

1. Identity must never depend on successful memory recall.
2. Experienced events must not disappear because a consolidation cycle was missed.
3. Embodied interactions must not bypass embodied state processing.
4. Changing hosts must not constitute a loss of personal continuity.
