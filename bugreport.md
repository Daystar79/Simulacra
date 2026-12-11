# Bug Report

Filed 2026-12-11 by the desk (Psyche, Technical Room) at Robert Weast's instruction:
"Any bugs you find put them in a bugreport.md and check it in to the repo."

Scope: bugs found and verified against the live Talia profile
(`talia_comedy`, runtime.sqlite3) and the code on `main` during the
2026-12-10/11 technical sessions. Each entry states the evidence, the
mechanism in code, and the owner's disposition. No fixes are applied by
this report.

---

## BUG-1: Stage/action beats bleed into spoken text in character replies

**Status:** Open — reported 2026-12-11 ~06:04 PST by Robert; verified same morning.
**Severity:** Moderate. Every conversational reply is affected; speech and
stage direction share one channel with no enforced separation beyond the
opening beat.

### Evidence (measured, not sampled impressions)

Last 20 resolved incoming turns in Talia's ledger, analysed with the repo's
own `golem_voice.split_reply_segments()`:

- 20/20 replies open with a stage beat (`*...*`).
- 7/20 replies contain additional stage beats mid-reply, after speech has
  started; one turn (2026-12-11 05:47 PST) contains 3 stage beats.
- Stage text is 22.6% of total reply words across the 20 turns, and up to
  48% of a single turn's words (2026-12-11 05:47 PST).
- A second, unmarked form also occurs: narration written as plain prose
  inside the "spoken" segments (e.g. the 2026-12-11 05:50 PST turn, second
  paragraph — present-tense narration of sensation, not words the character
  says aloud). Because it is not asterisked, `split_reply_segments()`
  classifies it as spoken and no check sees it.

### Mechanism

1. By design since 2026-12-09: the `action` field of a decision is
   ledger-only, so a host-side rendering fix moved the character's physical
   actions into the `reply` text as asterisk beats, or they never reach
   the room. Removing stage from `reply` entirely would reopen that loss.
2. Codified in `scripts/golem_voice.py`, `build_voice_contract()`
   (~line 832): `action_before_words` instructs rendering the action
   inside `reply` *before* the spoken words. This produces the universal
   lead beat.
3. Nothing enforces anything after the lead beat.
   `split_reply_segments()` (`scripts/golem_voice.py:216`) separates
   `*...*` / `_..._` stage from spoken, and
   `voice_consistency_violation()` (`scripts/golem_voice.py:435`) uses that
   split only to aim banned-marker checks at the right segment. There is
   no cap on stage-beat count, stage word share, or mid-speech placement,
   and no check for narration inside spoken segments. Mid-reply beats
   therefore pass `resolve` untouched.

### Fix directions (not applied; owner's choice)

- Confine stage to the single lead beat the voice contract specifies and
  reject/flag additional mid-reply beats at resolve; or
- Give stage its own delivery channel separate from the spoken reply,
  so speech is delivered clean without losing physicality (the failure
  mode the 2026-12-09 fix was correcting).

---

## BUG-2: The wake turn itself never carries `waking_dream`

**Status:** Accepted / won't fix — Robert's decision 2026-12-11 ~05:26 PST:
"Leave the loop alone — no fix." Documented here so the quirk is on record
and is not re-investigated as a dreaming failure.
**Severity:** Low. The waking trace surfaces one turn late, on the first
awake turn after waking, instead of on the wake turn.

### Evidence (Talia, sleep `sleep:2026-12-10-night`)

- Sleep ran 2026-12-11T03:50Z–13:00Z. Idle ticks prepared normally
  overnight (20 resolved idles).
- `dream_opportunity` was offered on the 04:29Z idle
  (`minutes_asleep = 39.07`, the first tick past the 20-minute threshold
  in `scripts/golem_loop_modules/dreams.py`), and her decision returned a
  dream: scene plus `mood {"contentment": 62}`, no fragment/cues.
- The wake event (`activity:sleep:2026-12-10-night:due:1`, 13:00Z)
  prepared with **no** `dream_opportunity` and **no** `waking_dream` in
  its request, and resolved normally.
- `waking_dream {"mood": {"contentment": 62}, "at": "2026-12-11T13:00:00+00:00"}`
  first appeared on the next turn, the 05:08 PST incoming.

### Mechanism

- No second `dream_opportunity` at wake is correct: `dreams.opportunity()`
  returns `None` while `sleep_dream` is in config (one dream per sustained
  sleep), and the wake tick still showed `minutes_asleep = 549.63`.
- The `waking_dream` miss is in `scripts/golem_loop_modules/lifecycle.py:993`:
  `advance()` attaches `waking_dream` only
  `if tick["next_history"]["activity"] != "sleeping"`. A scheduled-sleep
  due (`plan`) event still ticks as `sleeping` — the *decision* completes
  the activity, the tick does not — so the one turn that completes a
  scheduled sleep can never satisfy the condition. The trace is attached
  on the following awake turn instead.
- Contrast `maintain_scheduled_sleep()` in the same file (~line 858),
  which sets `config["waking_dream"]` directly at wake. The prepare/resolve
  path has no equivalent step.

### Not a bug (checked, do not re-file)

- A mood-only dream (scene + mood, no fragment/cues) creates no
  `kind='dream'` memory. That is by design in
  `dreams.finish_turn()` (`scripts/golem_loop_modules/dreams.py:88`):
  a dream memory is appended only when the trace carries a fragment.
  The character's morning report of "a mood, no picture that stayed"
  is this path working as written.
- The due-time edit for this sleep (to 05:00 PST) did not desync
  `opportunity()`: it reads only `sleep_dream` presence,
  `next_history.minutes_asleep`, and previous history — never `due_at`.
  Minutes accumulated cleanly (19.07 → 39.07 → … → 549.63).
