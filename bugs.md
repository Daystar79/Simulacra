# Simulacra bugs

Original list from Dec 2, 2026, reviewed against `main` after the body
machinery fixes (Dec 6, 2026).

## Resolved

1. **Log template datetime crash** — `Characters/_log_template.yaml` now
   quotes `updated_at` as a string, and the cache stores use
   `default=str` in `json.dumps`. First-run init no longer crashes.
2. **Hunger/fatigue nag at low values** — feels-string cues are
   thresholded (inferred narrative cues surface at 40/100, card-tunable),
   and `suggested_evaluation` is wired to the pressing-need bands, so the
   two no longer disagree. A test asserts hunger 35 produces no hunger cue.
3. **Meals and activities never enter memory unless the host logs them** —
   the host docs, SKILL examples, and `BODY_FEEDBACK_GUIDANCE` spell out
   `experience.stimulus.food_intake` and activity fields. The required
   `body_check` on every decision additionally makes omission loud
   (`ate: false` while food intake is recorded raises) instead of silent.
4. **Tests** — the full suite runs green on a clean checkout with
   PyYAML from requirements.txt (152 tests, 1 expected skip), including
   the deploy-subprocess tests.

## Open

1. **Packaging / repo hygiene (partial)**
   - `requirements.txt` exists (PyYAML 6.0.3); `pyproject.toml` still absent.
   - `PROJECT_SCOPE.md` no longer carries local `file:///` paths.
   - PRIVACY: the LICENSE Required Notice and README contact email still
     use the pen name (Cian Didymos), not Robert Weast.
   - README examples use the demo characters (rowan, mira); acceptable.
   - GitHub: repo description and topics still to add.
2. **Idle events give the character nothing to act on (partial)**
   - The body machinery fixes give idle turns real material: pressing
     needs surface as first-class cues, and an idle decision must address
     a pressing need or record an explicit `need_deferral`.
   - Still missing: a small world stimulus with options (read, create,
     check projects, message someone) drawn from the card's interests and
     open projects, so idle prepares offer the character something to
     choose rather than merely something to feel.

## Planned

- Card builder script: plain questions, Ten Realms placement, writes a
  valid card, empty log, runs init.
