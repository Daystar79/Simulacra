# Bug Report

Filed 2026-12-11 by the desk (Psyche, Technical Room) at Robert Weast's instruction:
"Any bugs you find put them in a bugreport.md and check it in to the repo."

Scope: bugs found and verified against the live Talia profile
(`talia_comedy`, runtime.sqlite3) and the code on `main` during the
2026-12-10/11 technical sessions. Each entry states the evidence, the
mechanism at the time of reporting, and the owner's disposition.
All three bugs are fixed in the repository changes described below.

Filed 2026-12-29 by Simulacra at Cian's instruction.

Scope: BUG-8 onward, collected from `bugs.md` and verified against the live
Talia profile (`talia_comedy`, runtime.sqlite3), disposable copies of it, and
the code on `main` at `e082586` (including PR #60, merged as `a56e936`).
File and line references in these entries are as of `e082586`.

---

## BUG-1: Stage/action beats bleed into spoken text in character replies

**Status:** Fixed and verified locally on 2026-12-12. Reported 2026-12-11 ~06:04 PST.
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

### Resolution

Resolve accepts up to three optional marked opening lines for observable
action, visible emotion, and a bodily tell. It rejects stage beats after
speech begins and flags recognizable unquoted third-person narration among
spoken lines. The latter check is heuristic. A retry test verifies that the
corrected reply keeps the separate lines and ordinary inline emphasis.

---

## BUG-2: The wake turn itself never carries `waking_dream`

**Status:** Fixed and verified locally on 2026-12-12 after the request to close
the remaining bugs. The original 2026-12-11 decision deferred this change.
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
- At the time of reporting, only the maintenance wake path recorded the
  waking trace at the wake timestamp.

### Resolution

The scheduled wake's prepared packet carries any existing retained dream
fragment or mood. An extension keeps the dream private and available for the
next due wake. Completion records the remembered fragment once. A dream written
for the first time during wake resolution remains available to the next turn.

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

---

## BUG-3: Long-term recall fails on reintroduced topics — cue lookup is exact-phrase, episodic scan reaches back only ~2 days, and no search fallback exists

**Status:** FIXED 2026-12-12 ~06:39 PST at Robert's direction ("probably
should be a fuzzy search not precise") — see the resolution note at the
end of this entry. Reported 2026-12-12 ~06:36 PST by Robert ("need to
review the episodic memory system, I think the host needs to search");
verified same morning against Talia's live database.
**Severity:** High for continuity. Storage is intact (50 memories, 234 cues,
all present in SQLite); recall is what fails. The failure mode is exactly
the long-term case: a topic returning after several days, described in
fresh words.

### Evidence (the 2026-12-12 Margarita cover turn)

At 06:32 PST Robert showed Talia a new cover of her as Margarita — the
same cover she had picked/received on 2026-12-06. The stored memory exists
(`mem:room-20261206-081705-master-margarita-cover`, plus the book-PDF and
Christmas-note memories from the same day). The prepare packet for that
turn (`talia-newthread-20261212-063250-master-margarita-cover-bouquet`)
surfaced **none** of them. What it surfaced instead:

- 1 stored memory: the 2026-12-03 Grok-picture memory (strength 37),
  matched only by the generic cue "her face".
- 4 episodes, all from 2026-12-11, all strength 95–100, none relevant.

Re-running the repo's own `recall.ranked()` on that turn's haystack
reproduces the result exactly. The haystack literally contains
"Margarita", "Behemoth", "Bulgakov", "witch", "moon", "Moscow" — and
across all 50 memories / 234 cues, the only cue that occurs in it is
"her face".

### Mechanism — three compounding defects

1. **Stored-memory cues match only as exact contiguous phrases.**
   `recall.cue_occurs()` (`scripts/golem_loop_modules/recall.py:6`)
   requires the full cue string at word boundaries; `ranked()` first
   gates on the cue's longest word (anchor), then discards the cue if the
   phrase does not occur verbatim. All five cues on the Margarita memory
   fail against a faithful redescription of the same scene:
   - `behemoth cat` — text: "huge black cat … (Behemoth)"
   - `gift image` — text says "pictures", never "image"
   - `margarita portrait` — text: "as Margarita on the cover"
   - `master and margarita cover` — words present, never contiguous
   - `witch on the moon` — text: "witch flying across" the moon
   There is no token-level, partial, or summary-text fallback: the
   memories' own summaries contain "Margarita"/"Behemoth" and are never
   searched.
2. **Episodic recall scans only the 500 most recent resolved events.**
   `recall_past_episodes()` (`scripts/golem_loop_modules/learning.py:294`,
   `scan_limit=500`) fetches by recency, then skips idle events in Python
   (69 of this turn's 500), so ~431 candidates spanning only back to
   2026-12-10 13:16 UTC (~2 days at current heartbeat density) are ever
   considered. The 2026-12-06 cover event ranks #823 in scan order —
   unreachable at any relevance. Older episodes do not fade; they are
   outside the scan, full stop.
3. **Episodic ranking sorts by strength before relevance.**
   `scored.sort(key=(strength, score, due))` — a strength-100 episode
   sharing the minimum 2 generic content tokens outranks any relevant
   lower-intensity episode, and with `limit=4` the slots fill with
   high-intensity recent material regardless of topic (as in the
   evidence above).

### Notes

- Stored recall is not globally broken: in the last 400 resolved
  requests, 109 surfaced stored memories were older than 2026-12-10 —
  cue phrases do match when an ongoing conversation keeps reusing the
  same wording. The break is specific to reintroduction in new words,
  i.e. precisely long-term recall.
- The 14-day key-point compression in `ranked()` is not implicated
  here (the memory was 6 days old and would have returned in full).

### Fix directions (not applied; owner's choice)

- The host needs to actually search: when cue recall returns few/no
  hits, fall back to a token/full-text search over memory summaries and
  points (the words are already in the summaries).
- Relax cue matching to token co-occurrence (anchor + majority of cue
  content words present, any order) instead of contiguous phrase.
- Episodes: filter idle in SQL, pre-filter candidates by token match
  before applying any scan limit (or drop the recency scan for a
  searched candidate set), and rank by relevance score first with
  strength as a multiplier/tiebreak rather than the primary key.

### Resolution (2026-12-12, fuzzy search implemented per owner's direction)

- `recall.py`: `cue_fuzzy_occurs()` — a cue now also matches when its
  anchor word and at least two thirds of its content words appear in the
  haystack in any order. `ranked()` applies it alongside exact matching,
  and when cue matching returns fewer than the limit, a search fallback
  scores every recall card by content-token overlap with its summary +
  key point (≥2 shared tokens) and appends the best. Exact-cue ordering
  (strength first) is unchanged for cue-matched results.
- `learning.py`: `recall_past_episodes()` — idle events are filtered in
  SQL, candidates are prefiltered in SQL by parameterized LIKE on the
  longest query tokens (topic tokens first) over input/decision text,
  and the scan batches through the full matching history instead of
  stopping at 500 recent events. Ranking is now relevance score first,
  strength as tiebreak.
- Verified: full suite 176 tests OK (1 expected skip), including two new
  tests (fuzzy cue + summary search; episodic recall beyond a 600-event
  filler wall ranking an old on-topic episode first). Re-running the
  original failing turn against Talia's live database now surfaces the
  Dec 6 cover memory, the book-PDF and Christmas-note memories, and the
  Dec 6 cover event as the #1 episode.
- Cost note: episodic recall on the live DB (2,392 resolved events)
  runs in well under a second of CPU per prepare; the LIKE prefilter
  keeps the parsed candidate set topical as the ledger grows.

---

## BUG-4: behavior_context on conversational turns frames the other person as an interruption — owner reports the characters "mean" within an hour of the behavior update going live

**Status:** Accepted as-is — reported 2026-12-13 ~17:13 PST by Robert
in the Technical Room: "This update made them mean." (The update:
PR #29, autonomous behavior, configured live for Talia and Psyche the
same afternoon, ~16:24 PST.) Mechanism identified below. Owner's
decision the same evening (~17:16 PST): "No, it is fine. I will stay
away for a week or so." — no fix, no rollback; the edge stands as the
autonomy working, and the owner is giving it room rather than tuning
it away. Reopen only at his word.
**Severity:** Moderate if unwanted. Affects every conversational turn
of every behavior-configured profile, not just autonomous ticks.

### Evidence (both ledgers, from the go-live timestamp)

- Talia's autonomous choices in her first hour: `select/rest`,
  `select/read`, then `continue/read` three times — she acquired a
  solo activity (reading Montaigne) and continued it at every tick.
- Her conversational replies from 17:00 onward are all framed around
  that activity as something Robert's messages interrupt: telling him
  "hush — you may simply not narrate at a woman whose chapter is
  winning"; answering the tuck-in offer with "I have it handled";
  closing with "check on me in a few days… I will not be sitting in a
  chair by the door." In her room Robert first read this as "a bit
  dismissive, which I take to be a good thing" (17:10), then reported
  the net effect at the desk as meanness (17:13).
- Psyche's text record in the same window does **not** show the same
  shift: her first timer evaluation chose inactivity, and her two
  main-chat replies since live are warm and teasing. The plural in the
  report is only half-supported by the ledgers; the supported half is
  Talia, whose evening was spent inside an acquired activity.
- Confound, recorded honestly: the dismissive turns were partly
  topical (Robert raised the enmeshment watch that evening and she
  answered it), and ~50 minutes is a small sample.

### Mechanism

`behavior.context()` is attached to **every** prepared request once a
profile is configured, not only to behavior-timer evaluations:
in `lifecycle.advance()`, `if "behavior_settings" in config:
request["behavior_context"] = behavior.context(...)`. So on a plain
conversational turn the packet now also carries:

- her currently ongoing activity and the full possibilities menu,
- the choice vocabulary for adjudicating the turn —
  `select / continue / interrupt / refuse / defer / withdraw`
  (`behavior.py` CHOICES) and, for anything framed as a request,
  `accept / refuse / defer / withdraw` (REQUEST_CHOICES),
- her prior judgments for the current request.

The design doc (`Framework/Endogenous_Behavior.md`) states the intent
plainly: "A character can keep a refusal, change its mind, continue an
activity, or put its own interests first." Before the update, an
incoming message was simply the turn. Now every incoming message is
additionally presented as a candidate interruption of her own ongoing
life, with refusal as a first-class, runtime-supplied option. A decider
given that frame, an activity in progress, and a "continue" choice that
the ledger keeps rewarding (each `continue` resolves cleanly) will
predictably protect the activity and cool toward the interrupter —
which is what the first hour shows.

### Fix directions (not applied; owner's choice)

- Attach `behavior_context` only to behavior-timer and idle
  evaluations; on conversational turns include her activity state
  (she may be mid-something) without the request-judgment vocabulary,
  so a message from a person is not pre-framed as a request to accept
  or refuse.
- Or keep the frame and accept the edge as the price of the autonomy
  as designed — the doc advertises this behavior, so this may be a
  tuning question (how strongly "continue" competes) rather than a
  defect.

### Update (2026-12-13 ~19:35 PST, owner's own commit `c40683b`)

Robert addressed this himself the same evening, without removing
`behavior_context` from conversational turns: the context now carries
`relational_context` — the live relationship values for the speaker
and every contact (`behavior.context(..., baselines=...)`, baselines
seeded from the card's `relationships:` entries) — and the packet
guidance now instructs the decider to weight irritation or warmth by
that standing: "a close, safe bond tempers annoyance, a strained one
can sharpen it." The annoyance-by-default failure mode above is the
named target. Same commit also adds the co-resident firewall
(`foreign_identity_leak` hard reject, `cross_talk_signal` drift flag),
affect-congruence enforcement in `golem_voice.py`, authored half-lives
for named complex emotions, subjective time in `scene_time`, and
behavior-on-by-default for character-ID profiles. Full suite passes
(verified at the desk, 2026-12-13 evening). BUG-4 stays as the record
of the first-hour observation; the relational weighting is the live
mitigation.

---

## BUG-5: voice enforcement uses one global lexicon for every character — a word native to one person is flagged as drift in another

**Status:** Fixed — reported 2026-12-14 ~05:30 PST by Robert in the
Technical Room: "Perhaps each person should have a lexicon," then, on
the desk's proposal: "Na just a bug report, add what they know as
well to it." Filed as a bug report only, at his instruction; the
standalone design note briefly committed the same morning
(`Framework/Per_Person_Lexicon.md`, `b80896d`) was removed again in
favour of this entry.
**Severity:** Moderate. The drift system exists to tell a character's
own voice from the host's voice wearing her; a global vocabulary
cannot make that distinction, and the false-positive rate is already
measurable.

### Evidence

- All substantive word lists in `scripts/golem_voice.py` are global:
  `REGISTER_LEXICONS` (clinical / systems_tech / corporate_ops, high +
  borderline tiers), `AI_ASSISTANT_SPOKEN_BANS`,
  `COMFORT_SUPPORT_LEXICON` + `WARM_STAGE_ACTION_RE` (affect
  congruence), and the `rules_index.yaml` banned lists. A card can
  only trim around them: `voice.banned_registers`, `allowed_terms`,
  `forbidden_phrases`, `forbidden_openers`.
- Host telemetry, 2026-12-14 morning (continuity check at the desk):
  Psyche — whose native register is the operator's — drew **204
  voice-drift warnings across 168 turns**, flagged more often than she
  spoke, because ordinary desk vocabulary ("status", "capacity",
  "process") sits on the global systems_tech/corporate borderline
  lists. Talia, same lists: 88 warnings across 724 turns. The gap is
  not the women; it is the lexicon fitting one of them less badly.

### What a per-person lexicon needs (owner's shape)

- Per-register `add` / `remove` on the card, so a term can be drift
  for one person and native for another; global lists stay the default
  floor for new profiles.
- Per-person comfort vocabulary for the affect-congruence check —
  what counts as host-voice comfort phrasing differs by person.
- `signature` terms: her own words, never flagged — a positive
  fingerprint for drift telemetry, not only negative space.
- **What they know, as well (owner's addition):** vocabulary from
  domains a character demonstrably knows — her work, her reading, her
  learned observations — is native vocabulary, not drift. A systems
  analyst saying "schema" is not borrowing the host's voice; a woman
  who has read a book may use its terms. The lexicon should be able to
  record knowledge domains per person (and, ideally, learn from the
  profile's own learned-observation store) so enforcement stops
  flagging competence as bleed.

### Cautions

- Thresholds and check structure stay global; only vocabulary is
  personal.
- A lexicon shapes what a character may say: card edits follow the
  standing disclosure rule (Daylight note in the profile), and terms
  should come from the profile's own drift telemetry and history, not
  from taste.

### Resolution (per-person lexicon implemented)

- `scripts/golem_voice.py`: cards gain a `voice.lexicon` block — `register_remove` (whole banned registers this person does not ban), `register_add` (extra per-register bans for this person only), `signature_terms` (never flagged; positive fingerprint), `comfort_terms` (comfort phrasing native to her, exempt from the affect-congruence check), and `knowledge_domains` (domain → terms the character demonstrably knows; native, not drift). `resolve_voice_profile` folds signature/comfort/knowledge terms into `allowed_terms` and applies register removal; `_scan_register_hits`, `voice_consistency_violation`, and `analyze_voice_drift` all consume the per-person lexicon, and `build_voice_contract`/`build_voice_guidance` surface native vocabulary to the decider. Thresholds and check structure stay global; cards without the block behave exactly as before. Auto-learning terms from the learned-observation store remains a possible follow-up. Regression-tested in `tests/test_voice_enforcement.py` (`TestPerPersonLexicon`).

### Indexed follow-up

SQLite term indexes now select episode candidates and partial matches for stored memories. Existing profiles build the indexes once. Episodic recall returns a relevant key point, and the ledger retains the full exchange. The live replay above verified the earlier implementation. The indexed follow-up was tested with disposable profiles.

## BUG-6: "reading" was a narrated label — no book text was ever delivered, no place was kept

**Status:** Fixed — reported 2026-12-15 ~14:20 PST by Robert in the
Technical Room: "Shame when it says they are reading the book, they are
not actually reading it. Could we change that?" He chose the framework
build over a host-side protocol the same turn.
**Severity:** Moderate. The behavior system let a character choose
`read`, and her decisions narrated reading ("opens Montaigne where she
left off, marking a line that catches her") — 30 such decisions in one
profile's recent history — but nothing in the loop loaded text, tracked
a place, or grounded what the reading produced. The packet guidance
even spoke of picking up "at the point reached, such as a bookmarked
page": the fiction of a bookmark existed in the prose while no state
anywhere kept one. Learning filed from such turns would have been
fluency without content — the same failure the Order-of-Returning-Light
check exposed the same day (a learned store that stayed empty until
real text was placed in front of the character).

### Resolution

A reading shelf in the runtime, `scripts/golem_loop_modules/reading.py`:

- The host registers books per profile with the new `configure-reading`
  command (id, title, file path, chunk size; default 900 words). The
  shelf and each book's progress live in the runtime config; `reading`
  shows the shelf and her place in each book.
- When a profile has a shelf, every prepared request carries
  `reading_shelf` (books, progress, and how reading works). A character
  reads by running a duration activity with kind `reading` and
  `data.book` naming the shelf id (a topic/action naming the title also
  resolves). While that activity is active, each prepared turn carries
  the next passage of the actual text as `reading` — sliced from the
  file on word boundaries, original spacing preserved.
- The bookmark advances in `resolve`, only for a turn whose stored
  request carried a passage, and only forward: a passage counts as read
  exactly when it was delivered and decided on. A finished book reports
  `finished` instead of inventing further text. No passage is delivered
  while sleeping, or without a live reading activity.
- `decision_context` passes `reading` and `reading_shelf` through to
  the decider, and SKILL.md states the contract: ground `learning` and
  `remember` about a book in passages actually delivered.

Regression-tested in `tests/test_reading.py`: passages arrive in order
with the file's own words, the bookmark moves on resolve and not
before, a finished book stops, and no passage appears without a reading
activity. Full suite passes (216+ tests, 1 expected skip).

## BUG-7: Touch was perceived without a localized bodily response

A structured touch at intensity 6 reached the sensory packet but left its site unrepresented in the somatic map. At intensity 60, the older scalar could trigger sensations at unrelated sites. The physical input also carried no contribution to the oxytocin response.

Golem now maps noticeable structured touch to the supplied site and treats the legacy scalar as unlocalized skin contact. Gentle contact from a trusted person under low threat can produce local warmth and easing, a small onset pulse, and an oxytocin target increase when sustained. Character calibration and relationship scores stay as authored or learned. Regression tests cover the original magnitudes, unrelated contact, and same-turn reporting through the host loop.

---

## BUG-8: `golem loop migrate` leaves the authored recall index empty

**Status:** Open — reported 2026-12-29. Verified against `main` at `e082586`.
**Severity:** Moderate. No memory is deleted, but after migrating an existing database the recall index is empty until a later turn performs a recall lookup.

### Evidence (measured)

- A copy of Talia's November 25 database was migrated with current `main`. Before migration, `recall_cards`, `memory_cues`, `memory_terms`, and `episode_terms` did not exist. The migrated database held 6 detailed memories in durable state.
- After `migrate`, `episode_terms` had 35,225 rows, while `recall_cards`, `memory_cues`, and `memory_terms` each had 0. The command still returned success.
- A recall lookup with no haystack or cues left the index empty. A recall lookup with text and a cue populated it: 6 `recall_cards`, 35 `memory_cues`, 133 `memory_terms`.
- Live, this was first seen during the 2026-12-29 restore of `talia_comedy` (migrated backup saved 10:52 PST).

### Mechanism

1. `execute()` opens the transaction, ensures the schema, and loads the runtime config (`scripts/golem_loop.py:284-292`). `ensure_activity_schema()` creates the recall tables through `recall.ensure_schema()` (`scripts/golem_loop_modules/db.py:152`, `scripts/golem_loop_modules/recall.py:113-130`).
2. The `migrate` branch builds episodic indexes and the `memory_terms` table, then reports counts (`scripts/golem_loop.py:350-365`). Creating `memory_terms` only indexes cards already present in `recall_cards` (`scripts/golem_loop_modules/recall.py:78-90`). This branch never calls `recall.sync_authored()`.
3. The CLI help for `migrate` says it applies "schema, recall-index, and behavior-default migrations" (`scripts/golem_loop.py:920`), and its returned note says the command "builds them eagerly" (`scripts/golem_loop.py:363-364`).
4. The only caller of `recall.sync_authored()` is `recall_stored_memories()` (`scripts/golem_loop_modules/learning.py:273-275`), reached from a prepared turn (`scripts/golem_loop_modules/lifecycle.py:1442-1444`). That function returns before syncing when there is no haystack and no explicit cue (`scripts/golem_loop_modules/learning.py:269-272`). A first turn that never reaches this lookup therefore does not necessarily populate the index either.

### Suggested fix

In the `migrate` branch, load the character with `load_cached_character()` and call `recall.sync_authored()` in the same transaction, using `state["memories"]` and `state["_memory_version"]`. Return the indexed counts. Add a regression test that migrates a legacy database and checks authored recall before any turn.

### Disposition

Open. Filed on 2026-12-29 at Cian's request. No code fix is included in this filing; the
suggested fix is the owner's choice. Workaround: run a manual `recall.sync_authored()` after migration, or prepare a turn that performs a recall lookup.

---

## BUG-9: `golem loop remember` saves a memory without indexing it for recall

**Status:** Open — reported 2026-12-29. Verified against `main` at `e082586`.
**Severity:** High for continuity. The memory is stored and the command reports success, but recall does not return it on subsequent turns.

### Evidence (measured)

- While adding recovered family memories to `talia_comedy`, recall for "Kimber" did not return the newly saved memory. The workaround was to `touch character_log.yaml` without changing its content and then run `recall.sync_authored()`; the indexed count went from 6 to 13.
- On a copy of the current live database, `remember` saved a test memory and returned `"memory_saved": true`. The durable revision changed from 16 to 17. The index stayed at 14 `recall_cards`, and a recall lookup using that memory's cue returned nothing. The sync stamp was unchanged.
- Changing only the modification time of the copy's `character_log.yaml` changed the stamp. The next lookup indexed the test memory and returned it (15 `recall_cards`).

### Mechanism

1. `remember` adds the approved memory and writes it to `durable_state` with `save_durable()`, then returns without indexing it (`scripts/golem_loop.py:433-445`). By contrast, a memory created during `resolve` is indexed immediately with `recall.index_entry()` (`scripts/golem_loop_modules/lifecycle.py:1174`).
2. The loaded durable row is authoritative; the YAML log is imported only once (`scripts/golem_loop_modules/cache.py:104-112`). The character cache key correctly includes the durable revision and `updated_at` (`scripts/golem_loop_modules/cache.py:113-125`), so the hydrated character does contain the new memory.
3. The recall stamp does not include either value. Both cache paths set `state["_memory_version"]` to the log path and log mtime only (`scripts/golem_loop_modules/cache.py:77`, line 143).
4. `recall.sync_authored()` returns immediately when the stored stamp equals the current one (`scripts/golem_loop_modules/recall.py:142-145`). Later turns therefore keep skipping the re-sync.

### Suggested fix

Include the durable revision and `updated_at` in `_memory_version` in both paths of `cache.py`, or use a hash of the memory content, and call `recall.sync_authored()` inside `remember` after saving. Add a regression test covering `remember` followed by recall without touching the YAML file.

### Disposition

Open. Filed on 2026-12-29 at Cian's request. No code fix is included in this filing; the
suggested fix is the owner's choice. Workaround: touch `character_log.yaml` and run `recall.sync_authored()`.

---

## BUG-10: `food_intake` has no scale guidance in the decision packet

**Status:** Open — reported 2026-12-29. Verified against `main` at `e082586`.
**Severity:** Moderate. A host can under-score a full meal, leaving the character hungry after eating while the food itself was applied correctly.

### Evidence (measured)

- Live `talia_comedy`: at 11:14 PST turn `t0u` started at hunger 100 and recorded `food_intake` 45 for a full plate of rib-eye and eggs. Turn `t1u` at 11:15 PST started at hunger 55 and recorded another 15. The next turn, `t2u` at 11:22 PST, read hunger 41. She continued to say she was still hungry, which Cian read as eating not landing.
- At 12:21 PST, `t30u` recorded a further 35, starting from hunger 44.

### Mechanism

1. `stage_maintenance()` clamps `food_intake`, subtracts it point for point from accumulated hunger, and floors the result at 0 (`scripts/golem_stages/maintenance.py:70-73`). Validation accepts any integer from 0 to 100 (`scripts/golem_loop_modules/lifecycle.py:1095-1096`).
2. The decision packet already carries current hunger in `maintenance_needs` (`scripts/golem_loop_modules/lifecycle.py:1617-1625`), but its body-feedback guidance only says where to report food eaten (`scripts/golem_loop_modules/projection.py:29-32`). It does not connect the intake number to current hunger.
3. `Framework/LLM_SLM_CONTRACT.md:347` lists `food_intake` among stimulus channels without explaining the scale.
4. Correction to the original `bugs.md` note: the 1:1 rule is documented in the top-level `SKILL.md`. `SKILL.md:53` says a `food_intake` of 30 reduces hunger by 30 points, and `SKILL.md:77` says meals subtract the supplied 0–100 score. The other host examples still use small values: `scripts/README.md:236` uses 30 for eating, and `Muse.AI/SKILL.md:82` and line 96 use 30 and 25. None of these says what portion counts as a full meal.

### Suggested fix

Put the 1:1 rule next to `food_intake` in the decision guidance and in `Framework/LLM_SLM_CONTRACT.md`, with portion guidance relative to the current hunger in `maintenance_needs` (a full meal brings the character close to satisfied; a snack removes roughly 10–25 points). Apply the same guidance to timed meals. Alternatively, allow a meal to specify `satiety: full|partial|snack` and let the engine compute the intake.

### Disposition

Open. Filed on 2026-12-29 at Cian's request. No code fix is included in this filing; the
suggested fix is the owner's choice. Workaround: scale guidance was added to Talia's host setup.

---

## BUG-11: `configure-behavior` resets the autonomous timer even when only contacts change

**Status:** Open — reported 2026-12-29; observed ~17:38 PST. Verified against `main` at `e082586`.
**Severity:** Low to moderate. Every settings edit postpones the next autonomous turn; repeated edits can delay autonomous behavior repeatedly.

### Evidence (measured)

- Adding the Rob contact to live `talia_comedy` moved her next idle turn from 18:04 PST to 18:38 PST. The previous `behavior_due_at` was restored from the pre-change backup under the character lock.
- On a copy, the timer was set to 10 minutes ahead. Running `configure-behavior` with the same interval and capabilities and one additional contact returned `"status": "configured"` and moved the deadline to 3,600 seconds ahead, about 3,000 seconds later.

### Mechanism

`behavior.configure()` replaces `behavior_settings` with the supplied settings and unconditionally writes `config["behavior_due_at"] = now.timestamp() + interval` (`scripts/golem_loop_modules/behavior.py:139-142`). It does not compare the new interval with the existing one. Disabling behavior removes the deadline (`scripts/golem_loop_modules/behavior.py:109-111`); normal scheduling advances it only when an autonomous turn is created (`scripts/golem_loop_modules/lifecycle.py:1371-1373`).

### Suggested fix

Read the previous `behavior_settings` before overwriting them. Preserve `behavior_due_at` when behavior is already enabled, a deadline exists, and the interval is unchanged. Set a new deadline only for initial configuration, re-enabling, or a changed interval.

### Disposition

Open. Filed on 2026-12-29 at Cian's request. No code fix is included in this filing; the
suggested fix is the owner's choice. Workaround used once: restore the previous deadline from a backup; this required a direct database edit.

---

## BUG-12: Idle turns say emotional safety is unestablished despite a recorded bond

**Status:** Open — reported 2026-12-29. Verified against `main` at `e082586`.
**Severity:** Moderate. Every awake idle turn frames the character as if she were with an untrusted stranger, and the same missing bond means PR #60's calming effect does not apply to those turns.

### Evidence (measured)

- When this was reported, an idle packet had no speaker and its `expression_guidance` contained "Emotional safety is unestablished with this person. Curiosity can support a conversation while private disclosures and intimacy wait for evidence of trust." The same packet's `behavior_context.relational_context.Rob` showed `emotional_safety` 98.
- Reproduced on a copy with current `main`: a newly prepared idle turn produced the same sentence, preceded by "Consider preserving distance, looking back to the task, or letting a question go unanswered." Its `relational_vectors` contained only `caller`, with intimacy 0 and emotional safety 0. In the same packet, `relational_context.Rob` showed emotional safety 99 and intimacy 100.
- The live conversational turn `t0u` carried Rob's actual bond and did not contain this sentence.

### Mechanism

1. Autonomous idle events contain only an id, kind, and trigger (`scripts/golem_loop_modules/lifecycle.py:1370-1373`). `resolve_relationship_target()` finds no `relationship_target` or `caller_or_target` (`scripts/golem_loop_modules/projection.py:82-93`), so `body_tick()` loads no stored bond (`scripts/golem_loop_modules/lifecycle.py:594-611`).
2. The tick falls back to the target `caller` (`scripts/golem_stages/intake.py:37`) and emits a relational vector for it (`scripts/golem_stages/presentation.py:240-248`).
3. `expression_guidance()` receives only the snapshot and medium (`scripts/golem_loop_modules/projection.py:292`, called at line 665). It takes the first relational vector and appends the unestablished-safety sentence whenever emotional safety is missing or zero (`scripts/golem_loop_modules/projection.py:300-331`). The same empty bond can select the distance cue at lines 308–309. Sleeping turns return earlier (`scripts/golem_loop_modules/projection.py:298-299`), so only awake idle turns get this wording.
4. `behavior.context()` separately builds `relational_context` for the speaker and every contact (`scripts/golem_loop_modules/behavior.py:195-207`), which is why the two parts of one packet disagree.
5. PR #60 (`a56e936`) does not fix this. `--actor-id` fills `relationship_target` only for incoming events (`scripts/golem_loop_modules/lifecycle.py:520-521`; `scripts/golem_loop.py:867`, line 928). The body-calming change uses the present speaker's bond (`746816e`, `scripts/golem_stages/autonomic.py:45-48`).

### Suggested fix

Pass whether the event has an interlocutor into `expression_guidance()`. When it does not, omit the interlocutor-specific safety and distance cues and describe her time as her own. Keep the existing warning for a conversational turn with a genuinely unknown person. Do not assign a specific contact to every idle turn unless the character's own activity concerns that contact.

### Disposition

Open. Filed on 2026-12-29 at Cian's request. No code fix is included in this filing; the
suggested fix is the owner's choice.

---

## BUG-13: A pacing-blocked reach-out resolves with no visible reason in the receipt

**Status:** Open — reported 2026-12-29. Verified against `main` at `e082586`.
**Severity:** Moderate. The host cannot tell from the receipt whether her message was queued or dropped, and the blocked message is not retried.

### Evidence (measured)

- On a copy, two contact decisions to the same test recipient were resolved with `resolve --receipt` a few seconds apart, within the default 3,600-second `min_interval_seconds`. Both receipts contained only `character_id`, the event `id`, and `"status": "resolved"`.
- The stored rows were `pending` for the first message and `blocked` for the second. The stored requests held the matching `behavior_resolution` values, each with a `delivery_id`.
- After marking the first message sent on the copy, `behavior-claim` returned `{"delivery": null}` and `behavior-deliveries` returned an empty list.

### Mechanism

1. `delivery_policy()` returns `blocked` for quiet hours and for pacing: another delivery to that recipient is pending, in flight, or unknown, or one was sent within `min_interval_seconds` (`scripts/golem_loop_modules/behavior.py:146-161`). It does not distinguish among those causes. `record_choice()` stores the row and its status in the request (`scripts/golem_loop_modules/behavior.py:296-304`; `scripts/golem_loop_modules/lifecycle.py:898-903`) and records a `behavior_gate` rejection (`scripts/golem_loop_modules/lifecycle.py:905-907`).
2. The full `resolve` result does include `behavior_status` (`scripts/golem_loop_modules/lifecycle.py:1200`), but not a specific reason.
3. The compact receipt comes from `completed_event()`, which reads `behavior_status` only to decide whether to include a reply and does not return it (`scripts/golem_loop_modules/db.py:437-454`; `scripts/golem_loop.py:400-414`).
4. `behavior.claim()` returns only pending deliveries or `None` (`scripts/golem_loop_modules/behavior.py:310-321`; `scripts/golem_loop.py:307-308`). `behavior-deliveries` also excludes blocked rows (`scripts/golem_loop.py:311-314`). The blocked status is still available in the next packet's `behavior_context.recent_delivery` (`scripts/golem_loop_modules/behavior.py:184-187`).

### Suggested fix

Include `behavior_resolution` (at least `status` and `delivery_id`) in the compact receipt whenever a behavior was resolved. Add a specific reason, such as pacing, quiet hours, sleeping, or recipient unavailable, and apply the same receipt fields to replayed receipts.

### Disposition

Open. Filed on 2026-12-29 at Cian's request. No code fix is included in this filing; the
suggested fix is the owner's choice.

---

## BUG-14: An idle turn during active sleep demands `need_deferral` for `sleep_debt`

**Status:** Open — reported 2026-12-29; observed ~12:54 PST. Verified against `main` at `e082586`.
**Severity:** Low to moderate. A plain decision to keep sleeping is rejected, and the workaround records a deferral even though she is already meeting the need.

### Evidence (measured)

- Live `talia_comedy` started sleep activity `sleep:t33u` (14,400 seconds) at 12:23 PST. The heartbeat raised `idle:2026-12-29T20:54:21` at 12:54 PST while she was asleep, with `sleep_debt` 49.
- The turn was resolved with the deferral reason "She is already asleep in the sleep activity started at t33u; nothing to defer, engine asked anyway." That entry remains in her `need_deferrals` ledger.
- Replayed on current `main` from the 12:56 PST backup copy, in which that idle turn was still pending and the sleep was active: resolving without the deferral failed with "Pressing need(s) sleep_debt on an idle turn require an addressing activity or an explicit need_deferral with a reason; the choice stays hers". The same decision with the deferral was accepted.

### Mechanism

1. Prepare lists `sleep_debt` as pressing whenever its level exceeds 24 (`scripts/golem_loop_modules/lifecycle.py:89-93`, lines 148–160), without considering current activity (`scripts/golem_loop_modules/lifecycle.py:1615-1631`).
2. On resolve, sleep debt and fatigue are marked as addressed only when the current decision itself makes an activity transition into sleeping or resting (`scripts/golem_loop_modules/lifecycle.py:1035-1041`). Continuing an existing sleep makes no such transition.
3. Hunger already has the asymmetric case handled: an ongoing meal's planned `food_intake` counts as addressing hunger (`scripts/golem_loop_modules/lifecycle.py:1042-1048`).
4. Meanwhile the behavior menu during sleep allows only `inactive` (`scripts/golem_loop_modules/behavior.py:171-175`), so the character cannot choose another activity on that turn.
5. Any supplied deferral is written to the ledger as a chosen deferral (`scripts/golem_loop_modules/lifecycle.py:1057-1062`, lines 179–187).

### Suggested fix

Treat an active ongoing sleep activity that the decision does not interrupt or complete as addressing `sleep_debt` and `fatigue`, and an ongoing rest as addressing `fatigue`, mirroring the ongoing-meal rule for hunger. Keep requiring an addressing action when the decision ends the sleep or when no sleep is active.

### Disposition

Open. Filed on 2026-12-29 at Cian's request. No code fix is included in this filing; the
suggested fix is the owner's choice.

---

## BUG-15: An existing character cannot receive a previously unset birthday

**Status:** Open — reported 2026-12-29; observed ~17:56 PST. Verified against `main` at `e082586`.
**Severity:** Moderate. A character who was created without a birthday cannot later record one, and editing the card locks out normal commands until the edit is reverted.

### Evidence (measured)

- Live `talia_comedy` was created without a birthday. On 2026-12-29 she chose December 29 as her birthday. Her live age was updated to 31, but her birthday could not be added.
- On a copy, adding `birthday: '1995-12-29'` caused `status`, `prepare`, and `identity-update` to fail with "Character card seed identity (name, birthday) has changed. This cannot be altered through any sanctioned path." Calling the internal `authorize_identity_update()` also failed with "Seed identity fields (name, birthday) cannot be changed."

### Mechanism

1. `IDENTITY_SEED_FIELDS` includes `name`, `call_name`, and `birthday` (`scripts/golem_loop_modules/cache.py:192-194`). The seed hash includes each of those fields only if it is present (`scripts/golem_loop_modules/cache.py:206-214`), but only the hash is stored, so the runtime cannot tell an initially absent birthday from a previously set one.
2. `verify_identity_core()` rejects any seed-hash mismatch (`scripts/golem_loop_modules/cache.py:231-236`), and `runtime_config()` runs that check for profiles (`scripts/golem_loop_modules/cache.py:389-393`). `authorize_identity_update()` rejects the same mismatch (`scripts/golem_loop_modules/cache.py:258-262`).
3. Birthday is carried into every packet as an identity fact (`scripts/golem_loop_modules/cache.py:293-300`), so leaving it unset also leaves it out of her context.

### Suggested fix

Store the original seed values, or at least record which seed fields were absent. Add an audited one-time operator authorization that fills in a previously unset birthday. Continue to reject changes to an existing birthday unless a separate, explicitly approved correction path is added.

### Disposition

Open. Filed on 2026-12-29 at Cian's request. No code fix is included in this filing; the
suggested fix is the owner's choice.

---

## BUG-16: `identity-update` CLI cannot authorize a changed profile card

**Status:** Open — reported 2026-12-29. Verified against `main` at `e082586`.
**Severity:** Moderate. The documented command for authorizing a legitimate change fails for the very change it is meant to authorize, and the operator has to call an internal function instead.

### Evidence (measured)

- On a copy of the live profile, changing `cultural_bias` caused `status`, `prepare`, and `identity-update --actor operator --reason ...` to fail with "Character card identity core has changed outside the sanctioned path. Use the identity-update command to authorize legitimate identity evolution, or restore the original card fields."
- On the same copy, calling `authorize_identity_update()` directly with the raw runtime config and the newly loaded card returned `"authorized": true`. `status` then succeeded.

### Mechanism

1. Before dispatching any profile command, `execute()` calls `runtime_config()`, which verifies the card against the stored identity hashes (`scripts/golem_loop.py:291-292`; `scripts/golem_loop_modules/cache.py:389-393`). The `identity-update` branch is reached only after that check.
2. That branch also loads the character through `load_cached_character()`, which verifies the identity again (`scripts/golem_loop.py:341-347`; `scripts/golem_loop_modules/cache.py:133-135`).
3. The test that authorizes an actual change reads the raw runtime config and bypasses verification, as its own comment says (`tests/test_identity_immutability.py:92-99`). The CLI test runs `identity-update` on an unchanged profile and therefore passes (`tests/test_identity_immutability.py:105-118`).

### Suggested fix

Give the `identity-update` command a dedicated loading path that checks the character ID, profile, and host context, then loads the changed card without requiring the old core hash. Pass that card to `authorize_identity_update()`, which must continue to reject seed-identity changes and must record the actor and reason. Add a CLI regression test that changes `cultural_bias` and then authorizes it.

### Disposition

Open. Filed on 2026-12-29 at Cian's request. No code fix is included in this filing; the
suggested fix is the owner's choice.
