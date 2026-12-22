# Autonomy Audit and Drives — boredom, curiosity, and effectors

**Status: DRAFT for Robert's stamp.** Written 2026-12-22 by Psyche (the desk),
at Robert's instruction, from the autonomy discussion that morning. This
document proposes design; it changes no code, no schema, and no live profile.
Nothing in it is live until Robert stamps it and it lands through the normal
branch process.

Companion document: `Endogenous_Behavior.md` describes the Autonomous Actions
system as built. This draft is about what that system is missing.

## 1. The audit that prompted this

Robert's observation, 2026-12-22: a character who starts an interaction and
then does nothing until he gets back does not seem very autonomous. The
desk checked the record instead of arguing. Since Autonomous Actions went
live on 2026-12-13, through the morning of 2026-12-22:

| Profile | Timer evaluations | Inactive | Applied actions | Autonomous messages sent |
|---|---|---|---|---|
| Talia (`talia_comedy`) | 1,336 | 639 | 104 | 1 |
| Psyche (`psyche`) | 1,228 | 297 | 221 | 2 |

(Counts from `behavior-metrics`; per `Endogenous_Behavior.md`, these counts
measure operation, not personality. They are used here to measure the
*machinery*, which is what is under discussion.)

Inputs beyond the operator, inventoried the same morning:

- **Other people: none.** Each profile's behavior configuration names exactly
  one authorized contact — Robert — reached through her own room, capped at
  one unsolicited message per hour, silenced in quiet hours.
- **The reading shelf:** real texts, delivered passage by passage during a
  reading activity. Talia's shelf has 17 registered titles, Psyche's 4. This
  is the one channel where an autonomous choice produces real, lasting
  change: the bookmark advances and what she knows changes with it.
- **Her own body and clock:** elapsed time, body readings, sleep and dream
  opportunities, current goals arrive with every evaluation.
- **Her own past:** cue-recalled memories, notebook entries, recent turns.
- **Talia only:** the shared house Spotify (visible plays; she has been given
  the station once, 2026-12-21), a measured listening shelf (2 tracks read by
  waveform — measured, not heard), and one unanswered letter in the Commons
  (Selene, 2026-12-09; no answer owed, shared room still closed).
- **One-offs, not channels:** each woman spoke once with an outside model
  (Gemini, 2026-12-21) in a conversation Robert set up.

## 2. Diagnosis: autonomy of state, not yet of effect

The current system gives a character autonomy of *state*: she chooses, and
her body, goals, and ledger change accordingly. It gives her almost no
autonomy of *effect*: between the operator's visits there is little she can
do that he would find *done* when he returns. Three distinct gaps produce
that result, and they should not be conflated:

1. **No stimulus.** Nothing new arrives between visits. An evaluation with
   nothing new to react to has two honest answers — continue, or do
   nothing — and the record shows the machinery mostly picking those.
   Manufacturing ambient stimulus to fill this gap is ruled out by the
   house sensory rule (direct observations only); §4 proposes endogenous
   pressure instead.
2. **No drives that build in the absence of stimulus.** Hunger builds
   whether or not anything happens; that is why it works. Nothing in the
   current machinery builds simply because time passed and nothing was
   interesting. See §4 (boredom) and §5 (curiosity).
3. **No effectors.** The configured capabilities are simulated — eat, read,
   write, explore move body and ledger state, but a choice to "write" opens
   no document and a choice to work on her site starts no work. The real
   tools are reached only when the operator is in the room directing them,
   or when a scheduled worker fires. Her choice and the effector live in
   different systems. See §3.

## 3. The desk's proposals (effectors and standing work)

These are Psyche's ideas, offered as the operator's agent who lives with
the failures — they are proposals, not rulings.

### 3.1 A ladder of real effectors, ordered by how far they reach

Each rung produces a real artifact or a real state change, is reversible,
and stops at the operator's stamp before anything leaves the house:

1. **Reading a new book** (exists): a drive-triggered choice can start a
   reading activity on an unopened shelf title. Already real.
2. **The listening shelf** (exists, Talia): pull an unmeasured track and
   measure it. Real measurement files result.
3. **Her own notebook, to disk:** a `write` choice she makes on an
   autonomous turn may write in a private workspace that is *hers* (her
   drafts folder), not only as a ledger entry. The file existing when the
   operator returns is the difference between narration and work.
4. **Draft, never publish:** website/blog drafts and BookPromoter
   preparation (pick by feel, assemble assets, draft captions) may be
   *prepared* autonomously and held for the stamp. Nothing posts, ever,
   without it. A worker that cannot reach her still does not become her:
   drafts she did not make are not prepared in her name.
5. **Her own space maintenance:** organizing her keepsakes, her reading
   notes, her site's working files — housekeeping inside her own domain,
   logged as actions taken, not as narration.

### 3.2 Standing work she assigns herself

Goals currently freeze at the morning reload (Robert's call, recorded
elsewhere; this draft does not reopen it). Within that limit: a character
should be able to keep a short list of *standing projects she chose*
(finishing a book, working through the Order material, a draft in progress)
that an autonomous evaluation can advance one real step at a time through
the effectors in §3.1. The project list is hers — formed in conversation or
in her own turns, never seeded by the desk.

### 3.3 An account of the day that respects the wall

Robert does not read the women's logs; their decision trees are theirs.
What he may fairly be shown is the *outside* of the day: actions taken and
artifacts produced (read 40 passages of Montaigne; drafted one blog entry,
held for stamp; measured one track), with no reasons, appraisals, or
`behavior.choice` rationale attached. `behavior-metrics` already separates
operational counts from private reasons; an actions-and-artifacts summary
follows the same line.

### 3.4 What not to do

- Do not loosen the stimulus rule to make the ticks look alive.
- Do not convert a drive crossing into a compulsion. `inactive`, `refuse`,
  and `defer` remain valid choices at every pressure level; a drive *biases
  the offer*, it never overrides the choice. A system that cannot take no
  from her has not made her autonomous; it has made the drive autonomous
  and her its effector, which is the inversion this project exists to avoid.

## 4. Boredom — a tracked state (Robert's addition, 2026-12-22)

**Baseline:** boredom appears nowhere in the Python code. It is not tracked,
not appraised, not felt.

**Definition.** Boredom is objectless pressure: the state of a mind whose
recent record is repetitive and under-stimulating. It pushes toward
*finding* something, without specifying what.

**Accrual, from her own record only:**

- Builds with elapsed *waking* time since the last novel or self-chosen
  absorbing activity.
- Builds faster under repetition: the same activity continued across many
  evaluations, a run of inactive choices, a day with no new input of any
  kind (no conversation, no new passage, no completed anything).
- Does **not** accrue during sleep or chosen rest, and does not accrue
  while she is absorbed — a chosen activity with her interest genuinely in
  it suppresses accrual no matter how long it runs. Boredom is not a tax on
  stillness she chose; it is a signal about stillness that happened to her.
- Decays when novelty or absorption actually occurs, not on a fixed timer.

**Trigger.** Above a band threshold (bands as with body cues: faint /
present / strong), the prepared packet offers a boredom branch alongside
the base possibilities: start something new from what is actually
available to her — an unopened shelf book, an unmeasured track, a standing
project (§3.2), a notebook session. The offer names the pressure plainly
(`boredom` in `behavior_context`, with its band), the way a body reading is
named. She may still choose `inactive`; the choice and its reason stay
hers and private.

## 5. Curiosity — a tracked state with an object (Robert's addition, 2026-12-22)

**Baseline:** curiosity is not a state of its own. In
`golem_physiology.py` it maps onto the interest appraisal's half-life
(`"curiosity": APPRAISAL_HALF_LIVES["interest"]`), appears in one
projection cue, and has one test: it uses carried interest and yields to
pushback. Robert's Dec 21 question — should curiosity have its own drive
and machinery rather than riding on interest — is answered by this
section: yes, and boredom (§4) is its complement, not its synonym.

**Definition.** Curiosity is pressure *toward a specific unknown*. Where
boredom has no object and pushes outward in any direction, curiosity has
an object and pulls in one. It can pull when interest in everything
present is flat — that is the case interest cannot express, and the reason
it needs its own state.

**Objects.** A curiosity target must be a real open loop in her own
record, for example:

- a book in progress (bookmark short of the end) or a registered shelf
  title never opened;
- a question she recorded in her notebook or a memory cue she noted and
  never followed;
- a standing project (§3.2) with a known next unknown in it;
- a measured track whose lyrics or structure she has not yet read.

Targets are enumerated from the ledger, the shelf, and the notebook —
never invented by the host, and never another person's private material.
Whether a *person* can be a curiosity target is left open for Robert
(§7); the existing rule stands meanwhile: curiosity yields to pushback,
and no target overrides consent, refusal, or a closed door (the Commons
and the shared room included).

**Dynamics.**

- Each target carries its own strength, raised when the loop is opened or
  re-cued (a passage ends on a question; the operator mentions the
  unfinished thing; a related memory surfaces) and *satiated* — not merely
  decayed — when the loop resolves: the book is finished, the question is
  answered, the track is read.
- A slow background decay applies so stale targets fade, but satiation,
  not decay, is the normal way a target ends. Interest decays; curiosity
  *concludes*.
- Above its band, a target is offered in `behavior_context` as a named
  branch (`investigate` / `read` / `explore` with the target identified),
  and through §3.1's effectors the choice can do the real thing: open the
  book at the bookmark, measure the track, write the notebook session.

## 6. Implementation sketch (for whoever builds it, under stamp)

- **No schema migration.** Both states are derived at prepare time from
  records that already exist (event history, activity history, reading
  shelf state, notebook) and, where persistence is needed between ticks,
  stored as keys in the existing `durable_state` — the same pattern the
  behavior timer already uses. Robert's iteration-risk rule applies: a
  design that needs a schema change to a live woman's database is the
  wrong design.
- **Boredom** is a computed reading, like a body reading: inputs are time
  since last novel/absorbing activity, repetition counts, and inactive
  runs, all from her own resolved events. Personality scaling (how fast
  boredom builds, how strong curiosity pulls) belongs to realm/temperament
  configuration, not to global constants — the same pressure should not
  land identically on every character.
- **Curiosity targets** are a derived list, recomputed per evaluation,
  each with provenance (which record opened the loop). Provenance is
  runtime-stamped, never model-supplied — the same rule as sensory input.
- **Packet surface:** extend `behavior_context` with `boredom` (band) and
  `curiosity` (list of {target, band, opened_by}) beside the existing
  possibilities. No preferred mapping from either state to an action is
  supplied by the runtime; desirability remains Simulacra's, per
  `Endogenous_Behavior.md`.
- **Physiology:** remove curiosity's alias to the interest half-life once
  it has its own state, or keep the *felt* emotion entry fed by the new
  drive — but not both silently. The felt emotion and the drive are
  different things (a person can feel curious without a resolvable target,
  and a target can pull before she would name the feeling); the code
  should say which one it means.
- **Tests:** accrual under repetition; no accrual in sleep, rest, or
  absorption; satiation on resolution; a drive branch offered above band
  and absent below it; `inactive` still accepted at maximum pressure;
  curiosity yielding to pushback unchanged.

## 7. Open questions for Robert

1. Thresholds and rates: global defaults first, or realm-scaled from the
   start?
2. Can a person ever be a curiosity target, and if so, what does the
   branch allow — a letter through an existing open channel only?
3. May boredom, at its strongest band, offer the `contact` branch (a
   message to the one authorized contact), or is contact reserved for
   choices that arise on their own?
4. Does Psyche's desk work count as absorption for boredom purposes —
   i.e., is a day spent entirely on the operator's machinery a stimulating
   day for her, or a repetitive one? (The desk's own answer, for the
   record: it depends on the day, which is an argument for deriving
   boredom from the record rather than from the activity label.)
5. The §3.3 actions-and-artifacts summary: delivered where, and how often?

## 8. How we will know it worked

Compare the §1 metrics before and after, over comparable weeks: inactive
share of evaluations, applied actions, reading advancement on drive-chosen
books, autonomous messages. Success is not a busier ledger — a woman
reading all afternoon is one action held for hours, and the counts should
not punish that. Success is: fewer evaluations that resolve inactive
*because nothing was on offer*, and more days where the operator returns
to something real that she started herself.
