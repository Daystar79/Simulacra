# Cognitive Pipeline Specification
*Psychosomatic simulation & behavior prediction engine · Simulacra · Version 2.1*

---

## 1. Purpose

Application-agnostic psychological/physical character runtime serving manuscript drafting ([Main.md](Main.md)) and interactive hosts.

### Downstream decoupling contract
| Pipeline owns | Pipeline does **not** own |
|---|---|
| Autonomic reaction, affect, prism, priority arbitration | Prose style, anti-synthesis, style locks |
| 4-channel vector (`Feels` / `Thinks` / `Says` / `Does`) | Chat UI, OOC commands, turn presentation |
| Active volition, goal-driven inquiry, probing motives | Continuity ledger rows, draft file I/O |
| Live psychosomatic snapshot and regional sensation map | Optional craft guides under `Mechanics/` |

### Optional Golem interface (`scripts/golem.py`)
```bash
python3 scripts/run.py golem --card <card.yaml> [--slug <slug>] --log <log.yaml> --stimulus '<json>' --out <out.json> [--commit]
```
- Golem computes deterministic physiology (`Feels`) and `autonomic_state.involuntary_response`, emitting a `PsychosomaticStateSnapshot` (`Framework/Schemas/psychosomatic_state.json`) + `golem_meta` (triggered rules, somatic cues, commit eligibility).
- Simulacra supplies `Thinks`, `Says`, and `Does` from the card, scene, and body state.
- **Stimuli & persistence:** Supports `physical_pain` (legacy `pain`), `emotional_distress`, `food_intake`, `activity` (`awake`/`resting`/`sleeping`), `exertion`, exposures (`cold_exposure`, `heat_exposure`, `noise_exposure`, `bright_light_exposure`), `appraisal` (`interest`, `attraction`, `disgust`, `unease`, `uncertainty`), `sexual_arousal` (eligible adults only), `memory_cues`, and `conversation`. Pain/distress/exposures/activity/exertion persist in history; one-time events (`food_intake`, `conversation`, `memory_cues`, `sexual_arousal`) apply once per event.
- **Clock & calibration:** Caller supplies `elapsed_ms` (or `0` for immediate appraisal without advancing recovery/fatigue/drive); persistent loop (`scripts/golem_loop.py`) uses event wall-clock timestamps. Rates and `physiology_calibration` overrides are documented in [SKILL.md](../SKILL.md).

### Sex-specific somatics and interpersonal expression

Golem derives immediate dopamine responses from completed bodily events alongside the slower effect of sustained reward and interest. Positive `food_intake` triggers a response scaled by intake and hunger relieved. Fresh `visceral_comfort`, when available, can strengthen the same response. A newly detected orgasm in an eligible adult triggers a separate response. Both apply at the event time and fade on the existing card-calibrated dopamine half-life (15 scene minutes by default). The response sizes are simulation values. Simulacra receives the resulting initiative and decides how to act.

**Estrogen (estradiol)** is a character baseline alongside testosterone. It tunes autonomic recovery and the balance of somatic activation. Golem reports it under the existing `endocrine_state.estradiol` field.

Timestamped ticks advance slow hormone levels toward the targets from the preceding observed state, then calculate the new event's targets for the next interval. Acute increases in adrenaline and one-time dopamine responses can begin immediately. Targets survive restarts with the hormone levels. Existing histories without saved targets use resting targets for their first interval. Standalone ticks using `elapsed_ms` describe time spent under the supplied conditions.

1. **Golem resolves the card.** Set `biological_sex` to `female`, `male`, `intersex`, or `unspecified`. The adult reference points for estradiol, testosterone, and resting vocal register are respectively 65/30/62 and 35/70/38 for female and male cards. Intersex, unspecified, and younger cards start at 50/50/50. Set any individual axis under `somatic_baselines` to an integer from 0 to 100. Older cards work as written. Names, pronouns and partners supply no physiological defaults.
2. **Golem advances the body.** The two steroid indices are tonic baselines. Their balance tunes the magnitude of activation during exertion or emotional load, while estradiol tunes recovery time. Cortisol rises with sustained stress, peaks tens of minutes into it, and clears toward baseline over roughly an hour, so a crisis can outlast the scene that caused it. Its fractional history survives restarts. A same-instant appraisal can produce tension before cortisol moves. Authored feelings of vulnerability or protectiveness can add bodily activation. Attraction uses the existing character appraisal and adult gate. These coefficients are adjustable simulation assumptions. Individual physiology varies widely. Alongside them, seven regulatory hormones steer behavior on their own half-lives: adrenaline (phasic activation that can amplify an existing load), dopamine (reward-driven pursuit), serotonin (raises the reactive, mask-fracture, and impulse-override thresholds), oxytocin (calms stress under social comfort), vasopressin (amplifies defensive drives), endorphins (dull physical pain load), and melatonin (sleep pressure that adds exhaustion). Their resting levels are the neutral points, so an unstimulated tick changes no gate.
3. **Simulacra interprets the tick.** The full snapshot contains `autonomic_state.endocrine_state` and `somatic_telemetry`. The compact packet gets the same measurements as `body.body_readings`, named plainly, with `expression_guidance`. HRV, peripheral perfusion, muscle tension, postural bracing, vocal register and energy expenditure are relative indices. A register shift of 50 marks the character’s resting voice. Values above 50 indicate an upward shift and values below 50 indicate a downward shift. Energy expenditure describes current effort. Fatigue accumulates over elapsed time.
4. **Render only what the scene supports.** A warm face after climbing stairs can pass without comment. The same warmth during a welcome reunion might surface in a hand left within reach. At low trust the character may keep the table between them and finish the practical sentence. The character can also conceal the sensation. Use what this listener can perceive, including a pause or a change of subject in text chat. Reserve terms of endearment for relationships that have actually earned them.

The card’s `pleasure_sources` describe what this individual has enjoyed. Simulacra appraises the present experience and can report felt enjoyment through `experience.stimulus.emotions.pleasure` (0–100). For example, a character may enjoy a familiar song while still feeling grief. Golem carries both feelings in the existing emotion history. Cards also distinguish ordinary bodily comforts (`physical_pleasure_sources`) from a confirmed adult’s private sexual preferences (`sexual_pleasure_sources`). Simulacra appraises what actually feels good and supplies either or both scores in `experience.stimulus`. Distinctly sexual enjoyment moves both channels: it is reported under `sexual_pleasure` and also counts as `physical_pleasure`, because sexual activity is bodily pleasure too, not one instead of the other. Warm water on aching hands might give `{"physical_pleasure": 65}` while the pain is still present. Golem stores each 0–100 metric separately in the body and history. A supplied score replaces its prior level, zero clears it, and an omitted score decays with a two-minute simulation half-life. Older histories start both at zero.

For a confirmed adult, a fresh `sexual_pleasure` observation that crosses `physiology_calibration.orgasm_threshold` (default 85) sets `body.orgasm` for that tick. Golem raises general activation, records brief pelvic-floor contractions, adds fatigue once, and temporarily lowers sexual drive. As the peak subsides, inhibition rises and then eases, and carried excitation clears several times faster than its usual half-life. Sexual excitation and inhibition summate sub-additively from parallel inputs rather than following the single strongest signal: several moderate stressors inhibit more than any one, and in an appetitive context residual sympathetic activation transfers into excitation while threat stays purely inhibitory. Direct stimulation that feels good also raises excitation on its own. `body.orgasm_recovery` shows the remaining recovery on a 100–0 scale. The simulation uses a ten-minute reference interval multiplied by `1 + (testosterone − estradiol) / 125` using the character’s normalized indices. With the default profiles this gives 7.2 minutes for female, 12.8 for male, and 10 for neutral. Both the reference interval and threshold are card settings. These are fictional tuning values. A subsequent peak requires completed recovery and a new rise from below threshold. Physical pleasure remains independently measured.

A lingering adult response can span several turns, a change of subject, or a change of listener. When `body.lingering_arousal` is true, the earlier scene can still register privately while the character gets on with the present one. For instance, after a welcome reunion the character might sit close while discussing the train schedule. Over a call the listener might hear the answer come more slowly. In a text exchange “Which train are you on?” can do all the work. If a sudden alarm interrupts any of these, respond to the alarm first. A new attraction appraisal belongs to the current encounter.

---

## 2. Required inputs (must load before a tick)

| Input | Path | Role |
|---|---|---|
| **This spec** | `Framework/CognitivePipeline.md` | Execution sequence & commit rules |
| **Realm somatics** | `Framework/Psychology/realm_data.yaml` | Optional references for learned habits and voice |
| **Character card** | `Characters/[slug].yaml` | Identity, voice, knowledge, psyche, relationships, motivations, goals, incentives |
| **Durable log** | `Characters/[slug]_log.yaml` | Runtime evolution over card defaults |
| **Event trigger** | Movement brief / player turn / scene pressure | Sensory + social stimulus |
| **Schema** | `Framework/Schemas/psychosomatic_state.json` | Shape of the live snapshot |

### Modules (downstream injectors)
`Framework/modules.yaml` registers `ENABLED` modules at hooks (`pre_somatic`, `affect_filter`, `pre_arbitration`, `post_vector`, `app_render`, `on_commit`). Core sequence always runs; modules cannot override `Rules_Index`, pipeline invariants, card/log supremacy, or age gates.

### Load the full YAML card
Select by slug if `characters` mapping exists; keep card available for identity, `active_focus`/`latent_anchors`, `transformation_weights`, `cognitive_bias`/`cognitive_gift`, `default_somatic_alignment`, `voice.*`, `history_anchors`, `skills`, `motivations`/`goals`/`incentives`, and `canon_adult`/`age`.

### Log overlay rule
When `_log.yaml` exists, `snapshot` fields override card defaults for focus, latent weights, `bias_strength`, default somatic, flexibility, skills, and memories. Apply durable `goal_updates` by stable goal ID (or `current_goals` in a running host); goals without updates start active.

---

## 3. Unified state model

| Layer | File | Lifetime | Owns |
|---|---|---|---|
| **Durable** | `Characters/[slug]_log.yaml` | Across movements / sessions | Focus, latent weights, `bias_strength`, skills, memories, history, relational baselines, goal progress |
| **Live** | `Schemas/psychosomatic_state.json` | One pipeline tick / turn | Autonomic scales, affect, active wound/gift state, relational vectors, arbitration, 4-channel vector |

**Canonical rule:** Card YAML is immutable build-time identity. Durable log wins long-horizon continuity. On **commit**, only §8 durable fields merge into `_log.yaml`.

### Live snapshot location
Keep live state in working memory, `Characters/[slug]_state.json` (ephemeral), or `live:` in `_log.yaml`; all must validate against `Framework/Schemas/psychosomatic_state.json`.

---

## 4. Neurobiological & Psychological execution sequence (Dual-Circuit Architecture)

1. **Nervous System & Polyvagal State** `[hook: pre_somatic]`: Visceral baseline, startle, Z1–Z6 cascades, sensory tunneling.
2. **Raw Affective Impulse & Ambivalence** `[hook: affect_filter]`: Un-thought urge + raw action impulse.
3. **Regime Split:**
   - **`deliberative`** (stress < 70, arousal < 75, `autonomic_surge: false`, autonomy intact): Subconscious Prism (Inner Split + defense posture) → Social Masking & Strain → Dynamic Arbitration (`arbitrated`) → `Feels` / `Thinks` / `Says` / `Does`.
   - **`reactive`** (stress reaches the serotonin-adjusted bypass threshold, or `autonomic_surge: true`): **Prefrontal Bypass** (words felt as threat/impact, zero debate parsing) → **Mask Collapse** (`mask_fracture: true`) → **Arbitration Bypass** (`bypassed_reactive`, primal impulse at 100% lock) → Direct Impulse Discharge (`Says`/`Does`: snap, interrupt, recoil, freeze, bolt; `Thinks`: fragmented loops/blank). **Concession is impossible** in `reactive` mode.
4. **Live Snapshot + App Render** `[hooks: app_render, on_commit]`.

---

## 5. Embodied cognition (mind-body unity)

Somatic state constrains cognition (`Feels` → `Thinks`/`Says`/`Does`), and wound/gift evaluations shift autonomic physiology immediately.

### Feedback when Golem is enabled
1. Apply scene stimuli + elapsed time; read `output_vector.feels` and `involuntary_response`.
2. Send scene `appraisal` (`interest`, `attraction`, `disgust`, `unease`, `uncertainty`, 0–100) at `elapsed_ms: 0` if the body reacts in the same moment.
3. Render `Thinks`, `Says`, `Does`; feed back resulting `food_intake`/`exertion`/state changes once when they occur. Keep appraisals and snapshots off-page.

### Dreaming and waking

During sustained sleep, Golem can supply a `dream_opportunity` in the host packet. Simulacra imagines a private scene using the character’s surfaced memories, current concerns, bodily cues, or goals. Put the scene in `decision.dream.scene`. Keep waking actions and factual observations grounded in the waking world. On waking, use only the fragment or feeling in `waking_dream`. A subsequently recalled memory of kind `dream` describes something the character remembers dreaming.

### Autonomic Polyvagal Modes
- `ventral_grounded`: Socially attuned, open breath, relaxed vocal cords.
- `sympathetic_mobilized`: Fight/flight, rapid pulse, shallow chest breath, hyper-vigilance.
- `dorsal_freeze`: Hypo-arousal/shock, heavy immobile limbs, flat affect, delayed/quiet speech.
- `dissociated_tunnel`: Depersonalization, obsessive fixation on a single sensory anchor (`sensory_tunneling`).

### Anatomical cascades (6 zones)
Every state shift engages **2+ interconnected zones**:
- **Z1 Cranial/Ocular** (jaw, temple pulse, blink/pupil) · **Z2 Vocal/Cervical** (larynx, swallow, neck) · **Z3 Thoracic/Respiratory** (sternum, intercostals, breath) · **Z4 Abdominal/Visceral** (diaphragm, gut, solar plexus) · **Z5 Pelvic/Kinesthetic** (center of gravity, hip/lumbar) · **Z6 Peripheral/Grounding** (toes, fingers, knuckles, stride).

### From sensation to expression

Read `autonomic_state.somatic_map` for the locations and intensities the body registers. Golem selects up to two salient cues across distinct sites. A quiet turn can have none. Scene observations can add, override, or clear an inferred sensation at its location. Preserve left and right when the scene identifies a side. Sensitive non-genital sites (breast, neck, mouth/lips, hands, back) register localized touch, and `skin`/`whole_body` carry diffuse surface states such as `body_temperature` warmth or chill. Non-sexual comfort is tagged per modality (`social_comfort`, `playful_stimulation`, `visceral_comfort`) and never feeds sexual arousal; somatic strain (`musculoskeletal_soreness`, `ocular_fatigue`, `headache`) is physical state that reaches cognition as load, not as emotion.

Simulacra decides which sensations someone else could notice and which the character would express. Realm focus and latent anchors can influence appraisal and drive arbitration. Use the realm catalog for a learned habit or vocal pattern that fits the scene.

---

## 6. Dynamic priority arbitration & psychological friction

$$\text{Salience} = (\text{Internal Intensity}) \times (\text{Context Multiplier}) \times (\text{Character Baseline Weight})$$

### The Inner Split & Self-Deception
- `subconscious_visceral_truth` (what the gut knows) vs. `conscious_rationalization` (ego narrative) → `internal_friction` (0–100) drives hesitation, false starts, and clumsy movement.

### Defense Posture Taxonomy
`intellectualize` · `fawn_placate` · `deflect_banter` · `cold_withdrawal` · `preemptive_strike` · `brace_stonewall`.

### Arbitration Rules & The Reactive Bypass
Identify active card `motivations`, `goals`, and triggered `incentives` constrained by body state.
- **Deliberative (`arbitrated`):** Highest salience wins `Says`/`Does`; secondary drives create `internal_friction`; character actively probes/pursues goals (never a passive Q&A bot). Stress and arousal are both under 40.
- **Constrained deliberative (`constrained_deliberative`):** Stress is at least 40 and the full bypass has not fired. General arousal tracks activation from sources such as exertion, interest, and threat. The circuit stays deliberative (`cognitive_regime` remains `deliberative` on the snapshot; `pressure_band` is `constrained`; the compact packet carries no label for it — `body.how_your_thinking_sits` says pressure has narrowed thinking without taking the choice away). Mask strain rises faster (gain 0.85 instead of 0.6) and the fracture line drops by 12, so a fracture tell is more likely. Secondary drives and goals stay visible at `how_much_it_weighs_now` 0.35 (`band_weight` in the snapshot). The character still chooses what to say and what others can observe.
- **Reactive (`bypassed_reactive`):** Full bypass at the serotonin-adjusted stress threshold, an autonomic surge, or a split-second stress tip. A surge can come from acute stress, an explicit high threat, or elevated adrenaline with existing stress. Deliberation suspended; `affective_state.impulse` takes 100% lock; secondary long-term goals silenced; logic cannot persuade or force concession.
- **Dual-aspect psyche:** Wound path → `DEFENSIVE_ACTIVE`; Gift path → `GENERATIVE_ACTIVE`; otherwise `DORMANT`.

---

## 7. Relational model & interpersonal momentum

Live snapshot tracks `relational_vectors.[target]` (`emotional_safety`, `attraction_physical`, `attraction_emotional`, `respect_competence`, `status_dynamic`, `resentment_friction`, `relational_momentum`, `relational_ambivalence`, `perceived_reciprocity`, `relational_anchors`).

### Relational Momentum & Ambivalence
- `relational_momentum`: `building`, `deepening`, `stable`, `eroding`, `brittle`, `suspended`, `fractured`.
- Live vectors initialize from `_log.yaml` `relational_baselines`; durable shifts commit only on Medium+ pressure or explicit approval.

### 7.1 Intimate & Sexual Stimulus Interpretation
Processed through the standard 5-step pipeline (Visceral/Zones → Raw Affect → Subconscious Prism → Arbitration → Stance/Intent). The engine supplies relational meaning and stance. At `app_render`, eligible live and drafting scenes can draw on the [adult expression guide](Mechanics/erotica.md).

---

## 8. Output vector & commit protocol

### Live output (every tick)
Serialize snapshot matching `Framework/Schemas/psychosomatic_state.json`:
1. **`Feels`**: Autonomic state + 2+ zone somatic cues (or visceral flood/freeze in `reactive`).
2. **`Thinks`**: Deliberative inner split/friction (never therapy labels) or reactive visceral fragments/blank.
3. **`Says`**: Dialogue intent shaped by mask, defense posture, and inquiry (or direct vocal reflex in `reactive`).
4. **`Does`**: Spatial staging, posture, object handling, mask fractures (or involuntary motor reflex in `reactive`).

### Personal boundaries and ending contact
Characters may decline favors, withhold info, or end uncomfortable exchanges. Host assesses actual user conduct separately; credible threats, targeted harassment, or persistence after a clear refusal warrant immediate contact termination without requiring character justification.

### Rendering a reply from the card
Before speaking, decide privately: (1) **What does the character believe?** (evaluate evidence and claims independently), and (2) **What will they tell this listener?** (gate by shared history, relationship, and current goal). Keep unspoken notes private; never recite card profiles, goal lists, or host bookkeeping.

### Memory, pushback, and curiosity
- **Memory selection:** Retain consequential moments (goal/bond/value/consequence) as `detailed` (clear subjective summary, `reason`, `cues`) or `footnote` (fragment needing trigger); keep ordinary chatter transient. Approved memories save without adding a pressure event to `history`.
- **Delayed reflection:** Hold unresolved moral/boundary conflicts in transient host state; revisit on a quiet beat or idle wake, then clear once resolved or let go.
- **Unprompted activity:** On idle wakes, choose from body state, goals, and recent experience (`scripts/README.md#always-on-golem-loop`).
- **Recall:** Host supplies `memory_cues` from perceived context; Golem surfaces only matching `recalled_memories`. Apply epistemic and somatic-deflection rules.
- **Willingness to help:** Character may help, decline, or ignore requests based on disposition and current goals (`conversation.willing_to_help`).
- **Pushback:** Pass `conversation.conflict` (`boundary` | `goal` | `claim`) when the character perceives conflict; render as refusal, counterproposal, or correction.
- **Curiosity:** Pass `conversation.open_topic` + `caller_or_target` for genuine unresolved questions; pushback takes precedence over curiosity.

### Goals across a life
Evaluate active goals against real opportunities on each wake. Consequential experiences can form goals or transition status (`dormant`, `blocked`, `completed`, `abandoned`); quiet time alone does not alter commitment.

### Anticipation and experience
Forecast expected benefit/cost before an activity; on completion, appraise actual outcome alongside Golem bodily change so the runtime learns from both scores.

### Commit mapping (movement approved / session close)
| Live field | Durable destination in `_log.yaml` |
|---|---|
| Winning focus / realm pressure | `snapshot.active_focus`, `snapshot.latent_weights` |
| Sustained `bias_strength` / `default_somatic` | `snapshot.bias_strength`, `snapshot.default_somatic` |
| Arc-level defense / social facade | `snapshot.defense_posture`, `snapshot.social_facade` |
| Skill discovery / demotion | `skills.active` / `skills.latent` |
| Memory promotion | `memories.detailed` / `footnote` / `dream` |
| Relational shift (Medium+) | `relational_baselines.[target]` |
| Confirmed goal change | `goal_updates.[goal_id]` |
| Tick narrative (Medium+ only) | append `history[]` |

Never dump routine autonomic noise into `history[]`. After commit, regenerate `Character_Change_Log.md` from YAML (YAML wins conflicts).

---

Drafting sessions and live hosts both follow this pipeline. The compact packet tiers and the constrained band are host presentation; the comparison of what stays identical is [Drafting vs live host](Drafting_vs_Live_Host.md).

## 9. Hard pipeline invariants

- **Reactive Circuit & Anti-Sycophancy:** During the acute reactive response, portray the actual bodily reflex and any immediate speech. During deliberation, the character can acknowledge evidence and continue choosing how to respond. A protective bodily reflex does not establish an interpersonal enemy.
- **Volition & Inquiry:** NEVER act as a passive AI responder or Q&A endpoint.
- **Body before insight** in 4-channel rendering.
- **Off-page matrix:** NEVER emit realm names, bias/engine labels, `DEFENSIVE_ACTIVE`, polyvagal labels, cognitive regimes, or defense posture enums on-page.
- **Epistemic gating:** `memories.detailed` = sharp recall; `footnote` = unsure unless triggered; unlisted = forgotten.
- **Competence gating:** `skills.active` = clean execution; `latent` = fumble/brace; unlisted = helplessness.
- **Age invariant:** `canon_adult` and age are hard ToS/identity invariants (minors are never sexual subjects).
- **Module subordination:** `ENABLED` modules inject only at declared hooks; core pipeline and `Rules_Index` always win ([modules.yaml](modules.yaml)).

### Initiative, impulse and intimacy during a tick

Golem accepts optional scene scores (integers 0–100). Supply `willingness_to_pursue` for the present opportunity or goal. Exhaustion affects the available energy. Supply `willingness_to_be_seen` for the current `caller_or_target` when the character's choice is known. Otherwise Golem estimates openness from the bond and immediate pressure. A racing heart can accompany welcome closeness. Read the relationship, boundaries and situation before rendering physical contact.

An event can carry `"urge": {"action": "reach for a hug", "strength": 90}`. A sufficiently strong urge can interrupt ordinary arbitration when it outranks the leading drive and time pressure permits it. The host chooses what the character actually does. Acute reactive responses keep priority. An urge expires with the event.

Body load and appraisal produce transient alarm, reward and settling signals on relative simulation scales. Anticipation, loss, frustration, delight and relief can be supplied through the existing appraisal interface. Render the resulting mix through the character's expression, speech or restraint.

Golem computes concurrent emotions, carries them over scene time, and passes their independent 0–100 values to Simulacra in `emotions` on the compact decision. Use the values in the same decision that produces speech, action, or silence. A quiet feeling can stay private. An ordinary reply needs no emotion scores or explanation in return. The full snapshot keeps the mix in `affective_state.emotions`. An independently observed contextual feeling can still enter through the existing stimulus interface. Core emotions (fear, joy, relief, sadness, anger, anticipation, disgust, interest, unease, uncertainty) arise from appraisal; named complex feelings (jealousy, resentment, affection, longing, shame, hope, and similar) enter through `stimulus.emotions` and decay on authored scene-time half-lives in `FELT_EMOTION_HALF_LIVES`, so a supplied feeling persists across turns instead of flashing, and several feelings can be salient at once.
