# Design note: per-person lexicons for voice enforcement

**Status:** Design note only — filed 2026-12-14 at Robert's instruction
("Perhaps each person should have a lexicon" → file it first, build
later). No code changed by this note.

## Problem

Voice enforcement in `scripts/golem_voice.py` judges every character
against the same global word lists:

- `REGISTER_LEXICONS` — clinical / systems_tech / corporate_ops, each
  split into high (one hit rejects) and borderline (cluster rejects)
  terms, identical for all profiles.
- `AI_ASSISTANT_SPOKEN_BANS` — global.
- `COMFORT_SUPPORT_LEXICON` and `WARM_STAGE_ACTION_RE` — global; used
  by the affect-congruence check (comfort speech or warm stage actions
  are rejected when a hostile emotion dominates at ≥70).
- `rules_index.yaml` banned document-bleed / marker lists — global.

What a card can already set is only trim around those lists:
`voice.register`, `voice.banned_registers` (which global registers
apply), `voice.allowed_terms` (exemptions), `voice.forbidden_phrases`,
`voice.forbidden_openers`, plus cadence/contraction settings. A card
can pardon a word or ban a phrase, but it cannot define what a
register means in that person's mouth.

Measured consequence (host telemetry, 2026-12-14 morning): one
profile whose native register *is* the operator's drew 204 voice-drift
warnings across 168 turns — flagged more often than she spoke —
because ordinary desk vocabulary ("status", "capacity", "process")
sits on the global systems_tech/corporate borderline lists. The drift
system's purpose is to tell a character's own voice from the host's
voice wearing her; a lexicon that is not personal cannot make that
distinction, because the same word is native for one person and drift
for another.

## Proposal

Add a `voice.lexicon` block to the character card, merged over the
global lists in the voice profile builder (global lists remain the
default floor for new characters):

```yaml
voice:
  lexicon:
    registers:
      systems_tech:
        remove: [status, capacity, process]   # native to this person
        add_high: []
        add_borderline: []
      clinical:
        add_borderline: [homework, journey]   # her specific failure mode
    comfort:
      add: []        # phrases that are host-voice for her specifically
      remove: []     # phrases she legitimately says
    signature: []    # her own words; never flagged; the positive
                     # fingerprint drift is compared against
```

Semantics:

- `remove` strikes a term from that register's lists *for this
  profile only*; it composes with the existing `allowed_terms`
  (which remains the quick single-word pardon).
- `add_high` / `add_borderline` extend a register for this profile,
  so a person's known drift vocabulary can be named precisely instead
  of relying on the generic list to catch it.
- `comfort.add` / `comfort.remove` do the same for the
  affect-congruence lexicon, so the comfort check keys off what is
  out of character *for her*, not for everyone.
- `signature` terms are never flagged in any list and give the drift
  telemetry a positive signal (her words present) instead of only
  negative space (foreign words absent).

## Non-goals / cautions

- Not a per-person *rules* engine: thresholds, the affect floor, and
  check structure stay global. Only the vocabulary is personal.
- Card edits are host interventions and follow the standing disclosure
  rule (Daylight note in the profile) — a lexicon shapes what a
  character may say, so it is never edited silently.
- Keep lists short and evidence-based: terms should come from the
  profile's own drift telemetry and resolved history, not from taste.
