# MAIN — Book Writing Layer (Manuscript Engine)
*System: Simulacra · Role: Novel drafting & prose rendering*

---

## Architecture

The **Book Writing Layer** consumes the Cognitive Pipeline’s 4-channel vector (`Feels`, `Thinks`, `Says`, `Does`) and renders clean manuscript prose. Psychology and body runtime live in the pipeline — not here. Drafting and a live host share those invariants; what differs in strictness and presentation is [Drafting_vs_Live_Host.md](Drafting_vs_Live_Host.md).

Standalone drafting uses the full Cognitive Pipeline to infer body state and response from the scene, character cards, and continuity. Golem is optional. When a project enables it, use the feedback procedure in [CognitivePipeline.md](CognitivePipeline.md#feedback-when-golem-is-enabled) to get body state and apply the consequences of the character's actions.

```
 🧠 COGNITIVE PIPELINE  (Framework/CognitivePipeline.md)
         │  Feels / Thinks / Says / Does + live psychosomatic snapshot
         ▼
 📖 BOOK WRITING LAYER  (this file)
   ├── Style locks & prose craft
   ├── Output hygiene (Rules_Index)
   ├── Ledger integrity
   └── Manuscript prose only (off-page matrix)
```

---

## Session boot (drafting)

Run once at session start, before a movement brief:

1. **Load stack (always):**
   - `Framework/Main.md` (this file)
   - `Framework/CognitivePipeline.md`
   - `Framework/rules_index.yaml`
   - `Framework/Psychology/realm_data.yaml`
   - `Framework/modules.yaml` (registry — may be empty of ENABLED rows)
   - Full on-scene cards: `Characters/[slug].yaml` (including motivations, goals, and incentives)
   - Durable logs: `Characters/[slug]_log.yaml` (overlay card defaults)
   - `Framework/Continuity_Ledger.md`
2. **Modules into the cognitive loop:** verify ENABLED rows in [modules.yaml](modules.yaml); inject only at declared hooks during each pipeline tick. Downstream books add their own modules by registering paths here.
3. **Optional non-module craft (brief-driven):**
   - `Framework/Mechanics/prose.yaml`, `voices.yaml`, `humanity.yaml`
   - `Framework/natural_prose.md` — when Style = `natural`
4. **Never load:** `formatting_rules.md`, `Framework/Prompts/*`, debug dumps.
5. **Ledger integrity pass** (§ below). Gate = CLEAN before drafting.
6. **Prose style:** defaults to `llm` (model-fluent prose), `UNLOCKED`. The style is **set by the writer, not defaulted to a house pack**: an explicit choice via the movement brief or `/style <id>` (`natural` | `cinematic` | `historical` | `llm`) sets the style and `LOCKED` immediately; a still-unlocked style auto-locks after the first movement. Character voice/dialect stays per-card and independent of prose style. Full protocol: [prose.yaml](Mechanics/prose.yaml).

---

## Canonical state

| Layer | File | Role |
|---|---|---|
| Build identity | `Characters/[slug].yaml` | Immutable defaults, voice, wound/gift, motivations, goals, incentives |
| **Durable runtime** | `Characters/[slug]_log.yaml` | Focus, weights, skills, memories, history, relational baselines, goal progress |
| **Live tick** | Snapshot matching `Schemas/psychosomatic_state.json` | Autonomic/affect/arbitration/4-channel for this beat |
| Projection | `Framework/Character_Change_Log.md` | Regenerated human summary |

**Conflict rule:** YAML/JSON state wins; Markdown projections are regenerated from state.

Pipeline owns live ticks and commit mapping. Full protocol: [CognitivePipeline.md](CognitivePipeline.md) §3 and §8.

---

## Ledger integrity pass (pre-session)

1. **Continuity_Ledger:** chapter/movement rows current; prior movement committed.
2. **Character logs:** load latest `snapshot` over card defaults for each on-scene slug.
3. **Gates:**
   - **CLEAN** → proceed to movement brief.
   - **BLOCKED** → resolve ledger lag before prose.

---

## Drafting workflow (per movement brief)

| Step | Operation | Detail |
|:---:|---|---|
| **1** | Query pipeline | Run [CognitivePipeline.md](CognitivePipeline.md) with brief as trigger. Receive 4-channel vector + live snapshot (`polyvagal_mode`, `cognitive_regime`, inner split, mask strain/fracture). |
| **2** | Body precedence | Render somatic cascades (2+ zones) and mask fracture tells **before** or folded into speech/action. Never bracketed `[tell]`. |
| **3** | Dialogue & Mask | Preserve idiolect, clipping, asymmetry, active volition, and counter-inquiry from card `voice.*` + `Says`. In deliberative mode: filter through facade and posture. In reactive mode: render as raw vocal reflex (snap, blunt denial, sharp interruption, stammer, silence). |
| **4** | Internal Monologue | In deliberative mode: express ego rationalization in `Thinks` while action leaks visceral truth. In reactive mode: render `Thinks` as fragmented visceral loops, sensory shock, or cognitive blank. |
| **5** | Style lock | Enforce the locked session style (default `llm` until the writer selects one); no purple prose / AI clichés unless the style allows. |
| **6** | Anti-synthesis | Close paragraphs on sensory fact, raw action, or unanswered dialogue — never interpretive summary. |
| **7** | Hygiene | Apply [rules_index.yaml](rules_index.yaml) hard bans (no system jargon, polyvagal labels, cognitive regimes, or posture enums on page). |
| **8** | Commit | On approval: merge durable fields into `_log.yaml` per pipeline §8; update Continuity_Ledger scene-close body; regenerate Character_Change_Log if needed. |

### Style lock machine
- **Session start:** Style = `llm`, Lock = `UNLOCKED` (never force a house pack by default).
- **Explicit selection** (brief style field or `/style <id>`): set style and `LOCKED` immediately.
- **Auto-lock:** if still `UNLOCKED` after the first movement, lock to the active style.
- `LOCKED` — do not drift mid-movement.
- `UNLOCK` — author command only; then re-`LOCK` at new style.
- Style = `llm` disables natural-prose constraints; Style = `natural` requires [natural_prose.md](natural_prose.md).

### Intimacy & desire handling
Character attraction and desire are output states of the core pipeline ([CognitivePipeline.md](CognitivePipeline.md) §7.1)—never gated by switches or modes. For an intimate movement, verify every participant’s card, then render the character’s chosen stance and intent within the project depiction ceiling using the [adult expression guide](Mechanics/erotica.md).

---

## Hard invariants (drafting)

- **Reactive Primacy & Anti-Sycophancy** — Characters under acute stress or in reactive regime do not calmly concede debates or act as reasonable consensus-seekers. Characters fight, deflect, or withdraw according to their archetype.
- **Active Character Agency & Brief Supremacy** — Character volition governs *how* characters act (actively probing, resisting, advancing personal goals), while the Movement Brief governs *what* narrative milestones occur. Volition creates realistic dramatic friction to reach scene goals without derailing movement completion.
- **Clean manuscript only** during draft output — no CONFIG cards, audit tables, or debug banners in the draft file.
- **100% off-page matrix** — Focus, Bias, Gift, Prism, Realm labels never appear in prose.
- **Card supremacy** — card baseline overrides generic AI tropes; log overrides card for evolved state.
- **Pipeline is the psyche runtime** — do not re-implement wound/gift/realm math inside this file.
- **Modules extend the loop** — register in modules.yaml; never bypass core supremacy.

---

*Loaded for manuscript drafting. Executes on movement briefs.*
