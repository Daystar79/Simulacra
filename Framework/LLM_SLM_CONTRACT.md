# Simulacra & Golem Output Contract Guide (LLM & SLM)

**Purpose:** Tell any general **LLM** or **Small Language Model (SLM)** host exactly what JSON Simulacra/Golem emits, how to read every field without leaking technical vocabulary, and what JSON the model must return to resolve a turn.

What this contract shares with manuscript drafting, and where live hosts are stricter or looser, is [Drafting vs live host](Drafting_vs_Live_Host.md).

For a general-purpose host's agent instructions, copy the [host AGENTS.md example](../Examples/HOST_AGENTS.md). It covers age verification, jurisdiction, and conservative defaults. The host verifies the receiving audience and selects a ceiling before preparing a turn. Golem checks the portrayed cast and can lower that ceiling.

Configured autonomous hosts receive `behavior_context` and can return the optional `behavior` decision. See the [endogenous behavior contract](Endogenous_Behavior.md) for scheduling, host delivery, and private state.

- **Golem** is deterministic Python physiology + time + loop state. It emits JSON on `stdout` (errors on `stderr`, non-zero exit).
- **The LLM/SLM** is the cognitive decider and renderer. It reads Golem's packet, decides what the character thinks, says, or does, and returns a decision JSON object.
- **Core rule:** Everything inside the packet is **off-page state**. Never repeat field names, scales, or clinical labels in spoken dialogue.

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
- Both shapes include `packet_tiers`. See [Packet tiers](#23-packet-tiers-must-respect--situational--advisory). `must_respect` is mandatory even when the rest of the dynamic turn is trimmed. It is per-turn, so it lives in `dynamic_turn`, not in the cached prefix.

### 2.2 Realistic Compact Packet Example

```json
{
  "character_id": "mara",
  "identity_anchor": {
    "name": "Mara Finch",
    "call_name": "Mara",
    "character_id": "mara",
    "other_routes_you_know": [{"where_attention_goes": "Attention goes first to who else is real in the scene...", "what_stays_hard": "..."}],
    "defense_posture": "brace_stonewall",
    "social_facade": "cool_politeness",
    "voice": {
      "baseline": "Plain, grounded everyday speech; warm but direct.",
      "register": "plain",
      "banned_registers": ["clinical", "systems_tech", "corporate_ops"],
      "allowed_terms": ["wiring", "gauge"],
      "forbidden_phrases": ["certainly"],
      "forbidden_openers": ["Of course."],
      "contractions": "prefer",
      "max_words_reactive": 30
    }
  },
  "voice_contract": {
    "identity_lock": "Speak strictly as the character in identity_anchor...",
    "rules_enforced_at_resolve": "Resolve rejects off-page/Golem terminology leaks...",
    "register": "plain",
    "banned_registers": ["clinical", "systems_tech", "corporate_ops"],
    "allowed_terms": ["gauge", "wiring"],
    "forbidden_phrases": ["certainly"],
    "forbidden_openers": ["Of course."],
    "contractions": "prefer",
    "max_words_reactive": 30
  },
  "event": {
    "id": "msg-42",
    "kind": "incoming",
    "relationship_target": "Elena",
    "medium": "text",
    "text": "You look beat. Want tea?"
  },
  "at": "2026-12-10T19:30:00+00:00",
  "scene_time": {
    "elapsed_seconds": 600,
    "seconds_since_last_incoming": 600
  },
  "body": {
    "activity": "awake",
    "cognitive_regime": "deliberative",
    "stress": 22,
    "arousal": 28,
    "headache": 55,
    "social_comfort": 35,
    "somatic_map": {
      "head": {"ache": 55},
      "whole_body": {"social comfort": 35}
    },
    "somatic_telemetry": {
      "hrv": 62,
      "peripheral_perfusion": 54,
      "muscle_tension": 31,
      "postural_bracing": 24,
      "vocal_register": 62,
      "register_shift": 53,
      "energy_expenditure": 26
    }
  },
  "emotions": {"interest": 35, "relief": 20},
  "current_cues": ["head: ache (55)", "whole_body: social comfort (35)"],
  "leading_pull": "One pull is toward rest and regrouping.",
  "arbitration_status": "arbitrated",
  "mask": {"facade_type": "cool_politeness", "mask_strain": 18, "mask_fracture": false},
  "relational_vectors": {
    "Elena": {
      "emotional_safety": 72,
      "attraction_physical": 0,
      "attraction_emotional": 40,
      "respect_competence": 68,
      "status_dynamic": "equals",
      "resentment_friction": 10
    }
  },
  "maintenance_needs": {
    "hunger": 32,
    "fatigue": 48,
    "sleep_debt": 14,
    "activity": "awake",
    "suggested_evaluation": false
  },
  "recent": [],
  "voice_guidance": {
    "active_mode": "baseline",
    "stance_cue": "Plain, grounded everyday speech; warm but direct.",
    "target_shift": {"Elena": "Drops pleasantries; blunt two-beat replies."},
    "register_rule": "Keep spoken dialogue in plain everyday speech...",
    "somatic_speech_cue": "Headache load makes long explanations costly; keep phrasing blunt or brief."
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
      "hard_bans": ["no_system_jargon"],
      "cognitive_regime": "deliberative"
    },
    "situational": {
      "arbitration_status": "arbitrated",
      "fields": ["leading_pull", "psychology", "competing_drives"],
      "mask": {"facade_type": "cool_politeness", "mask_strain": 18, "mask_fracture": false},
      "somatic_cues": ["head: ache (55)"],
      "relational_stance": {"target": "Elena", "vector": {"emotional_safety": 72}}
    },
    "advisory": {
      "may_drop": true,
      "fields": ["emotions", "reply_guidance", "expression_guidance", "voice_guidance", "body.somatic_telemetry"]
    },
    "drop_order": ["advisory", "situational"],
    "instruction": "Must-respect is mandatory even under context pressure. Keep situational, including the flat fields it names, when you can. Advisory fields may be dropped."
  }
}
```

### 2.3 Packet tiers (Must-respect / Situational / Advisory)

The compact packet stays flat so existing hosts keep reading `body`, `event`, and `voice_guidance`. `packet_tiers` tells a host what it may drop when the context window is tight. **Must-respect must be obeyed even under context pressure.** Dropping it is not a valid way to shorten the prompt.

| Tier | Drop under pressure? | What it carries |
|---|---|---|
| **Must-respect** | Never | Short identity lock. Hard bans that are actually binding this turn: `no_system_jargon` (always), the card's own `hard_bans` when the card defines them, `age_gate` when `ADULT_GATE:RESTRICTED` fired, `concession_blocked` when stress or arousal is at least 40 or the regime is reactive or constrained, and `reactive_brevity` only in the full reactive bypass. The current cognitive regime. Any active `pressing_needs`. |
| **Situational** | Only after advisory is already gone | The flat fields named in `situational.fields` (`leading_pull` on active turns, `psychology`, and plain-language `competing_drives`, shipped once rather than copied into the tier), mask state, one or two somatic cues, the single most relevant memory or prior decision (a surfaced `decision_residue` wins when it still matches this event), and relational stance toward the current interlocutor. In the constrained band, also the speech limits and down-weighted secondary goals. |
| **Advisory** | Yes | The flat fields named in `advisory.fields`: the full `emotions` set, `body.somatic_telemetry`, guidance prose (`reply_guidance`, `goal_guidance`, `expression_guidance`, `voice_guidance`), and `recalled_memories`. Weakly matched memories are repeated as short `weak_memories` so a host that keeps only the tiers still knows they were the low-priority ones. |

`drop_order` is `["advisory", "situational"]`. Do not drop `must_respect`. The identity anchor and voice contract in `static_prefix` are the stable copy of the identity lock; the tier repeats a short form so it survives a truncated dynamic turn.

`decision_residue` is written by `resolve` from the decision that was just accepted. The host does not have to return a perfect `remember` for the next turns to see what was chosen, why that option was available, and the immediate consequence. Residue is omitted once it is no longer relevant to the current event, interlocutor, or a fresh idle continuation, and rows older than 36 hours are deleted.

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
| `identity_anchor` | `static_prefix` | Core card identity (`name`, `call_name`, `voice`, `cognitive_bias`, `cognitive_gift`, `defense_posture`, `social_facade`, `pleasure_sources`, `physical_pleasure_sources`, optional `intimacy_boundaries`, adult-gated `sexual_pleasure_sources`). Card configuration that names Realms doesn't ship as configuration: `active_focus` is already carried by the turn's `psychology`, and latent anchors arrive as `other_routes_you_know`, each with `where_attention_goes`, `what_stays_hard`, and its `weight` when the card only carried numbers. Authored prose ships as written, including Realm language a person genuinely learned in her life. |
| `voice_contract` | `static_prefix` | Static, KV-cache-safe voice lock: `register`, `banned_registers`, `allowed_terms`, `forbidden_phrases`, `forbidden_openers`, `contractions`, `typical_words`, `max_words_reactive`, and what `resolve` rejects. |
| `dialect` | `static_prefix` | Optional persistent character-chosen dialect preference (omitted when `null`). |
| `voice_guidance` | `dynamic_turn` | Per-turn resolved voice cues: `active_mode` (`baseline` \| `defensive` \| `generative` \| `constrained` \| `reactive`), `stance_cue`, `target_shift` (matched `relational_verbal_shifts`), `register_rule`, `somatic_speech_cue`, and `drift_correction` (when tripped). `constrained` is the intermediate pressure band. |
| `voice_drift` | `dynamic_turn` | Present **only** when recent replies show drift (`abstract_register_drift`, `register_creep`, `question_ending_habit`, `repeated_stage_beat`, `crutch_opener`, `tic_saturation`, `length_drift`, `stiff_contraction_drift`). |
| `recent_action_pattern` / `recent_reply_pattern` | `dynamic_turn` | Present **only** when consecutive repeated actions, repeated openers, or user-echoing are detected. |

#### Event, Time & Context
| Key | Meaning |
|---|---|
| `event` | Current trigger: `id` (required in decision), `kind` (`incoming` \| `idle` \| `plan` \| `world`), `text` / `context`, optional `relationship_target`, `medium` (`text` \| `voice`), `topic`, `activity_due`, `depiction` (`sfw` \| `fade_to_black` \| `explicit`). |
| `at` | ISO-8601 UTC timestamp for this tick. |
| `scene_time` | `elapsed_seconds` since last tick; optional `seconds_since_last_incoming` and `previous_contact`. |
| `recent` | Active 2-hour event window. Older entries cap text fields at 120 chars; latest at 320 chars. |
| `recalled_memories` | Cue-matched durable memories and relevant episodes. Within the last 14 scene days, equally relevant episodes for the same participant take priority and may include a brief resolved outcome. Older episodes can surface as a key point. Private until the character chooses to disclose. |
| `activity` | Currently active or due timed activity (`id`, `kind`, `state`, `started_at`, `due_at`, `data`). |
| `dream_opportunity` / `waking_dream` | Present during sustained sleep (`dream_opportunity`) or immediately on waking (`waking_dream`). |

#### Body, Affect, Needs & Arbitration
| Key / Subkey | Scale / Enum | How to Interpret |
|---|---|---|
| `body.activity` | `awake` \| `resting` \| `sleeping` | Current physical activity state. If `sleeping`, deliberate speech/gaze requires waking. |
| `body.cognitive_regime` | `deliberative` \| `constrained_deliberative` \| `reactive` | Packet label. **`constrained_deliberative`** = still choosing, but concession is blocked, speech is shorter, and secondary goals are down-weighted. **`reactive`** = limbic short-circuit: drop polite debate, zero concession, keep spoken reflex short/raw. The stored snapshot circuit stays `deliberative` \| `reactive`; `body.pressure_band` records `open` \| `constrained` \| `reactive`. |
| `body.pressure_band` | `open` \| `constrained` \| `reactive` | `constrained` is the intermediate band (stress or arousal at least 40, below the reactive bypass). |
| `body.involuntary_response` | `none` \| `brace` \| `freeze` | Physical reflex already happening this tick (`freeze` = stillness/stalled answer; `brace` = held posture). |
| `body.stress`, `body.arousal` | `0–100` | General autonomic activation and stress. At `>= 40` calm concession is blocked and the band is constrained while the circuit stays deliberative. At `stress >= 70`, `arousal >= 75`, or an autonomic surge, the regime flips `reactive`. |
| `body.somatic_telemetry` | `0–100` each | `hrv`, `peripheral_perfusion`, `muscle_tension`, `postural_bracing`, `vocal_register`, **`register_shift` (`50` = resting; `<42` flat/dropped; `>=58` tight/clipped)**, `energy_expenditure`. |
| `body.somatic_map` | `{site: {sensation: 0–100}}` | Localized felt sensations (`head`, `back`, `left_palm`, `neck`, `skin`, `whole_body`, etc.). |
| `body.body_temperature` | `0–100` (**`50` = neutral**) | `<= 30` chilled; `>= 70` flushed/overheated. Omitted at `50`. |
| `body.physical_pleasure`, `social_comfort`, `playful_stimulation`, `visceral_comfort` | `0–100` | **Non-sexual** bodily comfort modalities (general pleasure, being held/reassured, tickling/play, warm food/drink). **Never feed sexual arousal.** |
| `body.physical_pain`, `musculoskeletal_soreness`, `ocular_fatigue`, `headache`, `exertion` | `0–100` | **Physical strain/load, NOT emotional mood.** Affects focus, pacing, and patience. |
| `body.*_exposure` / `*_discomfort` | `0–100` | Environmental load (`cold`, `heat`, `noise`, `bright_light`). |
| `body.sexual_arousal`, `sexual_pleasure`, `lingering_arousal`, `orgasm`, `orgasm_recovery` | `0–100` / `bool` | Confirmed adults (`canon_adult: true`, `age >= 18`) only. Private bodily response; never implies intent or consent. |
| `emotions` | `{name: 1–100}` | Concurrent felt emotions (mixed feelings are normal, e.g. `{"grief": 55, "pleasure": 25}`). |
| `current_cues` | `string[]` (0–2 items) | Up to 2 most salient bodily sensations this tick. Quiet turns may be `[]`. |
| `maintenance_needs` / `pressing_needs` | `hunger`, `fatigue`, `sleep_debt` | Felt pressures, **not commands**. When `pressing_needs` is non-empty on an `idle` turn, either address it or return `need_deferral`. |
| `body_echo` | list (≤ 3) | Last few self-reported sensations with `band` (`faint` \| `present` \| `strong`) and `seconds_ago`. |
| `leading_pull`, `competing_drives`, `arbitration_status`, `mask`, `initiative`, `urge_plain` | strings / list / object | Pulls in plain words, never machinery identifiers. `leading_pull` is the strongest pressure on an active turn and is absent when quiet claims no pull (`arbitration_status: no_pull_claimed`); other statuses are `arbitrated`, `constrained_deliberative` (secondary pulls carry `band_weight` 0.35), `bypassed_reactive`, or `impulse_override`. A host-supplied urge arrives as `urge_plain`. Impulse, drive, and shape identifiers stay in the stored snapshot and telemetry, where arbitration and residue depend on them; hosts that parsed them from the compact packet should read `tick.psychosomatic_snapshot.priority_arbitration` instead. Mask is facade strain and fracture. |
| `psychology` | plain sentences | The pressures of this turn, with no Realm, mode, bias state, or identifier anywhere in the structure. A person doesn't know the Gate she stands before or that she carries a Remnant, so the packet doesn't hand the model a classification and then ask a note to talk it out of using one. Fields name what they hold: `where_attention_goes_first`, `what_stays_hard`, `what_wasnt_selected`, `pull_in_front` and `pull_the_other_way`, `how_it_can_look`, `things_that_might_show`, `relief_that_leaves_things_as_they_are` beside `relief_of_the_other_kind`, `ways_this_pressure_can_come_out` (whole, unranked, none claimed), `answering` (her card's wound or gift name, empty when the card names neither), and `also_stirred` when a hit elsewhere colors attention. Quiet carries `pressure: low`, `this_quiet` in quiet's own words, and `if_something_starts`; it claims no pull and no answering side. Realm, mode, and bias state live in the stored snapshot (`tick.psychosomatic_snapshot.psychology`, `subconscious_bias.bias_state`), where arbitration, telemetry, and operator tooling depend on them. A host that parsed them from the compact packet should read the snapshot instead, and shouldn't inject them back into the model's context. |
| `relational_vectors` / `relationship_state` | object | Current speaker's bond scores (`emotional_safety`, `respect_competence`, `resentment_friction`, `status_dynamic`, etc.). |
| `reply_guidance`, `goal_guidance`, `expression_guidance`, `app_render` | strings / object | Turn-specific reminders and host depiction ceiling (`sfw` \| `fade_to_black` \| `explicit`). |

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
    "sensation": "none"
  }
}
```

- `character_id` is **required** whenever the request includes `character_id` (all multi-character profiles).
- `reply` is **optional** on `idle`/`plan` turns (omit it when acting privately).
- Include `body_check` with exact keys `{"ate": bool, "slept": bool, "sensation": "none"|"felt"}`. A completed scheduled meal or sleep turn with no newly reported bodily effects can omit the object. Golem derives it from the recorded transition.

### 4.2 Full Optional Decision Fields

| Field | Type | Rules & Notes |
|---|---|---|
| `id` | `string` (required) | Must exactly match `event.id`. |
| `character_id` | `string` | Required when `request.character_id` is present. |
| `body_check` | `object` | Exact keys `ate` (bool), `slept` (bool), `sensation` (`"none"` \| `"felt"`). Required except when Golem derives it from a completed scheduled meal or sleep with no new bodily report. Explicit assertions still need to match the recorded event. |
| `reply` | `string` | Use separate marked opening lines for observable action, visible emotion, and a bodily tell. Include only what the listener could perceive. Put any spoken words on their own lines afterward. See [live reply formatting](formatting_rules.md#live-reply-formatting). |
| `presentation` | `object` | Preferred model output for character presentation: `{"does": "observable action", "feels": "visible emotion or bodily tell", "says": "spoken words"}`. Each field is optional text. The deterministic runtime renders `does` and `feels` as separate marked opening lines and `says` as speech, preserving line breaks. Keep private feelings in other structured decision fields; omit `says` for silence. Do not also return legacy `reply`. |
| `action` / `outcome` | `string` | Private/bookkeeping action taken and observed result (especially for `idle` / `plan` turns or unobserved background work). |
| `experience.stimulus.senses` | `object` | Physical observations by modality. Each observation has an integer `intensity` from 0 to 100, an optional `quality`, an optional `sustained` boolean, and optional specific `cues` for recall. A taste observation can include `aroma` with its own intensity, smell quality, and cues for the same food or drink. Incoming events can supply observations under `stimulus.senses`. Sensations and associated memories surface through the existing `current_cues` and `recalled_memories` fields. [Sensory inputs](../scripts/README.md#five-sense-perception) |
| `experience.stimulus.memory_cues` | `array` | Deliberate private recall. Supply short phrases for a tune, image, event, or other detail the character is trying to remember. The next prepared turn searches once. Golem reserves current bodily cues for physical observations. |
| `experience` | `object` | Post-turn feedback: `stimulus` (put `food_intake`, `exertion`, `physical_pain`, `emotional_distress`, `physical_pleasure`, `social_comfort`, `playful_stimulation`, `visceral_comfort`, `sexual_pleasure`, `tactile_contact` (int `0..100`), `thermal_contact` (signed int `-100..100`), `musculoskeletal_soreness`, `ocular_fatigue`, `headache`, `somatic_map` (dict), `emotions` (dict) here — **never at top level**), `appraisal` (`interest`, `attraction`, `disgust`, `unease`, `uncertainty`, `anticipation`, `loss`, `frustration`, `delight`, `relief`), `benefit` / `cost`, `relationship_change`. |
| `activity` | `object` | Duration lifecycle: `{"op": "start"\|"complete"\|"extend"\|"interrupt"\|"resume", "id": "...", "kind": "...", "state": "awake"\|"resting"\|"sleeping", "duration_seconds": 1800, "data": {...}}`. |
| `need_deferral` | `object` or `list` | Required on `idle` turns if any `pressing_needs` item is not addressed: `{"need": "hunger"\|"fatigue"\|"sleep_debt", "reason": "Finishing the wiring first."}`. |
| `remember` | `object` or `list` | Promote durable memory: `{"summary": "...", "cues": ["keyword"], "kind": "detailed"\|"footnote"\|"dream", "reason": "..."}`. |
| `plans` | `list[object]` | Future scheduled events: `[{"id": "plan-1", "at": "ISO-8601", "context": "...", "topic": "..."}]`. |
| `goal_events` / `motivation_events` | `list[object]` | Record goal/motivation status changes grounded in experience. |
| `dialect` | `string` \| `null` | Adopt/revise lasting dialect (`null` clears). Rejected if it contradicts a `plain`/`colloquial` card register. |
| `dream` | `object` | During `dream_opportunity`: `{"scene": "...", "mood": {...}}`. |
| `learning` / `notebook` | `object` | Record topic observations (`{"topic": "...", "observation": "..."}`) or notebook page updates. |

Golem adds sensory `provenance` to private diagnostics and carried history. The model supplies an observation and the runtime stamps its source, event ID, and scene timestamp when available. [Provenance schema](Schemas/sensory_provenance.json)

The host should request `presentation` instead of asking a model to format a reply. This keeps the model's choices for action, visible feeling, and speech distinct, while deterministic code applies the common reply layout. The legacy `reply` field remains accepted for existing integrations.

Use `senses.touch.region` for the site and `senses.touch.contact` for `person`, `object`, or `unspecified`. Golem maps contact only to that site. It can derive a modest calming response for gentle contact from a trusted person under low threat using the existing relationship context. The character can still report separately felt pleasure or social comfort. The legacy `tactile_contact` scalar describes unlocalized contact.

### 4.3 Hard Rejections at `resolve()` (Retry Contract)

If a decision violates any hard check, `resolve` raises `ValueError` (CLI exits non-zero, error on `stderr`), **the event remains `pending`, and the clock does not advance**. The host can feed the exact error string back to the model for a revised draft:

| Failure / Rule ID | Trigger | How to Fix on Retry |
|---|---|---|
| Missing / bad `body_check` | Missing object, wrong types, extra keys, or a value that contradicts `food_intake` / `sleeping` / `experience.stimulus` | Still a hard rejection. Match `body_check` to what is actually recorded in the same JSON. An omitted or unusable stimulus channel is not this failure; see the incomplete-stimulus row. |
| Misplaced stimulus fields | Putting `food_intake`, `headache`, `social_comfort`, etc. at top level | Move them under `experience.stimulus.<field>`. |
| `off_page_matrix` | Framework terms, psychological labels (`coping mechanism`, `healing journey`), or Golem telemetry words (`somatic`, `cortisol`, `ocular fatigue`, `autonomic`) in `reply` | Translate into lived plain speech (e.g. *"my eyes burn"*). |
| `technical_dialect_bleed` | Clinical/systems/ops jargon (`telemetry`, `calibrate`, `bandwidth`, `protocol`, `nervous system`, `reconcile`, or ≥2 clustered borderline terms, or `Status: ...` headers) on a `plain`/`colloquial` card, or clinical drift at `stress >= 40` | Rewrite in short, concrete everyday words (check `voice_contract.allowed_terms`). |
| `formatting_leak` | `[jaw tightens]`, standalone `Beat.`, or markdown headings/code/bullet lists in spoken chat | Use natural prose sentences and optional `*stage*` beats only. |
| `stage_placement` | More than three marked lines, multiple marked beats on one line, or a marked beat after speech begins | Put each optional marked beat on its own opening line, followed by dialogue on a separate line. |
| `unmarked_narration` | A recognizable unquoted third-person action or sensation line appears among spoken lines | Move visible narration to a marked opening line. Keep private actions in the ledger. |
| `dialogue_banned_marker` | `"Are you okay?"`, `"I understand how you feel"`, `"I feel like"`, `"said gently"`, `"whispered"`, or AI/therapy phrasing (`"as an AI"`, `"that's completely valid"`) | Answer directly in the character's voice or concrete physical action. |
| `reactive_anti_concession` | Calm concession (`"you're right"`, `"fair enough"`, `"I concede"`) while `reactive` or `stress/arousal >= 40` | Output raw reflex, refusal, pushback, or silence. |
| `reactive_speech_overflow` | Long/multi-paragraph speech while `cognitive_regime == "reactive"` or `involuntary_response == "freeze"` | Cut to a sharp, clipped line under `max_words_reactive` (default 120 words). |
| `constrained_speech_overflow` | In the constrained band, spoken words above the constrained cap (looser than the reactive cap, default ceiling 180) or more than two optional marked lines | Shorten the reply. Concession is still blocked. Secondary goals stay available at lower weight. |
| Incomplete `experience.stimulus` | Stimulus object omitted while body channels are active, or a channel value is present but unusable (`null`, a string, an out-of-range number) | Non-fatal. `resolve` holds the prior level (no change) and returns `body_feedback_warnings`. A well-typed partial stimulus is an intentional observation and still uses the normal half-life for channels it omits. |
| `emotion_contradiction` | Asserting joy when sadness/fear/alarm dominates at ≥ 70 (or reverse) | Match what the character actually feels or stay quiet. |
| `voice_forbidden_opener` / `voice_forbidden_phrase` / `voice_contractions` | Violating card's `forbidden_openers`, `forbidden_phrases`, or `contractions: never` | Rewrite without the banned opener/phrase/contraction. |
| `copied_card_field` | Copying 8+ consecutive words verbatim from the character card | Express the beat in the character's own words. |
| Unmet `pressing_needs` (idle) | Idle turn ignores a pressing need without `need_deferral` | Address the need or add `need_deferral` with a plain reason. |

---

## 5. SLM Playbook (3B–14B / Local / Tight-Context Models)

Small Language Models struggle most with (1) large JSON context dilution, (2) echoing technical field names from `body`, and (3) forgetting `body_check` or valid JSON syntax. Use this workflow:

### 5.1 Split & Prioritize the Context
1. Always request **`split_cache=True`** (`--split-cache`). Put `static_prefix` into the system prompt so it stays cached across turns.
2. Read `dynamic_turn.packet_tiers` before the flat fields. **`must_respect` is obligatory even under context pressure.** If the window is small (≤ 4K–8K tokens), drop in `drop_order`:
   1. Drop `advisory` first (full `emotions`, `body.somatic_telemetry`, guidance prose, weakly matched `recalled_memories`).
   2. Drop `situational` only when the window still does not fit. Keep it whenever you can, including the flat fields it names: leading pull and psychology, mask, one or two cues, the one relevant memory or `decision_residue`, and the current interlocutor.
   3. Never drop `must_respect`, `static_prefix` identity/voice, or `event.id`.
3. `voice_guidance.active_mode` may be `constrained`. That is not the reactive bypass: keep choosing, do not concede, and stay inside the word cap in `situational.constraints`.

### 5.2 Number-to-Plain-Speech Cheat Sheet (Give This to Your SLM)
- **0 / omitted** → nothing unusual; do not mention it.
- **1–19 (faint)** → quiet background; leave unspoken unless relevant.
- **20–39 (present)** → subtle tint on posture, tone, or patience.
- **40–69 (strong)** → noticeable physical load or feeling; shapes pacing and choices. If this is stress or arousal, the turn is constrained deliberation: concession stays blocked, speech shortens, secondary goals weigh less, and the packet regime reads `constrained_deliberative`. The character is still choosing.
- **70–100 (acute)** → dominates attention. If `cognitive_regime == "reactive"`, keep speech short, blunt, and non-conceding. The bypass itself is `stress >= 70`, `arousal >= 75`, or an autonomic surge.
- **`body_temperature`** → `50` is neutral; `<= 30` feels cold/shivering; `>= 70` feels hot/flushed.
- **`register_shift`** → `50` is normal voice; `< 42` is flat/low; `>= 58` is tight/clipped.
- **`headache` / `ocular_fatigue` / `musculoskeletal_soreness`** → physical ache/strain, **not** sadness or anger.
- **`social_comfort` / `playful_stimulation` / `visceral_comfort`** → warm non-sexual ease, **not** sexual arousal.

### 5.3 Minimal SLM System Prompt Template

```text
You are the character in static_prefix.identity_anchor. You are NOT an AI assistant.
Return ONE valid JSON object only — no markdown fences, no commentary.

Rules:
1. Always include: "id" (from dynamic_turn.event.id), "character_id" (if present), and
   "body_check": {"ate": false, "slept": false, "sensation": "none"}.
2. Only set body_check.sensation to "felt" if you also include a body field inside
   experience.stimulus. Never place body fields at the top level.
3. Read dynamic_turn.voice_guidance first. Obey active_mode, target_shift, register_rule,
   somatic_speech_cue, and any voice_drift correction.
4. Put visible action, emotion, and any bodily tell on separate marked opening lines in "reply". Use only the lines the scene calls for. Put spoken words on their own line afterward.
5. Translate numbers in body/emotions into lived plain speech. NEVER print JSON field names,
   clinical/therapy terms, systems/corporate jargon, bullet lists, or [bracketed tells].
6. If voice_guidance.active_mode is "reactive", keep reply brief and never calmly concede.
   If it is "constrained", still never calmly concede, and stay under the constrained word cap.
7. Obey packet_tiers.must_respect even if you drop advisory fields to fit the window.
8. On idle turns with pressing_needs, either address the need or include need_deferral.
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
