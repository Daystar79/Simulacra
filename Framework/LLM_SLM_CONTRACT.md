# Simulacra & Golem Output Contract Guide (LLM & SLM)

**Purpose:** Tell any general **LLM** or **Small Language Model (SLM)** host exactly what JSON Simulacra/Golem emits, how to read every field without leaking technical vocabulary, and what JSON the model must return to resolve a turn.

What this contract shares with manuscript drafting, and where live hosts are stricter or looser, is [Drafting vs live host](Drafting_vs_Live_Host.md).

For a general-purpose host's agent instructions, copy the [host AGENTS.md example](../Examples/HOST_AGENTS.md). It covers age verification, jurisdiction, and conservative defaults. The host verifies the receiving audience and selects a ceiling before preparing a turn. Golem checks the portrayed cast and can lower that ceiling.

What changed on 2026-12-21, the eight design rulings Rob made that day, and what's genuinely still open for the contract work is in the [contract handoff](LLM_SLM_Contract_Handoff.md). Read it before rebuilding a plan from this document.

Configured autonomous hosts receive `behavior_context` and can return the optional `behavior` decision. See [Autonomous Actions](Endogenous_Behavior.md) for scheduling, host delivery, and private state.

- **Golem** is deterministic Python physiology + time + loop state. It emits JSON on `stdout` (errors on `stderr`, non-zero exit).
- **The LLM/SLM** is the cognitive decider and renderer. It reads Golem's packet, decides what the character thinks, says, or does, and returns a decision JSON object.
- **Core rule:** Everything inside the packet is **off-page state**. Never repeat field names, scales, or clinical labels in spoken dialogue.

## Standing Rules (2026-12-30)

- **Model-agnostic contract.** This packet and decision contract must stay usable by any LLM or SLM host and any local runtime (llama.cpp, vLLM, SGLang, the Icarus Rust host). Never add model-specific fields, token budgets, or provider assumptions to the packet or the resolve schema. Host-side prompting guidance belongs in host instructions (e.g. [host AGENTS.md example](../Examples/HOST_AGENTS.md)), not in the contract.
- **Python/Rust parity.** `Simulacra` (Python) and `SimulacraRust` are two implementations of one framework. Every fix, behavior change, or contract change made in either repo must be mirrored in the other within the same change set, and [Design_Doc_Parity_Audit.md](Design_Doc_Parity_Audit.md) updated to match.

---

## 1. Which Output Surface Are You Reading?

| Entry Point | Returns | Who Uses It |
|---|---|---|
| `wake_character(db, decide)` / `golem loop prepare` | **Compact Decision Packet** (or `{prefix_hash, static_prefix, dynamic_turn}` with `split_cache=True` / `--split-cache`) | Live chat, autonomous agents, LLM & SLM hosts **(most common)** |
| `scripts/run.py golem --card ... --stimulus ...` | **Standalone Tick** (`psychosomatic_snapshot`, `golem_meta`, `next_history`) | Stateless diagnostics, custom runtimes, manuscript drafting |
| `golem loop resolve` | **Resolution Receipt** (`resolved`, `body_check_stats`, `voice_drift_stats`, optional `body_response`, optional `body_feedback_warnings`) | Loop orchestration & host delivery |
| `golem loop status` | **Operator Status** (`history`, `activities`, `pending`, `operator_flags`, stats) | Host monitoring (never inject into the character's room) |

---

## 2. Compact Decision Packet (Per-Turn Input to the Model)

### 2.1 KV-Cache Split Mode (`split_cache=True` / `--split-cache`) — Recommended for LLMs & SLMs

```json
{
  "prefix_hash": "sha256-hex-of-canonical-static-prefix",
  "static_prefix": {
    "character_id": "mara",
    "identity_anchor": { "...": "..." },
    "voice_contract": { "...": "..." },
    "dialect": "optional persistent preference",
    "motivations": { "...": "..." },
    "incentives": { "...": "..." },
    "current_goals": { "...": "..." }
  },
  "dynamic_turn": {
    "event": { "...": "..." },
    "at": "2026-12-10T19:30:00+00:00",
    "body": { "...": "..." },
    "emotions": { "...": "..." },
    "voice_guidance": { "...": "..." }
  }
}
```

- **`static_prefix`** holds only slow-changing identity and voice rules (no timestamps, body scores, or rolling history). Its JSON and `prefix_hash` stay byte-identical across turns so prompt/KV caching (OpenAI/Anthropic/Gemini caching, llama.cpp, vLLM, SGLang) stays warm.
- **`dynamic_turn`** holds the per-turn scene, body, emotions, memories, and active guidance.
- Without `split_cache`, all keys arrive merged in one flat JSON object.
- Both shapes include `packet_tiers`. See [Packet tiers](#23-packet-tiers-what-must-be-respected--this-turn--optional). `must_respect` is mandatory even when the rest of the dynamic turn is trimmed. It is per-turn, so it lives in `dynamic_turn`, not in the cached prefix.

### 2.2 Realistic Compact Packet Example

```json
{
  "character_id": "mara",
  "identity_anchor": {
    "name": "Mara Finch",
    "call_name": "Mara",
    "character_id": "mara",
    "other_routes_you_know": [{"where_attention_goes": "Attention goes first to who else is real in the scene...", "what_stays_hard": "..."}],
    "how_you_tend_to_protect_yourself": "When something lands, you tend to brace and go still behind your own wall, letting it break against you rather than answering it.",
    "face_people_usually_meet": "People usually meet a cool politeness from you, correct and a little distant, whatever is happening underneath.",
    "voice": {
      "baseline": "Plain, grounded everyday speech; warm but direct.",
      "how_you_usually_speak": "Plain everyday speech.",
      "language_that_isnt_yours": ["clinical language", "systems and engineering jargon", "corporate operations speak"],
      "words_that_are_native_to_you": ["wiring", "gauge"],
      "forbidden_phrases": ["certainly"],
      "forbidden_openers": ["Of course."],
      "contractions": "Use natural everyday contractions.",
      "most_words_when_your_body_has_taken_the_lead": 30
    }
  },
  "voice_contract": {
    "identity_lock": "Speak strictly as the character in identity_anchor...",
    "what_gets_a_reply_rejected": "A reply gets rejected if machinery or psychological labels leak into it...",
    "how_you_usually_speak": "Plain everyday speech.",
    "language_that_isnt_yours": ["clinical language", "systems and engineering jargon", "corporate operations speak"],
    "words_that_are_native_to_you": ["gauge", "wiring"],
    "forbidden_phrases": ["certainly"],
    "forbidden_openers": ["Of course."],
    "contractions": "Use natural everyday contractions.",
    "most_words_when_your_body_has_taken_the_lead": 30
  },
  "event": {
    "id": "msg-42",
    "what_this_turn_is": "Someone has spoken to you, and this turn answers them.",
    "relationship_target": "Elena",
    "medium": "text",
    "text": "You look beat. Want tea?"
  },
  "at": "2026-12-10T19:30:00+00:00",
  "scene_time": {
    "elapsed_seconds": 600,
    "seconds_since_someone_last_spoke": 600
  },
  "body": {
    "activity": "awake",
    "stress": 22,
    "arousal": 28,
    "headache": 55,
    "social_comfort": 35,
    "where_you_feel_it": {
      "head": {"ache": 55},
      "whole body": {"social comfort": 35}
    },
    "body_readings": {
      "pulse_variation": 62,
      "circulation_in_hands_and_feet": 54,
      "muscle_tension": 31,
      "bracing_in_your_posture": 24,
      "where_your_voice_sits": 62,
      "how_far_your_voice_has_moved": 53,
      "effort_your_body_is_spending": 26
    },
    "how_your_thinking_sits": "Thinking has its usual room. You can weigh things, hold more than one pull at once, and choose at your own pace."
  },
  "emotions": {"interest": 35, "relief": 20},
  "current_cues": ["ache (head)", "social comfort (whole body)"],
  "leading_pull": "One pull is toward rest and regrouping.",
  "how_the_pulls_sit": "One pull is in front, and the others are still on the table.",
  "mask": {"face_people_usually_meet": "People usually meet a cool politeness from you...", "effort_it_is_taking": 18, "it_is_slipping": false},
  "relational_vectors": {
    "Elena": {
      "emotional_safety": 72,
      "attraction_physical": 0,
      "attraction_emotional": 40,
      "respect_competence": 68,
      "how_you_stand_with_each_other": "You meet this person as equals; neither of you has to win the room.",
      "where_this_bond_is_going": "This bond is steady just now, neither growing nor wearing away.",
      "resentment_friction": 10
    }
  },
  "maintenance_needs": {
    "hunger": 32,
    "fatigue": 48,
    "sleep_you_are_owed": 14,
    "activity": "awake"
  },
  "recent": [],
  "voice_guidance": {
    "how_your_voice_sits_right_now": "Plain, grounded everyday speech; warm but direct.",
    "how_your_voice_changes_for_this_person": {"Elena": "Drops pleasantries; blunt two-beat replies."},
    "keeping_it_your_voice": "Keep spoken dialogue in plain everyday speech...",
    "what_your_body_does_to_your_voice": "A headache makes long explanations costly; keep phrasing blunt or brief."
  },
  "reply_guidance": {
    "stance": "...",
    "disclosure": "...",
    "relationship": "..."
  },
  "expression_guidance": "...",
  "packet_tiers": {
    "must_respect": {
      "obey_even_under_context_pressure": true,
      "identity_lock": "You are Mara Finch. You are not an assistant, therapist, coach, or narrator.",
      "lines_you_must_not_cross": ["Never let machinery, field names, clinical labels, or system jargon into what you say..."],
      "fields": ["event", "body.how_your_thinking_sits", "character_id", "identity_anchor", "voice_contract"]
    },
    "this_turn": {
      "fields": ["how_the_pulls_sit", "mask", "current_cues", "leading_pull", "psychology", "competing_drives"],
      "most_relevant": {"what_this_is": "The memory that bears most on this moment.", "look_in": "recalled_memories", "index": 0},
      "how_things_stand_with_them": {"look_in": "relational_vectors", "person": "Elena"}
    },
    "optional": {
      "may_be_left_out": true,
      "fields": ["emotions", "reply_guidance", "expression_guidance", "voice_guidance", "body.body_readings"],
      "weak_memories": {"look_in": "recalled_memories", "indexes": [1, 2]}
    },
    "how_to_trim_if_room_runs_short": "Trim the parsed packet by removing whole fields or the exact field parts named here. Never cut the serialized JSON by character or token position..."
  }
}
```

### 2.3 Packet tiers (What must be respected / This turn / Optional)

The compact packet stays flat so existing hosts keep reading `body`, `event`, and `voice_guidance`. `packet_tiers` tells a host what it may drop when the context window is tight. **What must be respected must be obeyed even under context pressure.** Dropping it is not a valid way to shorten the prompt. The tiers are host instructions riding in a packet a model also reads, so they're written the same way as the rest of it: a host that trims by them reads the sentences, and a model that sees them doesn't meet a code for anything. The tiers are an index, not a second packet: they carry obligations that exist nowhere else, then name flat fields or exact parts of flat fields for everything the packet already says once. A reference such as `{"look_in": "recalled_memories", "index": 0}` or `{"look_in": "relational_vectors", "person": "Elena"}` is part of the contract, and the optional tier names the remaining memory indexes so dropping weak recall can't take the important memory with it.

| Tier | Drop under pressure? | What it carries |
|---|---|---|
| **Must-respect** (`must_respect`) | Never | The unique obligations: a short identity lock, `lines_you_must_not_cross` as whole instructions (never let machinery into speech, the age line in full when the person portrayed isn't an established adult, no calm concession and brief raw speech when her body has taken the lead). `must_respect.fields` then names the flat material that is equally mandatory: the event, `body.how_your_thinking_sits`, character ID, identity and voice material including the card's own lines, any `pressing_needs`, and `app_render`. Nothing named there is copied into the tier. |
| **This turn** (`this_turn`) | Only after the optional fields are already gone | References only, apart from down-weighted secondary-goal IDs when pressure has narrowed thinking. `this_turn.fields` names how the pulls sit, the mask, current cues, the leading pull on active turns, psychology, and competing drives. `most_relevant` points by field and, where needed, index to a surfaced `decision_residue`, the first recalled memory, or the previous turn. `how_things_stand_with_them` points to one person in `relational_vectors`. |
| **Optional** (`optional`) | Yes, first | The flat fields named in `optional.fields`: the full `emotions` set, `body.body_readings`, and guidance prose (`reply_guidance`, `goal_guidance`, `expression_guidance`, `voice_guidance`). `weak_memories` names only the recalled-memory indexes that aren't the most relevant one; when residue wins, every recalled index is weak. |

`how_to_trim_if_room_runs_short` says the order in whole sentences. Trim the parsed packet by removing whole fields or the exact field parts the tiers name, optional material first and this turn's detail only if room is still short. Never trim `packet_tiers.must_respect` itself or any field it names; when the packet is split, identity and voice fields named there live in `static_prefix`. Never cut serialized JSON by character or token position. A positional cut can lose an obligation and leave invalid JSON, and duplication wouldn't make it safe. If what must be respected still won't fit, use a larger context or defer the turn. The tiers sit right after the event so a host meets the instruction before the load it governs, but that ordering isn't a license to slice.

`decision_residue` is written by `resolve` from the decision that was just accepted. The host does not have to return a perfect `remember` for the next turns to see what was chosen, why that option was available, and the immediate consequence. Telemetry filed beside the residue in the table doesn't ride back into a later packet; what she chose, her reasons, and the consequence are hers and stay. Residue is omitted once it is no longer relevant to the current event, interlocutor, or a fresh continuation of her own time, and rows older than 36 hours are deleted.

### 2.4 Critical Rule: At-Rest Omission in `body` and `emotions`

In `body`, **`activity` is always present**, and every other field is **omitted when at its resting baseline**:
- Resting value is `0`, `false`, `null`, `"none"`, or `{}` for almost all fields.
- **`body_temperature` rests at `50`** (thermal neutral), so `body_temperature` is omitted when it equals `50`.
- **`emotions`** contains only non-zero concurrent emotions (`1–100`).
- **Absent key = normal/at rest.** Never assume an omitted key is an error or invent a sensation for it.

### 2.5 Field Reference (Compact Packet)

#### Identity, Voice & Drift
| Key | Location | Meaning |
|---|---|---|
| `character_id` | `static_prefix` | Stable character route ID; echo back in multi-character decisions. |
| `identity_anchor` | `static_prefix` | Core card identity (`name`, `call_name`, `voice`, `what_pressure_finds_in_you`, `what_steadies_you`, `how_you_tend_to_protect_yourself`, `face_people_usually_meet`, `pleasure_sources`, `physical_pleasure_sources`, `cultural_bias`, `depth_of_knowledge`, `history_anchors`, optional `intimacy_boundaries`, adult-gated `sexual_pleasure_sources`). Culture and history are identity facts and ship in the anchor so no turn has to recall them by cue. Card configuration doesn't ship as configuration: `active_focus` is already carried by the turn's `psychology`, latent anchors arrive as `other_routes_you_know`, and a defense or facade code arrives as the behavior it means. Authored prose ships as written, including Realm language a person genuinely learned in her life. |
| `voice_contract` | `static_prefix` | Static, KV-cache-safe voice lock, with the card's codes said as the instructions they mean: `how_you_usually_speak`, `language_that_isnt_yours`, `words_that_are_native_to_you`, `forbidden_phrases`, `forbidden_openers`, `contractions`, `usual_length_of_a_turn_in_words`, `most_words_when_your_body_has_taken_the_lead`, `things_you_never_say`, and `what_gets_a_reply_rejected`. |
| `dialect` | `static_prefix` | Optional persistent character-chosen dialect preference (omitted when `null`). |
| `voice_guidance` | `dynamic_turn` | How her voice sits this turn, with no mode named for it: `how_your_voice_sits_right_now` (including her card's own words for how she protects herself, and any limit pressure sets on length or concession), `how_your_voice_changes_for_this_person`, `keeping_it_your_voice`, `what_your_body_does_to_your_voice`, and `habits_to_watch` when drift tripped. The mode only ever offered a small model a diagnosis to say out loud; the cue beside it already carried the substance. |
| `voice_drift` | `dynamic_turn` | Present **only** when recent replies show drift, as a list of notes: each one says `what_to_watch` and carries its evidence. The flag names were the machinery's filing system for its own checks. |
| `recent_action_pattern` / `recent_reply_pattern` | `dynamic_turn` | Present **only** when consecutive repeated actions, repeated openers, or user-echoing are detected. |

#### Event, Time & Context
| Key | Meaning |
|---|---|
| `event` | Current trigger: `id` (required in decision), `what_this_turn_is` (the turn's kind said plainly — see the exact sentences below), `text` / `context`, optional `relationship_target`, `medium` (`text` \| `voice`), `topic`, `activity_that_came_due`, `request_id`, `who_is_in_the_scene`, `how_they_answered_you`. Host-defined scene fields pass through untouched. The depiction ceiling isn't here; it arrives as an instruction in `app_render`. |
| `at` | ISO-8601 UTC timestamp for this tick. |
| `scene_time` | `elapsed_seconds` and `elapsed` since the last tick, `how_long_it_felt`, `how_time_is_moving_for_you`; optional `seconds_since_someone_last_spoke` and `last_time_with_this_person`. |
| `recent` | Active 2-hour event window. Older entries cap text fields at 120 chars; latest at 320 chars. Her words stay whole; the bookkeeping doesn't ship. A past turn says `what_that_turn_was`, `what_you_chose`, `why_you_chose_it`, and `how_it_came_out` instead of carrying a kind, a ledger status, and a delivery code. |
| `recalled_memories` | Cue-matched durable memories and relevant recollections. Each one says `how_it_comes_back` — in detail, as a fragment, as an approximate recollection, or as something dreamed — and `what_survived` when only the key point did. Within the last 14 scene days, equally relevant recollections for the same participant take priority. Private until the character chooses to disclose. |
| `activity` | Currently underway or due timed activity (`id`, `kind`, `your_body_during_it`, `where_it_stands`, `started_at`, `due_at`, `duration_seconds`, `data`). The ID and kind stay, because completing or extending it means naming them. |
| `dream_opportunity` / `waking_dream` | Present during sustained sleep (`dream_opportunity`) or immediately on waking (`waking_dream`). |

#### Body, Affect, Needs & Arbitration
| Key / Subkey | Scale / Enum | How to Interpret |
|---|---|---|
| `body.activity` | `awake` \| `resting` \| `sleeping` | Current physical activity state. Plain English, so it stays as it is. If `sleeping`, deliberate speech/gaze requires waking, and `where_you_are_in_sleep` says whether she is in the dreaming part of sleep or the quieter part. |
| `body.how_your_thinking_sits` | one sentence | The circuit and the pressure band together, said the way they feel from inside. Thinking has its usual room; or pressure has narrowed it without taking the choice away (less fits at once, stronger pressures weigh more, and she still chooses how to respond); or her body has taken the lead and deliberation isn't available right now. They were two labels for one lived fact, and the second only repeated the first in coarser words. |
| `body.what_your_body_did_on_its_own` | present only when it happened | A reflex already happening this tick: it froze, so words may come late or not at all; or it braced, and her shoulders took the impact before she decided anything. |
| `body.stress`, `body.arousal` | `0–100` | Stress measures load. At `stress >= 40`, thinking can narrow while she continues to choose how to respond. Arousal measures general activation and can rise with interest, exertion, or threat. The acute response is governed by stress, threat, and an autonomic surge. |
| `body.body_readings` | `0–100` each | The same measurements, named plainly: `pulse_variation`, `circulation_in_hands_and_feet`, `muscle_tension`, `bracing_in_your_posture`, `where_your_voice_sits`, **`how_far_your_voice_has_moved` (`50` = resting; `<42` flat/dropped; `>=58` tight/clipped)**, `effort_your_body_is_spending`. Numbers her body measured aren't labels, so no value changed. |
| `body.where_you_feel_it` | `{site: {sensation: 0–100}}` | Localized felt sensations, with sites in the words a person uses for her own body (`head`, `back`, `left hand`, `neck`, `skin`, `whole body`). |
| `body.body_temperature` | `0–100` (**`50` = neutral**) | `<= 30` chilled; `>= 70` flushed/overheated. Omitted at `50`. |
| `body.physical_pleasure`, `social_comfort`, `playful_stimulation`, `visceral_comfort` | `0–100` | Bodily comfort modalities (general pleasure, being held/reassured, tickling/play, warm food/drink). `physical_pleasure` also carries the bodily component of sexual activity, but these channels **never feed sexual arousal**. |
| `body.physical_pain`, `musculoskeletal_soreness`, `ocular_fatigue`, `headache`, `exertion` | `0–100` | **Physical strain/load, NOT emotional mood.** Affects focus, pacing, and patience. |
| `body.*_exposure` / `*_discomfort` | `0–100` | Environmental load (`cold`, `heat`, `noise`, `bright_light`). |
| `body.sexual_arousal`, `sexual_pleasure`, `lingering_arousal`, `orgasm`, `orgasm_recovery` | `0–100` / `bool` | Confirmed adults (`canon_adult: true`, `age >= 18`) only. Private bodily response; never implies intent or consent. |
| `emotions` | `{name: 1–100}` | Concurrent felt emotions (mixed feelings are normal, e.g. `{"grief": 55, "pleasure": 25}`). |
| `current_cues` | `string[]` (0–2 items) | Up to 2 most salient bodily sensations this tick. Quiet turns may be `[]`. |
| `maintenance_needs` / `pressing_needs` | `hunger`, `fatigue`, `sleep` | Felt pressures, **not commands**. Each pressing need carries `level`, `what_it_feels_like`, and `how_pressing` when her body is insisting. The name stays because a deferral has to name it, and `sleep` is the name resolve already accepts. When `pressing_needs` is non-empty in her own time, either address it or return `need_deferral`. |
| `body_echo` | list (≤ 3) | Last few self-reported sensations as `what_you_felt`, with `how_strong` (`faint` \| `present` \| `strong`) and `seconds_ago`. |
| `leading_pull`, `competing_drives`, `how_the_pulls_sit`, `mask`, `initiative`, `urge_plain` | strings / list / object | Pulls in plain words, never machinery identifiers. `leading_pull` is the strongest pressure on an active turn and is absent in quiet, where `how_the_pulls_sit` says nothing is pulling hard enough to claim the moment. The same field says whether one pull is simply in front, pressure has made the others weigh less (secondary pulls then carry `how_much_it_weighs_now` 0.35), her body moved before anything could be weighed, or a sudden urge has moved in front of what she had worked out. A host-supplied urge arrives as `urge_plain`. The mask carries `face_people_usually_meet`, `effort_it_is_taking`, `it_is_slipping`, and `where_it_shows` when her body is showing through it. Impulse, drive, shape, arbitration, and facade identifiers stay in the stored snapshot, where arbitration and residue depend on them. |
| `psychology` | plain sentences | The pressures of this turn, with no Realm, mode, bias state, or identifier anywhere in the structure. A person doesn't know the Gate she stands before or that she carries a Remnant, so the packet doesn't hand the model a classification and then ask a note to talk it out of using one. Fields name what they hold: `where_attention_goes_first`, `what_stays_hard`, `what_wasnt_selected`, `pull_in_front` and `pull_the_other_way`, `how_it_can_look`, `things_that_might_show`, `relief_that_leaves_things_as_they_are` beside `relief_of_the_other_kind`, `ways_this_pressure_can_come_out` (whole, unranked, none claimed), `what_is_answering` (her card's own wound or gift name, absent when the card names neither, because code doesn't invent a name for what she carries), `how_you_protect_yourself_right_now` when something has actually landed, and `also_stirred` when a hit elsewhere colors attention. Quiet carries `pressure: low`, `this_quiet` in quiet's own words, and `if_something_starts`; it claims no pull, no answering side, and no defense, since there's nothing to defend against. Realm, mode, and bias state live in the stored snapshot (`tick.psychosomatic_snapshot.psychology`, `subconscious_bias.bias_state`), where arbitration, telemetry, and operator tooling depend on them. |
| `relational_vectors` / `relationship_state` | object | Current speaker's recorded bond scores (`emotional_safety`, `respect_competence`, `resentment_friction`, etc.), with the stance and the direction as sentences: `how_you_stand_with_each_other` and `where_this_bond_is_going`. Relationship state carries `where_it_started`, `where_it_is_now`, and `what_you_know_about_this_bond`; the drift rate is machinery and doesn't ship. |
| `reply_guidance`, `goal_guidance`, `expression_guidance`, `app_render` | strings / object | Turn-specific reminders, and the depiction ceiling as `how_far_depiction_may_go`: a whole instruction rather than a code, because this is the one place where vagueness would cost more than length. |

### 2.6 Where the identifiers went

The model packet carries no classification of her. Nothing was deleted to get there: lived information became plain sentences, pure machinery stayed home, and every identifier still exists where the runtime depends on it. A host that parsed one of these from the compact packet should read the place named here instead, and shouldn't inject it back into a model's context.

| Was in the packet | Read it from |
|---|---|
| `cognitive_regime`, `pressure_band`, `involuntary_response`, `sleep_stage`, `somatic_telemetry`, `somatic_map`, `defense_posture`, `social_facade`/`facade_type`, `status_dynamic`, `relational_momentum`, `arbitration_status`, `band_weight`, Realm/mode/bias state, answering side | `tick.psychosomatic_snapshot` in the stored request (`autonomic_state`, `subconscious_bias`, `social_mask`, `relational_vectors`, `priority_arbitration`, `psychology`) |
| `event.kind`, `event.trigger`, `event.depiction`, `activity_due`, `scene_characters`, stimulus `conversation` codes, `caller_or_target` | `event` in the stored request |
| `active_mode`, register/banned-register/contraction codes, `voice_drift` flag names, recent-pattern flags | `voice_guidance`, `voice_contract`, `voice_drift`, and `recent_*_pattern` in the stored request |
| `hard_bans` codes, tier names, `drop_order`, `constraints`, `most_relevant.source` | The card for its own lines, `golem_meta.triggered_rules` for the age gate, and the snapshot's circuit for concession and brevity. The tiers themselves are the packet's own trimming instruction, so the sentences are the contract now. |
| Behavior discipline, parent/capability/source of a discovered possibility, `previous_judgment`, delivery and ledger status | `behavior_context` in the stored request, and the behavior ledger |
| Goal/motivation `status`, memory `kind`, residue telemetry, activity revision, reading `chunk`, relationship drift, dream stage | Their tables, and the stored request |

`decision_context` is the single projection that builds a model packet, and `prompt_cache_split` builds from it. Raw operator surfaces stay raw on purpose: `golem loop pending` and loop status return the stored request exactly as it was filed, identifiers included, because an operator debugging a turn needs the machinery. Don't feed those to a model.

Two things still look like identifiers in the packet and belong there. The output contract keeps its names — event, activity, behavior branch, contact, goal, book, and request IDs, `activity.kind`, pressing-need names, and the decision field names in guidance — because a decision has to name what it's answering. Numbers her body measured keep their values, and plain English stays plain English (`activity: awake`, `pressure: low`, `faint`/`present`/`strong`). Her authored prose ships exactly as written.

Hosts that branch on the turn type from the packet can match these two sentences exactly, though reading `event.kind` from the stored request is the better habit:

- Her own time: `"This is your own time. Nobody new has arrived, and the moment is yours to spend or leave quiet."`
- An Autonomous Actions timer in her own time: `"This is your own time, and a moment has come to decide whether you want to do anything with it. Doing nothing is a real choice."`

---

## 3. Standalone Golem Tick Output (`scripts/run.py golem`)

When running Golem directly without the SQLite loop, stdout returns one JSON object:

```json
{
  "psychosomatic_snapshot": {
    "character_id": "mara",
    "autonomic_state": { "...": "validates against Framework/Schemas/psychosomatic_state.json" },
    "affective_state": { "primary_emotion": "...", "secondary_emotion": "...", "emotional_intensity": 25, "emotions": {}, "impulse": "..." },
    "subconscious_bias": { "active_wound": "...", "active_gift": "...", "bias_state": "DORMANT", "subconscious_visceral_truth": "...", "conscious_rationalization": "...", "defense_posture": "none" },
    "social_mask": { "facade_type": "cool_politeness", "mask_strain": 10, "mask_fracture": false },
    "relational_vectors": {},
    "priority_arbitration": { "winning_drive": "...", "salience_score": 50, "arbitration_status": "arbitrated", "internal_friction": 10, "competing_drives": [] },
    "output_vector": { "feels": "Deterministic somatic summary across 2+ zones." }
  },
  "golem_meta": {
    "triggered_rules": ["DUAL_CIRCUIT_DELIBERATIVE"],
    "stimulus_warnings": [],
    "emitted_cues": [],
    "pressure_tier": "Low",
    "time_pressure": "normal",
    "response_time_ms": 0,
    "elapsed_ms": 0,
    "commit_eligible": false
  },
  "next_history": { "...": "Pass back verbatim as history on the next standalone tick" }
}
```

Optional top-level keys included only when non-empty: `current_goals`, `recalled_memories`, `conversation_intent`.
Note: `psychosomatic_snapshot.autonomic_state.primary_somatic_zones` always contains at least 2 zones (`minItems: 2`), and `golem_meta.stimulus_warnings` lists any malformed/ignored stimulus inputs.

---

## 4. Decision JSON Contract (What the LLM/SLM Must Return)

### 4.1 Minimal Valid Decision

```json
{
  "id": "msg-42",
  "character_id": "mara",
  "reply": "Yeah. Put the kettle on.",
  "body_check": {
    "ate": false,
    "slept": false,
    "sensation": "none",
    "peaked": false
  }
}
```

- `character_id` is **required** whenever the request includes `character_id` (all multi-character profiles).
- `reply` is **optional** in her own time and on `plan` turns (omit it when acting privately).
- Include `body_check` with exact keys `{"ate": bool, "slept": bool, "sensation": "none"|"felt", "peaked": bool}`. `peaked` is true exactly when the turn's body state records a peak (`body.orgasm`); it is rejected in both directions when it contradicts the record. A completed scheduled meal or sleep turn with no newly reported bodily effects can omit the object. Golem derives it from the recorded transition.

### 4.2 Full Optional Decision Fields

| Field | Type | Rules & Notes |
|---|---|---|
| `id` | `string` (required) | Must exactly match `event.id`. |
| `character_id` | `string` | Required when `request.character_id` is present. |
| `body_check` | `object` | Exact keys `ate` (bool), `slept` (bool), `sensation` (`"none"` \| `"felt"`). Required except when Golem derives it from a completed scheduled meal or sleep with no new bodily report. Explicit assertions still need to match the recorded event. |
| `focus` | `string` \| `null` | One ID from `attention.available`, or `activity:<id>` for the activity started or resumed in this decision. Omit to keep focus. Use `null` to release it. This choice is private. |
| `reply` | `string` | Use separate marked opening lines for observable action, visible emotion, and a bodily tell. Include only what the listener could perceive. Put any spoken words on their own lines afterward. See [live reply formatting](formatting_rules.md#live-reply-formatting). |
| `presentation` | `object` | Preferred model output for character presentation: `{"does": "observable action", "emotion": "visible emotion", "tell": "observable bodily detail", "says": "spoken words"}`. Each field is optional text. The deterministic runtime renders any supplied opening fields on separate marked lines and `says` as speech, preserving line breaks. Keep private feelings in other structured decision fields; omit `says` for silence. Do not also return legacy `reply`. `feels` is a legacy alias for `emotion`: runtimes that still accept it convert it on the way in (Python reads `feels` until its `emotion` parity port lands). |
| `action` / `outcome` | `string` | Private/bookkeeping action taken and observed result (especially in her own time and on `plan` turns or unobserved background work). |
| `experience.stimulus.senses` | `object` | Physical observations by modality. Each observation has an integer `intensity` from 0 to 100, an optional `quality`, an optional `sustained` boolean, and optional specific `cues` for recall. A taste observation can include `aroma` with its own intensity, smell quality, and cues for the same food or drink. Incoming events can supply observations under `stimulus.senses`. Sensations and associated memories surface through the existing `current_cues` and `recalled_memories` fields. [Sensory inputs](../scripts/README.md#five-sense-perception) |
| `experience.stimulus.memory_cues` | `array` | Deliberate private recall. Supply short phrases for a tune, image, event, or other detail the character is trying to remember. The next prepared turn searches once. Golem reserves current bodily cues for physical observations. |
| `experience` | `object` | Post-turn feedback: `stimulus` (put `food_intake`, `exertion`, `physical_pain`, `emotional_distress`, `physical_pleasure`, `social_comfort`, `playful_stimulation`, `visceral_comfort`, `sexual_pleasure`, `tactile_contact` (int `0..100`), `thermal_contact` (signed int `-100..100`), `musculoskeletal_soreness`, `ocular_fatigue`, `headache`, `somatic_map` (dict), `emotions` (dict) here — **never at top level**). `food_intake` subtracts point-for-point from hunger (1:1); a full meal roughly equals the current hunger level, a snack is about 10-25 points, `appraisal` (`interest`, `attraction`, `disgust`, `unease`, `uncertainty`, `anticipation`, `loss`, `frustration`, `delight`, `relief`), `benefit` / `cost`, `relationship_change`. |
| `activity` | Currently underway or due timed activity (`id`, `kind`, `your_body_during_it`, `where_it_stands`, `started_at`, `due_at`, `duration_seconds`, `data`). The ID and kind stay, because completing or extending it means naming them. |
| `need_deferral` | `object` or `list` | Required in her own time if any `pressing_needs` item is not addressed: `{"need": "hunger"\|"fatigue"\|"sleep_debt", "reason": "Finishing the wiring first."}`. |
| `remember` | `object` or `list` | Promote durable memory: `{"summary": "...", "cues": ["keyword"], "kind": "detailed"\|"footnote"\|"dream", "reason": "..."}`. |
| `plans` | `list[object]` | Future scheduled events: `[{"id": "plan-1", "at": "ISO-8601", "context": "...", "topic": "..."}]`. |
| `goal_events` / `motivation_events` | `list[object]` | Record goal/motivation status changes grounded in experience. |
| `dialect` | `string` \| `null` | Adopt/revise lasting dialect (`null` clears). Rejected if it contradicts a `plain`/`colloquial` card register. |
| `dream` | `object` | During `dream_opportunity`: `{"scene": "...", "mood": {...}}`. |
| `learning` / `notebook` | `object` | Record topic observations (`{"topic": "...", "observation": "..."}`) or notebook page updates. |

Golem adds sensory `provenance` to private diagnostics and carried history. The model supplies an observation and the runtime stamps its source, event ID, and scene timestamp when available. [Provenance schema](Schemas/sensory_provenance.json)

The host should request `presentation` instead of asking a model to format a reply. This keeps the model's choices for action, visible feeling, bodily detail, and speech distinct, while deterministic code applies the common reply layout. The legacy `reply` field remains accepted for existing integrations.

Use `senses.touch.region` for the site and `senses.touch.contact` for `person`, `object`, or `unspecified`. Golem maps contact only to that site. It can derive a modest calming response for gentle contact from a trusted person under low threat using the existing relationship context. The character can still report separately felt pleasure or social comfort. The legacy `tactile_contact` scalar describes unlocalized contact.

### 4.3 Hard Rejections at `resolve()` (Retry Contract)

If a decision violates any hard check, `resolve` raises `ValueError` (CLI exits non-zero, error on `stderr`), **the event remains `pending`, and the clock does not advance**. The host can feed the exact error string back to the model for a revised draft:

| Failure / Rule ID | Trigger | How to Fix on Retry |
|---|---|---|
| Missing / bad `body_check` | Missing object, wrong types, extra keys, or a value that contradicts `food_intake` / `sleeping` / `experience.stimulus` / the recorded peak | Still a hard rejection. Match `body_check` to what is actually recorded in the same JSON. An omitted or unusable stimulus channel is not this failure; see the incomplete-stimulus row. |
| Misplaced stimulus fields | Putting `food_intake`, `headache`, `social_comfort`, etc. at top level | Move them under `experience.stimulus.<field>`. |
| `off_page_matrix` | Framework terms, psychological labels (`coping mechanism`, `healing journey`), or Golem telemetry words (`somatic`, `cortisol`, `ocular fatigue`, `autonomic`) in `reply` | Translate into lived plain speech (e.g. *"my eyes burn"*). |
| `technical_dialect_bleed` | Clinical/systems/ops jargon (`telemetry`, `calibrate`, `bandwidth`, `protocol`, `nervous system`, `reconcile`, or ≥2 clustered borderline terms, or `Status: ...` headers) on a `plain`/`colloquial` card, or clinical drift at `stress >= 40` | Rewrite in short, concrete everyday words (check `voice_contract.allowed_terms`). |
| `formatting_leak` | `[jaw tightens]`, standalone `Beat.`, or markdown headings/code/bullet lists in spoken chat | Use natural prose sentences and optional `*stage*` beats only. |
| `stage_placement` | More than three marked lines, multiple marked beats on one line, or a marked beat after speech begins | Put each optional marked beat on its own opening line, followed by dialogue on a separate line. |
| `unmarked_narration` | A recognizable unquoted third-person action or sensation line appears among spoken lines | Move visible narration to a marked opening line. Keep private actions in the ledger. |
| `dialogue_banned_marker` | `"I understand how you feel"`, `"said gently"`, `"whispered"`, or AI/therapy phrasing (`"as an AI"`, `"that's completely valid"`) | Answer directly in the character's voice or concrete physical action. |
| `reactive_anti_concession` | Calm concession (`"you're right"`, `"fair enough"`, `"I concede"`) during the acute reactive response | Output raw reflex, refusal, pushback, or silence. |
| `reactive_speech_overflow` | Long/multi-paragraph speech while `cognitive_regime == "reactive"` or `involuntary_response == "freeze"` | Cut to a sharp, clipped line under `max_words_reactive` (default 120 words). |
| Incomplete `experience.stimulus` | Stimulus object omitted while body channels are active, or a channel value is present but unusable (`null`, a string, an out-of-range number) | Non-fatal. `resolve` holds the prior level (no change) and returns `body_feedback_warnings`. A well-typed partial stimulus is an intentional observation and still uses the normal half-life for channels it omits. |
| `voice_forbidden_opener` / `voice_forbidden_phrase` / `voice_contractions` | Violating the card's `forbidden_openers`, `forbidden_phrases`, or its contractions rule | Rewrite without the banned opener/phrase/contraction. |
| `copied_card_field` | Copying 8+ consecutive words verbatim from the character card | Express the beat in the character's own words. |
| Unmet `pressing_needs` | Her own time ignores a pressing need without `need_deferral` | Address the need or add `need_deferral` with a plain reason. |

---

## 5. SLM Playbook (3B–14B / Local / Tight-Context Models)

Small Language Models struggle most with (1) large JSON context dilution, (2) echoing technical field names from `body`, and (3) forgetting `body_check` or valid JSON syntax. Use this workflow:

### 5.1 Split & Prioritize the Context
1. Always request **`split_cache=True`** (`--split-cache`). Put `static_prefix` into the system prompt so it stays cached across turns.
2. Read `dynamic_turn.packet_tiers` before the flat fields. **`must_respect` is obligatory even under context pressure.** If the window is small (≤ 4K–8K tokens), follow `how_to_trim_if_room_runs_short`:
   1. Leave out the `optional` fields and the exact weak-memory indexes first. Don't drop all of `recalled_memories` when `this_turn.most_relevant` points into it.
   2. Trim the fields and field parts named in `this_turn` only when the window still does not fit. Keep them whenever you can: how the pulls sit, mask, cues, leading pull and psychology, competing drives, the one relevant memory or residue, and the current interlocutor.
   3. Never drop `must_respect` or any field it names, including the event, how her thinking sits, static identity and voice, pressing needs and depiction limits. Never slice serialized JSON by position; if the mandatory material won't fit, use a larger context or defer the turn.
3. `body.how_your_thinking_sits` may say pressure has narrowed thinking. Let the stronger pressures carry more weight as you decide how to respond.

### 5.2 Number-to-Plain-Speech Cheat Sheet (Give This to Your SLM)
- **0 / omitted** → nothing unusual; do not mention it.
- **1–19 (faint)** → quiet background; leave unspoken unless relevant.
- **20–39 (present)** → subtle tint on posture, tone, or patience.
- **40–69 (strong)** → noticeable physical load or feeling; shapes pacing and choices. Stress at this level can narrow thinking and make secondary goals weigh less. The character still chooses what to say and show.
- **70–100 (acute)** → dominates attention. When `body.how_your_thinking_sits` says her body has taken the lead, keep speech short, blunt, and non-conceding. The runtime signals this when stress reaches its adjusted threshold, an acute threat or surge arrives, or a split-second stress tip fires.
- **`body_temperature`** → `50` is neutral; `<= 30` feels cold/shivering; `>= 70` feels hot/flushed.
- **`body.body_readings.how_far_your_voice_has_moved`** → `50` is normal voice; `< 42` is flat/low; `>= 58` is tight/clipped.
- **`headache` / `ocular_fatigue` / `musculoskeletal_soreness`** → physical ache/strain, **not** sadness or anger.
- **`social_comfort` / `playful_stimulation` / `visceral_comfort`** → warm non-sexual ease, **not** sexual arousal.

### 5.3 Minimal SLM System Prompt Template

```text
You are the character in static_prefix.identity_anchor. You are NOT an AI assistant.
Return ONE valid JSON object only — no markdown fences, no commentary.

Rules:
1. Always include: "id" (from dynamic_turn.event.id), "character_id" (if present), and
   "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false}. Set "peaked": true exactly when dynamic_turn body state records orgasm this turn.
2. Only set body_check.sensation to "felt" if you also include a body field inside
   experience.stimulus. Never place body fields at the top level.
3. Read dynamic_turn.voice_guidance first. It says how your voice sits right now, how it
   changes for this person, what your body does to it, and any habits to watch.
4. Use optional presentation fields does, emotion, tell, and says for action, visible emotion, bodily detail, and dialogue. Include only what the listener would notice. Let cadence come through in the spoken words.
5. Translate numbers in body/emotions into lived plain speech. NEVER print JSON field names,
   clinical/therapy terms, systems/corporate jargon, bullet lists, or [bracketed tells].
6. If body.how_your_thinking_sits says your body has taken the lead, keep the reply brief
   and never calmly concede. During deliberation, speak and act in the character's own way.
7. Obey packet_tiers.must_respect even if you leave out optional fields to fit the window.
8. In your own time, when pressing_needs is present, either address the need or include need_deferral.
```

### 5.4 Host Retry Loop Pattern (LLM & SLM)
```text
1. Call prepare(split_cache=True) -> {prefix_hash, static_prefix, dynamic_turn}
2. Call model with JSON mode / grammar constraint -> candidate_decision
3. Call resolve(candidate_decision)
4. If resolve raises ValueError(err):
   - Event is still pending; clock did not move.
   - Re-prompt model once or twice with: "Your JSON was rejected: <err>. Fix only what failed and return valid JSON."
```
