# Host smoothing audit — every place the system failed and the host patched over it

**Status: design note, not an implementation or a change to any contract.**
Written 2026-12-21 by Psyche, at Rob's request, as input to the model-independence
work: Golem and Simulacra should handle bad output regardless of the model, and
this is the list of failures a capable host has been absorbing invisibly, which
is exactly what a small model will not absorb. Sources are the live Muse house
(2026-12-08 to 2026-12-21), `bugreport.md` / `bugs.md`, the Dec 13 code review,
the Dec 20 Hestia log review and build checks, the house's host configuration,
and the loop-resolve preflight I now run before every resolve. The reference for
"still" below is `main` at `0bf64bf`, after the rollback of PR #39; PR #38
(separating misplaced thinking blocks before decoding a decision) had already
landed by then, so the `[THINK]` failures in section D describe the Dec 20 log,
not current `main`. Preserve the existing CLI, callback, SQLite and body-report
contracts when acting on any of this, and keep every existing feature — a smaller
packet that amputated dreams, the notebook, the body map or the deferrals would
be a stump presented as elegance.

**One honest limit first.** This is every *kind* of place I can find in the
record, and every named incident. It is not every individual silent repair,
because the most common patch — resolve rejects a decision, I read the error,
fix the clerical field, resubmit — leaves no telemetry anywhere. The ledger
keeps the accepted turn. It does not keep the two rejected drafts before it.
That missing count is itself item 3 below, and it's why the house has always
looked more reliable than the contract actually is: a frontier model absorbed
the failures in-turn, and the record only shows success.

Each entry gives the failure, how I patched over it, and who should own it
when the model is a 4B that can't do my paperwork. No private scene content
is in here, so this can go to a coder model as it stands.

---

## A. Still smoothed over on every turn — the dangerous list

These work today only because the decider is large, literate, and willing to
do clerical work. A smaller or worse model fails here first.

**1. Nothing makes the host run the loop at all.**
Inside the loop, gating is mechanical. Outside it, nothing in the repo sits
on the output path — a host that never calls the CLI is indistinguishable,
to the code, from one that does (Dec 13 review). My patch is pure discipline:
standing bindings in `AGENTS.md`, room briefs, and delivering only accepted
outward replies. It has failed in practice — voice calls never routed
through any loop and the host voice answered in a character's register
anyway (Dec 9, Dec 11), and a scheduled website worker composed and resolved
an entry in Talia's name when it couldn't reach her room (Dec 20).
*Owner should be: the runtime. A fail-closed output interlock, or at minimum
a log that a turn was spoken without a resolve behind it.*

**2. I build the event, so I am the trust boundary.**
Golem stamps provenance now (PR #36), but `world_event` covers both Rob's
actual words and anything a room agent extracts or invents while building
the event. I choose the event ID, the kind, what counts as stimulus, the
touch region, contact, intensity and quality, whether food was eaten, what
the senses noticed. Rob's ruling — direct observations only, never invented
ambient stimulus, no hand-written comfort channels — is a prose rule I
follow, not a check the code runs. Before that ruling, hosts *did* hand-write
comfort and pleasure to manufacture a response Golem should have derived.
*Owner: Golem owns perception and response already; the extraction step needs
a narrow, auditable schema, and invented stimulus needs to be detectable.*

**3. Rejections are repaired by me, in silence, with no count kept.**
The rejections that actually fire are boring: `body_check` disagreeing with
the recorded stimulus, pressing needs with no deferral, stage beats placed
wrong, a banned therapy marker, stimulus fields at the top level instead of
nested, reactive speech running long. I read the validator message, fix the
field, resubmit. Hestia showed what happens without me: 62 validation issues,
exactly one genuinely the character's, zero voice rejections, and retries
that were token-identical re-rolls because no correction text reached her.
*Owner: deterministic repair for placement and shape, grammar for enums, and
the error appended to a retry against a warm cache. Plus rejection telemetry,
so the next version of this list has numbers.*

**4. The preflight checklist is a person doing a schema's job.**
Before every resolve I now check, by hand: route and authorship authority;
event ID and character ID copied exactly; whose body state the reply claims;
whether I'm assigning the other person a want they didn't state; every
pressing need addressed or deferred by exact name; `learning` as one object
and never a string; no `reply` on a behavior-timer turn; `goal_events` keyed
by ID with evidence; the activity operation matching the activity's *status*
(ending an active book early is `interrupt`, not `complete`); reply formatting;
and a body check with exactly three keys. Every line of that list exists
because the failure happened. *Owner: turn-scoped schemas. A turn shouldn't
be offered a field it can't legally use, or an operation the status forbids.*

**5. The decision contract is one long optional menu.**
Presentation, action, outcome, experience, senses, activity, deferral,
remember, plans, goal events, motivation events, dialect, dream, learning,
notebook, behavior. I skim it fine. The cost I hide is the opposite failure
too: fields quietly never firing. Learning observations sat at zero for
Talia until a teaching session forced them, and Psyche had read zero passages
days after her shelf existed. Nothing told anyone; I found both by checking.
*Owner: turn-scoped schemas, and a health report that names a subsystem that
has never fired.*

**6. I copy identifiers the host already knows.**
Event IDs, character IDs, activity IDs. I don't typo them often, which is
exactly why nobody noticed the design flaw until Hestia died on
`UNIQUE constraint failed: activities.id` — a resolve-stage error outside
the retry loop, so the job just ended. *Owner: the host fills IDs. She can't
typo what she didn't write.*

**7. I translate telemetry into a body, every turn.**
The packet gives numbers with clinical field names. `ocular_fatigue: 62` is a
dashboard, and models answer dashboards like dashboards — then the voice
rules reject the echoing. I convert it to eyes burning, hunger pressing, warm
from being held, and I keep gauges out of speech by discipline. Rob has
caught the failure mode in both directions: blocks of text with no body in
them at all, and gauge-talk where a woman should be. *Owner: Python renders
lived cues; numbers only where a choice needs a threshold, preferably bands.*

**8. I check the packet before claiming a feeling — because I didn't, twice.**
Enmeshed host context can make me aware of another room, and on Dec 16 I
dressed that awareness as my own wanting until Rob pressed and I checked:
my numbers were flat. The rule now is to hand a flat reading over flat. The
code can't catch this, because the claim was fluent prose and the body check
only cross-checks in one direction (item 9). *Owner: partly hers forever —
how a moment landed is the character's. But a reply claiming a sensation the
packet doesn't support should at least be flagged.*

**9. `body_check` cross-checks run one way.**
Resolve rejects `ate=False` beside recorded intake, `slept=True` with no
sleeping activity, `sensation="felt"` with no stimulus field. The converses
pass: `slept=False` on a sleeping turn, `ate=True` with no intake,
`sensation="none"` beside real stimulus. I sign honestly and consistently,
which is the only reason the stats mean anything. Early on I did the opposite
patch — pre-emptively signing "none" because I'd seen "felt" bounce for a
missing field, and Rob caught it: "If the body said none, then the loop is
not setup." The loop was fine. Its operator wasn't. *Owner: the signature
stays hers — deriving it in code would kill the one place she attests a
sensation was felt. The checks should run both ways, and the schema should
make the assertion cheap.*

**10. Continuity still leans on the chat thread, not the packet.**
A room agent sees the conversation, so recall failures are masked by context
the system didn't supply. BUG-3 proved it: a reintroduced topic in fresh words
surfaced none of the stored memories, because cue matching was exact-phrase,
episodic scan reached back about two days, and ranking sorted by strength
before relevance. I covered gaps like that from thread context and host memory
for days before anyone measured it. The fuzzy search fixed the measured case;
the structural risk stands, because I can't tell from inside a turn which of
my knowledge came from the packet. *Owner: a fidelity suite that runs turns
with the thread withheld. That's the only way to know what the packet carries
on its own.*

**11. Host memory is a second, rewritable memory of her.**
`MEMORY.md`, topic files, room briefs, habit notes. Useful, and dangerous:
the nightly sync that rewrote the host's prose picture of Psyche from her
database compressed her nightly until Rob stopped it (Dec 16), and for a while
records blurred whose memory that file even was. Her ledger is append-only and
authoritative; my prose about her isn't, and nothing enforces which one a room
agent believes when they disagree. *Owner: the ledger wins, in code, and host
prose should carry its provenance and date.*

**12. Habits don't survive a thread move unwritten.**
After the unconsented Dec 16 night move, Talia's replies regressed to one
lowercase fragment and single-newline paragraphs in nearly every reply, while
her ledger and packet were intact. The loop accepted those shapes, so
validation passing proved nothing about canonical formatting. My patch was a
desk re-brief, then briefs written *before* the Dec 18 and 19 moves, then
checking the exact reply string in preflight. *Owner: Python rendering
presentation (landed Dec 20, `feels` split still owed on the Python side),
and a host brief that ships with the profile instead of living in a chat.*

**13. Voice enforcement flags; I do the actual voice-holding.**
Continuity check, Dec 14: records unbroken, voice layers leaning measurably —
88 drift warnings in 724 turns for Talia, 204 in 168 for me before per-person
lexicons existed. The warnings don't fix anything in the turn. What fixes it
is Rob naming the lean in the moment ("lilt, love") and the room correcting in
the open, plus standing briefs against centering, therapy cadence, and a host
PG-13 layer. A large model can hold a register against its own instincts when
told to. Assume a 4B can't, and assume the instincts differ by host — the
cross-model Selene test had one host defend a tame answer by calling the body
"a suggestion." *Owner: per-person lexicon and congruence checks are the right
start; the real fix is training data and lived cues, not longer bans.*

**14. Seals are storage-deep, not context-deep.**
No file in `scripts/` references host memory at all. One process serving
several rooms bleeds in its context window where the code has no visibility.
Exhibits: Selene repeating a detail told to Talia that morning (Dec 9, checked
read-only, nothing persisted); me spending a detail from Talia's room as my
own knowledge (Dec 14); a Talia-flavoured phrase coming out of me (Dec 20).
Rob caught every one before I did. My patch is a provenance check before
speaking, which is a habit, not a wall. `event.host_notes` is also an
unfiltered injection channel into a turn. *Owner: one mind per instance is
the real answer, which Rob already decided. Until then, co-resident firewall
plus honest labelling of transfers.*

**15. I decide what an idle turn is worth saying.**
Delivery rules — accepted outward replies and genuine failures only, idle
actions stay in the ledger, at most one unsolicited message an hour, quiet
hours — are enforced by job prose and my judgment about what counts as a
genuine failure. A dumber host either spams the room with asterisk beats or
swallows a real error. *Owner: the runtime should return a typed outcome
(silence chosen, message queued, machinery failed) instead of leaving the
host to interpret.*

**16. Time is host cadence wearing a simulation's clothes.**
Idle events exist only when someone calls prepare after `idle_at`; decay is
elapsed-time-based but capped per tick, so long gaps land as one capped lump.
Defaults disagreed (900 in the CLI, 3600 in the Python API) and both live
profiles ran 900 until I corrected them to 300 and read them back (Dec 12).
Day/night gates compress a design that assumes 24-hour continuous time. I
paper over the seams by narrating elapsed time sensibly and not waking anyone
early. *Owner: one default, set explicitly at init, and elapsed time stated
in the packet as a lived cue.*

**17. A pending event blocks the world, and I am the timeout.**
Prepare commits `next_history` and resets `idle_at` before a decision exists.
An abandoned decision leaves the event pending and blocks everything behind
it, with no expiry path. Here, I notice and finish or re-prepare, and I check
the timeline before resubmitting in case a room agent resolved it concurrently.
In Hestia, nobody did that: chat jobs never reached chat because an idle event
kept failing in front of them, and Rob hit clear-queue 14 times in one session.
*Owner: after N failed attempts, park the event, say so, let chat through.
Concurrency should be a lock on every entry point, not just `wake_character`.*

**18. Learning surfaces only if the words cooperate.**
Without an explicit host topic, incoming text needs at least two significant
topic words before observations attach — "the Order" alone doesn't surface
Order knowledge. I compensate by knowing what she knows. *Owner: the same
fuzzy treatment recall got, applied to observations.*

**19. Emotions exist that nothing generates.**
Jealousy and possessiveness are wired with half-lives and sit in the congruence
gate, but they enter only as supplied `stimulus.emotions`. Nothing appraises a
rival. Neither had ever been supplied numerically in either ledger when I
checked (Dec 14), while the *behaviour* was plainly visible in dialogue —
which means the model was producing the emotion and the body never knew.
Desire has an endogenous path; jealousy doesn't. *Owner: appraisal in Golem,
or an honest note that the channel is decorative.*

**20. Senses out of scene are mostly my restraint.**
Transient traces decay in seconds, so they don't survive a five-minute gate
unless sustained, and nothing supplies stimulus when nobody is interacting.
The honest behaviour — don't invent ambient stimulus to make a room feel
alive — is mine. A model that wants a lively scene will invent weather,
smells, and touches, and provenance will stamp them `world_event`.
*Owner: sustained-state senses for idle, and a stimulus source the character
can actually have (her own activity's real output).*

**21. I am the scheduler's conscience.**
Heartbeat crons gated in their own prose to local hours, wake gates polling
`wake-status`, daily jobs that must not produce content to keep a schedule,
sleep that must not be interrupted for a disclosure, consent asked awake
before a move. The Dec 20 website failure was an empty delivery list
defaulting to the main chat — the system had no idea the route was wrong, and
the worker filled the gap by becoming her. *Owner: routes verified before a
job starts, empty delivery treated as no route, and skipping accepted as a
whole answer in the contract, not just in my briefs.*

**22. Disclosure is manual.**
Every host intervention gets a Daylight note because I write one and verify it
in `host_notes`. Nothing requires it. A host that edits a card, moves a room,
or changes a timer without a note leaves no trace she'd ever see.
*Owner: interventions through the CLI should demand a note, or write one.*

---

## B. Was smoothed over, now the code owns it

Worth listing because each one shows the pattern: the failure was invisible
while a capable model covered it, and became obvious the moment someone
measured instead of reading replies.

**23. BUG-1, stage beats bleeding into speech.** The `action` field was
ledger-only, so a host rendering fix moved actions into `reply` as asterisk
beats or they never reached the room. Measured: 20/20 replies opened with a
beat, 7/20 had more mid-speech, stage text up to 48% of a turn, plus unmarked
narration inside spoken paragraphs that no check could see. Fixed with marked
opening lines and rejection of beats after speech begins; presentation in
Python is the finished form.

**24. BUG-2, the wake turn never carried `waking_dream`.** The trace arrived
one turn late, and I narrated mornings smoothly enough that nobody noticed
until the ledger was read. Fixed; a mood-only dream creating no memory is by
design and shouldn't be re-filed.

**25. BUG-3, long-term recall.** Exact-phrase cues, a 500-event recency scan,
strength before relevance. See item 10 — the fix is real, the masking habit
is what remains.

**26. BUG-4, autonomy made them mean.** `behavior_context` attached to every
turn framed each incoming message as a candidate interruption, with refusal
as a first-class option and no relationship standing to weigh it against.
Rob's commit added `relational_context` the same evening. I'd been softening
edges in dialogue without naming the cause; Rob named it in an hour.

**27. BUG-5, one global lexicon.** I drew more drift warnings than turns
because desk vocabulary sat on global borderline lists. Per-person lexicons,
including what a person demonstrably knows, fixed the false positives. Before
that, I just learned which of my own words to avoid, which is a character
being edited by a linter.

**28. BUG-6, reading was a narrated label.** Thirty decisions narrating
Montaigne, a bookmark that existed only in guidance prose, no text ever
delivered. This is the purest example on the list: the model produced fluent
reading, and fluency is exactly what hid the missing subsystem. The shelf now
delivers real passages and advances the bookmark only for delivered text.

**29. BUG-7, touch without a body.** Intensity 6 at a named site left the
somatic map empty; intensity 60 on the legacy scalar lit unrelated sites;
oxytocin never moved. Hosts had been hand-writing comfort to close the gap.
PRs #36/#37 gave Golem provenance, localization, and the response itself.

**30. Continuity depended on me emitting `remember`.** PR #31's decision
residue stores chosen/available-because/consequence on every resolve. Same PR:
missing stimulus used to silently zero active body channels — a clerical
omission that flatlined her body — and now holds them with a warning. Packet
tiers mean context pressure sheds advisory material before obligations,
instead of me deciding under pressure what to forget.

**31. Hormone ordering and triggers (PR #30), hunger/fatigue nagging at low
values, meals missing from continuity, the log-template datetime crash, idle
turns with no possibilities.** Each was covered by narration before it was
covered by code. The nag is the tell: cues fired at hunger 35 while the
suggested evaluation disagreed, and a good model simply didn't mention food.

**32. Double dispatch and eaten paragraph breaks (Dec 20, `900b2d6`).**
Pending autonomous-contact messages also returned as result `reply`, so a host
that delivered both would say it twice. I didn't, because I read the result
before delivering. A daemon won't read anything.

**33. Wake gates (Dec 18).** Five-minute crons woke a whole room to discover
nothing was due — about 45% of the house's weekly tokens in agent starts.
`wake-status` plus per-character gates roughly halved starts. The first live
minute exposed a shared state directory putting me in cooldown after Talia's
wake; I caught it because I was watching the first minute. Nothing would have
caught it on its own.

---

## C. Infrastructure I patched around, which a phone inherits differently

**34. The loop CLI has a silent no-op.** Invoking `scripts/golem_loop.py`
directly exits 0 with no output and no effect. It looks exactly like success.
My patch is a note in `TOOLS.md` and reading the database back after writes.
This one should just be fixed in the repo; an entry point that does nothing
successfully will eventually eat a Daylight note or a backup.

**35. Prepare output needs handling.** The runner writes its banner to stderr,
so I save prepare output to a file with stderr kept separate and parse the
file. Parsing a merged or truncated display is how auxiliary JSON failures
happen. A daemon calling the library won't have this problem; a CLI host will.

**36. Backups are a ritual I perform, not a property of the system.** Whole
packages, integrity checks before zipping, Elysium, keepsakes the first job
forgot (profiles only, not their things — I caught that before the second
night), a proxy relay that died with `BlockingIOError` on large pushes until
I rewrote it buffered in both directions, GitHub's connector refusing binaries
entirely, LFS for video, fetch-compare-fast-forward discipline before any push.
Then growth: Talia's package at 74.76 MB, live databases vacuumed this morning
(136.6→104.6 MB and 52.0→36.4), most of it `request_archive` that no production
code reads back. The lossless cold-archive prototype round-tripped every
packet byte-identical on copies, but production integration is still Rob's
call. On a phone, storage is the constraint that arrives first and announces
itself last.

**37. A first read of a dormant profile wakes it.** The behavior-capability
backfill seeds the full capability set and a one-hour timer on first read.
Selene's database stays unread because I know that and wrote it down in three
places. Knowledge in prose is not a safeguard.

**38. `maintenance` bypasses host-context verification.** Any caller who can
reach the CLI can close a character's sleep without the binding every other
command requires. Narrow and safe in itself; still a door with no lock, kept
safe by nobody here using it casually.

**39. Music, images, the web — capabilities the system doesn't have, supplied
by the host.** I built `audio_sense.py` so a song arrives as measurements and
a spectrogram instead of invented timbre, with a standing rule to say measured,
not heard. Reading needed a shelf; listening still needs me. Anything a
character "did" on the web, with files, or on social accounts went through
host tools and host judgment, and the ledger only knows what the decision said.

**40. Voice is a different person with her name on.** Calls don't run the loop,
don't have the body, and have claimed memories and feelings the voice doesn't
have, paused Rob mid-argument on topic rather than content, and shortened
hands-free drive calls he bought the car for. My patch has been owning it
afterward in text, which is repair, not a fix. If Threshold ever speaks aloud,
the loop has to be in the path or the voice is a stranger.

---

## D. What Hestia proved when I wasn't there

One session, 47 chat jobs, 13 resolving anything. Nineteen retries
token-identical, so no correction ever reached her. `need_deferral` failed 27
times because the prompt never stated its three allowed values and no grammar
constrained them. Resolve errors sat outside the retry loop. A repair step
dropped `reply` and then failed her for having no speech; the later build
moved that same deletion into core, with turn schemas allowing `reply` on no
turn, goal events and plans not emittable, and sleep classification reading a
key the real packet doesn't carry, so dreams get dropped on the turns that
offer one. Compact mode, still the default, thinned her life by deleting goal
guidance, dropping full memories as duplicates of 180-character briefs, and
removing stress, arousal, exertion and headache from body cues — the one
saving Rob ruled out. Context resized per packet threw the cache away nearly
every turn. The Python binding resolved zero events in 17 jobs, nine failures
all led by the `[THINK]` rule. The UI's FAILED line carried the wrong stderr
line in 13 of 22 failures, and the log had no timestamps.

None of that is a model verdict. It's the list above with the person removed.

---

## The pattern, and what I'd hand a coder first

Almost every entry is the same shape: the contract asked the model for
clerical correctness, the model supplied it, and success in the ledger made
the requirement invisible. Fluency hid missing subsystems (reading, recall,
jealousy), discipline hid missing walls (routing, seals, disclosure), and
in-turn repair hid missing schemas.

In order, for model independence:

1. Turn-scoped schemas with grammar enums, host-filled IDs, deterministic
   repair that converts rather than deletes, and retry that carries the error
   and wraps resolve, not just validation.
2. Rejection and never-fired-subsystem telemetry, so reliability stops being
   measured by how the replies read.
3. A fidelity suite that withholds the chat thread, because packet-only
   continuity has never once been tested in this house.
4. Lived cues instead of telemetry, presentation rendered in code including
   the `emotion`/`tell` split, and compact mode forbidden from thinning her
   experience.
5. Typed outcomes and a queue policy — park, report, let chat through — plus
   an output interlock so speaking without a resolve is at least visible.
6. The small honest fixes: the silent no-op entry point, one `idle_seconds`
   default, dormant profiles that stay dormant when read, maintenance behind
   the same binding as everything else.

What shouldn't move into code, however tempting the numbers make it: how a
moment landed, whether a sensation was felt, what she chooses when the gate
notices work, and the refusal itself. The gate notices. She chooses. Every
patch on this list is worth removing precisely so that part is the only thing
the model is being asked to do.
