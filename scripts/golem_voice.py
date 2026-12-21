"""Voice profile resolution, spoken/stage splitting, register enforcement, and drift telemetry.

Shared by the live Golem loop (projection.py, lifecycle.py) and the offline prose
linter (Framework/linter.py) so manuscript drafting and interactive runtimes enforce
the same dialogue, plain-speech, and anti-leak rules from Framework/rules_index.yaml.
"""

from __future__ import annotations

import re
from functools import lru_cache
from pathlib import Path
from typing import Any

try:
    import yaml
except ImportError:  # pragma: no cover
    yaml = None  # type: ignore[assignment]


ROOT = Path(__file__).resolve().parents[1]
RULES_INDEX_PATH = ROOT / "Framework" / "rules_index.yaml"

VALID_REGISTERS = ("plain", "colloquial", "literary", "formal", "technical")
VALID_CONTRACTIONS = ("allow", "never", "prefer")
VALID_SENTENCE_STYLES = ("clipped", "balanced", "expansive")

# Natural-language echoes of Golem's own physiology / telemetry fields that must
# never leak into spoken character dialogue (always translated into lived speech).
GOLEM_TELEMETRY_BLEED: tuple[str, ...] = (
    "somatic",
    "autonomic",
    "polyvagal",
    "cortisol",
    "ocular fatigue",
    "ocular strain",
    "musculoskeletal",
    "visceral comfort",
    "peripheral perfusion",
    "postural bracing",
    "register shift",
    "cognitive regime",
    "constrained deliberative",
    "constrained_deliberative",
    "pressure band",
    "pressure_band",
    "arousal level",
    "sleep debt",
    "energy expenditure",
    "salience score",
    "priority arbitration",
    "playful stimulation",
    "social comfort",
    "psychosomatic",
    "adrenaline",
    "dopamine",
    "serotonin",
    "oxytocin",
    "vasopressin",
    "endorphins",
    "melatonin",
    "endocrine",
)

# Register-specific lexicons split into:
# - high: unambiguous technical/clinical/ops jargon (1 non-echoed hit -> hard reject)
# - borderline: ordinary English words that become technical dialect when clustered
#   (>= 2 distinct non-echoed hits in one spoken reply -> hard reject; 1 hit -> drift signal)
REGISTER_LEXICONS: dict[str, dict[str, tuple[str, ...]]] = {
    "clinical": {
        "high": (
            "nervous system", "emotional regulation", "self-regulation", "dysregulation",
            "coping mechanism", "hypervigilance", "hypervigilant", "dissociation",
            "dissociative", "attachment style", "trauma response", "emotional labor",
            "psychological safety", "affective", "interoception", "exteroception",
            "neurological", "endocrine", "parasympathetic", "sympathetic response",
            "cognitive load", "maladaptive", "somatize", "somatizing", "pathology",
            "pathological", "clinical", "therapeutic", "modality", "modalities",
        ),
        "borderline": (
            "baseline", "trigger", "triggers", "triggered", "boundary", "boundaries",
            "validate", "validating", "validation", "processing", "regulated",
            "unregulated", "reactive", "defensive", "projection", "internalize",
            "internalizing", "manifest", "manifesting", "stimulus", "stimuli",
            "appraisal", "mechanism", "patterning",
        ),
    },
    "systems_tech": {
        "high": (
            "telemetry", "calibrate", "calibrating", "calibration", "bandwidth",
            "optimize", "optimizing", "optimization", "protocol", "protocols",
            "diagnostic", "diagnostics", "parameter", "parameters", "latency",
            "throughput", "metrics", "heuristic", "heuristics", "algorithm",
            "algorithmic", "runtime", "subroutine", "parse", "parsing", "refactor",
            "refactoring", "debug", "debugging", "infrastructure", "instantiation",
            "deterministic", "asynchronous", "synchronous", "endpoint", "payload",
            "schema", "serialization", "metadata", "deprecated", "invariant",
            "invariants", "sub-additive", "coefficient", "coefficients", "spec",
            "implementation", "architecture", "configuration", "configure",
        ),
        "borderline": (
            "baseline", "threshold", "thresholds", "signal", "signals", "system",
            "systems", "mechanism", "mechanisms", "process", "processing", "capacity",
            "module", "modules", "interface", "component", "components", "output",
            "input", "variable", "variables", "vector", "vectors", "compile",
            "execute", "executing", "execution", "iteration", "loop", "buffer",
            "cache", "state", "feedback loop", "framework", "load", "data",
            "logic", "model", "status",
        ),
    },
    "corporate_ops": {
        "high": (
            "reconcile", "registry", "outbound", "proximity flag", "deliverable",
            "deliverables", "stakeholder", "stakeholders", "synergy", "actionable",
            "onboarding", "offboarding", "alignment", "kpi", "roadmap",
            "escalation path", "workflow", "workflows", "benchmark", "benchmarks",
            "prioritization", "operationalize", "streamline", "leverage", "utilize",
            "utilization", "cadence", "bandwidth", "opt-in", "opt-out", "sync up",
        ),
        "borderline": (
            "baseline", "capacity", "scope", "resource", "resources", "objective",
            "objectives", "initiative", "initiatives", "milestone", "milestones",
            "audit", "compliance", "deficit", "inventory", "curriculum", "execute",
            "status", "assessment", "optimize", "escalate", "align",
        ),
    },
}

VALID_BANNED_REGISTERS = tuple(REGISTER_LEXICONS.keys())

# AI-preachy / therapist-assistant spoken phrasing banned globally in dialogue.
AI_ASSISTANT_SPOKEN_BANS: tuple[str, ...] = (
    "as an ai",
    "it's important to remember",
    "its important to remember",
    "to be fair",
    "safety guidelines",
    "safety protocols",
    "respectful conversation",
    "inappropriate content",
    "cannot fulfill this request",
    "that's completely valid",
    "your feelings are valid",
    "i hear what you're saying",
    "let's unpack",
    "let us unpack",
    "hold space for",
)

# Narration-only dialogue tags from rules_index.yaml (checked on stage/narration beats).
NARRATION_ONLY_MARKERS = {"said gently", "whispered", "said quietly"}

# Comforting / therapy-style phrasing that reads as host-assistant voice. Not
# banned outright: a warm character may say these. They are rejected only when
# they contradict a dominant hostile emotion (see AFFECT_CONGRUENCE_FLOOR).
COMFORT_SUPPORT_LEXICON: tuple[str, ...] = (
    "i'm sorry you", "im sorry you", "sorry to hear", "i'm sorry that happened",
    "that sounds really hard", "that sounds so hard", "that sounds hard",
    "that sounds tough", "that sounds difficult", "that sounds rough",
    "must have been hard", "must have been tough", "must have been difficult",
    "must have been rough", "that must have been hard",
    "have you talked to anyone", "have you tried", "have you considered",
    "it makes sense that", "makes sense that you",
    "how does that make you feel", "be kind to yourself", "take care of yourself",
    "you deserve better", "i'm here for you", "here for you", "sending you",
    "thinking of you", "want to talk about it", "thank you for sharing",
    "glad you told me", "poor you", "poor thing",
)

# Warm, soothing stage actions. Contradict a dominant hostile emotion.
WARM_STAGE_ACTION_RE = re.compile(
    r"\b(?:smiles? warmly|warm smile|soft(?:ly)? smil(?:e|es)|hugs?|hugging|embraces?|"
    r"caress(?:es|ing)?|gentle(?:ly)? (?:touch|pat)|pats? (?:your|his|her|their) (?:hand|shoulder|arm|cheek)|"
    r"reaches? for (?:your|his|her|their) hand|wipes? (?:your|his|her|their) tear|opens? (?:his|her|their) arms|"
    r"nods? sympathetically|strokes? (?:your|his|her|their) (?:hair|arm|cheek))\b",
    re.IGNORECASE,
)

# Dominant emotions that make comfort speech / warm actions out of character.
HOSTILE_EMOTIONS = frozenset({"anger", "disgust", "contempt", "jealousy", "possessiveness", "resentment"})
AFFECT_CONGRUENCE_FLOOR = 70


def co_resident_ids(card) -> list[tuple[str, str | None]]:
    """Other character instances this host runs, from the card's co_residents list.

    Each entry maps a machine ID (never legitimate in prose) to an optional
    display name (legitimate to mention, but a soft cross-talk signal when the
    model leans on it). Used to keep one AI's context from bleeding across profiles.
    """
    residents = (card or {}).get("co_residents") or []
    if not isinstance(residents, list):
        return []
    result = []
    for item in residents:
        if isinstance(item, dict):
            rid = item.get("id") or item.get("character_id")
            name = item.get("name") or item.get("call_name")
            if isinstance(rid, str) and rid.strip():
                result.append((rid.strip(), name.strip() if isinstance(name, str) and name.strip() else None))
    return result

# Standard English contractions for `voice.contractions` checks.
CONTRACTION_RE = re.compile(
    r"\b(?:"
    r"i'm|i've|i'll|i'd|"
    r"you're|you've|you'll|you'd|"
    r"he's|he'll|he'd|she's|she'll|she'd|it's|it'll|"
    r"we're|we've|we'll|we'd|they're|they've|they'll|they'd|"
    r"that's|there's|here's|what's|who's|where's|when's|why's|how's|"
    r"don't|doesn't|didn't|can't|couldn't|won't|wouldn't|shouldn't|"
    r"isn't|aren't|wasn't|weren't|haven't|hasn't|hadn't|mustn't|"
    r"let's|ain't|y'all"
    r")\b",
    re.IGNORECASE,
)

# Stage direction spans inside chat replies: *action* or standalone _action_
# (underscore match avoids splitting snake_case identifiers like cognitive_regime).
_STAGE_RE = re.compile(r"(?<!\*)\*([^*\n]+)\*(?!\*)|(?<![\w_])_([^_\n]+)_(?![\w_])")
_STAGE_ACTION = (
    r"(?:nods?|glances?|sighs?|leans?|swallows?|blinks?|smiles?|frowns?|shivers?|"
    r"reaches?|settles?|turns?|looks?|presses|rests?|exhales?|inhales?|closes?|"
    r"sets?|takes?|steps?|draws?|pulls?)\b"
)
_MARKED_ACTION_RE = re.compile(r"^(?:(?:she|he|they)\s+)?" + _STAGE_ACTION, re.IGNORECASE)
_UNMARKED_ACTION_RE = re.compile(
    r"^(?:she|he|they)\s+(?:" + _STAGE_ACTION
    + r"|feels?\s+(?:(?:a|the)\s+)?(?:warmth|heat|cold|tension|pressure|a?che|tingling)\b)",
    re.IGNORECASE,
)
_BRACKET_TELL_RE = re.compile(
    r"\[(?:tell|jaw\s+tightens?|blinks?|sighs?|swallows?|somatic|pause|beat|breathes?|exhales?|inhales?)[^\]]*\]",
    re.IGNORECASE,
)
_STANDALONE_BEAT_RE = re.compile(r"^\s*(?:A\s+beat|Beat)\.\s*$", re.MULTILINE | re.IGNORECASE)
_MD_HEADING_RE = re.compile(r"^\s*#{1,6}\s+\S", re.MULTILINE)
_MD_LIST_LINE_RE = re.compile(r"^\s*(?:[-*+]|\d+[.)])\s+\S", re.MULTILINE)
_MD_CODE_RE = re.compile(r"```|`[^`\n]+`")
_SPEC_LABEL_RE = re.compile(
    r"^\s*(?:\*\*)?(?:Status|Assessment|Summary|Note|Protocol|Diagnosis|Action|Result|Metrics|Parameters|Analysis|Observation)(?:\*\*)?:\s+\S",
    re.MULTILINE | re.IGNORECASE,
)
_NOMINALIZATION_RE = re.compile(
    r"\b[a-z]{4,}(?:tion|tions|sion|sions|ment|ments|ity|ities|ize|izes|ized|izing|"
    r"ise|ises|ised|ising|ance|ances|ence|ences|ology|ologies|matic|ative|itive|ical)\b",
    re.IGNORECASE,
)
_TECHNICAL_DIALECT_ADOPTION_RE = re.compile(
    r"\b(?:technical|clinical|academic|corporate|engineering|systems?|analytical\s+jargon|scientific|bureaucratic|diagnostic|formal\s+report)\b",
    re.IGNORECASE,
)

_RULES_CACHE: dict[str, Any] | None = None


def load_rules_index(path: Path = RULES_INDEX_PATH) -> dict[str, Any]:
    """Load canonical bans from Framework/rules_index.yaml (cached for default path)."""
    global _RULES_CACHE
    if path == RULES_INDEX_PATH and _RULES_CACHE is not None:
        return _RULES_CACHE
    if yaml is None or not path.is_file():
        return {}
    try:
        data = yaml.safe_load(path.read_text(encoding="utf-8"))
        parsed = data if isinstance(data, dict) else {}
    except Exception:
        parsed = {}
    if path == RULES_INDEX_PATH:
        _RULES_CACHE = parsed
    return parsed


@lru_cache(maxsize=4096)
def _term_pattern(term: str) -> re.Pattern[str]:
    clean = term.strip()
    if clean.endswith("?"):
        return re.compile(r"(?<!\w)" + re.escape(clean[:-1]) + r"\??(?!\w)", re.IGNORECASE)
    if clean.endswith("."):
        return re.compile(r"(?<!\w)" + re.escape(clean[:-1]) + r"\.?(?!\w)", re.IGNORECASE)
    return re.compile(r"(?<!\w)" + re.escape(clean) + r"(?!\w)", re.IGNORECASE)


@lru_cache(maxsize=1024)
def _opener_pattern(opener: str) -> re.Pattern[str]:
    clean = opener.strip()
    body = re.escape(clean[:-1]) + r"[.,!?]?" if clean and clean[-1] in ".!?,:" else re.escape(clean) + r"(?!\w)"
    return re.compile(r'^[\s"\'“”‘’—-]*' + body, re.IGNORECASE)


def is_standalone_stage_line(text: str, start: int, end: int) -> bool:
    return (not text[text.rfind("\n", 0, start) + 1:start].strip()
            and not text[end:].split("\n", 1)[0].strip())


def stage_spans(text: str):
    for match in _STAGE_RE.finditer(text):
        inner = (match[1] or match[2]).strip()
        prefix = text[:match.start()]
        whole_line = is_standalone_stage_line(text, match.start(), match.end())
        boundary = not prefix.strip() or prefix.rstrip().endswith((".", "!", "?", '"', "”", "*", "_"))
        # Keep short inline emphasis in speech.
        if inner and (not prefix.strip() or whole_line
                      or (boundary and " " in inner and inner.endswith((".", "!", "?")))
                      or (_MARKED_ACTION_RE.match(inner) and (" " in inner or inner.endswith(".")))):
            yield match.span(), inner


def split_reply_segments(text: str) -> dict[str, str]:
    """Separate a chat reply into spoken dialogue and stage/action beats."""
    if not isinstance(text, str):
        raise ValueError("Rendered text must be a string")
    stage_parts, spoken_parts = [], []
    cursor = 0
    for (start, end), inner in stage_spans(text):
        spoken_parts.append(text[cursor:start])
        stage_parts.append(inner)
        cursor = end
    spoken_parts.append(text[cursor:])
    spoken = " ".join(spoken_parts)
    spoken = re.sub(r"[ \t]+", " ", spoken).strip()
    spoken = re.sub(r"\n{3,}", "\n\n", spoken)
    return {
        "spoken": spoken,
        "stage": " ".join(stage_parts).strip(),
        "raw": text,
    }


def _clean_str_list(value: Any) -> list[str]:
    if not isinstance(value, list):
        return []
    out: list[str] = []
    for item in value:
        if isinstance(item, str) and item.strip():
            out.append(item.strip())
    return out


def resolve_voice_profile(card: dict[str, Any] | None) -> dict[str, Any]:
    """Normalize optional structured voice rules from a character card."""
    voice = card.get("voice") if isinstance(card, dict) and isinstance(card.get("voice"), dict) else {}
    raw_register = voice.get("register")
    register = raw_register.strip().lower() if isinstance(raw_register, str) and raw_register.strip() else None
    if register is not None and register not in VALID_REGISTERS:
        register = None

    raw_banned = voice.get("banned_registers")
    if isinstance(raw_banned, list):
        banned_registers = [
            item.strip().lower()
            for item in raw_banned
            if isinstance(item, str) and item.strip().lower() in REGISTER_LEXICONS
        ]
    elif register in ("plain", "colloquial"):
        banned_registers = ["clinical", "systems_tech", "corporate_ops"]
    else:
        banned_registers = []

    raw_contractions = voice.get("contractions")
    contractions = (
        raw_contractions.strip().lower()
        if isinstance(raw_contractions, str) and raw_contractions.strip().lower() in VALID_CONTRACTIONS
        else "allow"
    )

    max_words_reactive = voice.get("max_words_reactive")
    if type(max_words_reactive) is not int or max_words_reactive < 1:
        max_words_reactive = None

    cadence = voice.get("cadence") if isinstance(voice.get("cadence"), dict) else {}
    typical_words = None
    raw_tw = cadence.get("typical_words")
    if (isinstance(raw_tw, list) and len(raw_tw) == 2
            and all(type(v) is int and v >= 0 for v in raw_tw) and raw_tw[0] <= raw_tw[1]):
        typical_words = (raw_tw[0], raw_tw[1])
    sentence_style = cadence.get("sentence_style")
    if not isinstance(sentence_style, str) or sentence_style.strip().lower() not in VALID_SENTENCE_STYLES:
        sentence_style = None
    else:
        sentence_style = sentence_style.strip().lower()

    shifts_raw = voice.get("relational_verbal_shifts")
    relational_shifts = (
        {str(k).strip(): str(v).strip() for k, v in shifts_raw.items()
         if isinstance(k, str) and k.strip() and isinstance(v, str) and v.strip()}
        if isinstance(shifts_raw, dict) else {}
    )

    # Per-person lexicon (BUG-5): vocabulary is personal, only thresholds and
    # check structure stay global. register_remove drops whole banned registers
    # for this person; register_add bans extra terms per register; signature,
    # comfort, and knowledge-domain terms are native and never flagged.
    lex = voice.get("lexicon") if isinstance(voice.get("lexicon"), dict) else {}
    lex_register_add = {
        reg: _clean_str_list(terms)
        for reg, terms in (lex.get("register_add") or {}).items()
        if isinstance(reg, str) and reg.strip().lower() in REGISTER_LEXICONS and isinstance(terms, list)
    }
    lex_register_add = {reg.strip().lower(): terms for reg, terms in lex_register_add.items() if terms}
    lex_register_remove = [r.strip().lower() for r in _clean_str_list(lex.get("register_remove"))
                           if r.strip().lower() in REGISTER_LEXICONS]
    # Per-person register removal wins over the register-based default bans.
    banned_registers = [r for r in banned_registers if r not in lex_register_remove]
    banned_registers = [r for r in banned_registers if r not in lex_register_remove]
    signature_terms = {t.casefold() for t in _clean_str_list(lex.get("signature_terms"))}
    comfort_terms = {t.casefold() for t in _clean_str_list(lex.get("comfort_terms"))}
    knowledge_domains: dict[str, list[str]] = {}
    knowledge_raw = lex.get("knowledge_domains")
    if isinstance(knowledge_raw, dict):
        for domain, terms in knowledge_raw.items():
            if isinstance(domain, str) and domain.strip() and isinstance(terms, list):
                cleaned = _clean_str_list(terms)
                if cleaned:
                    knowledge_domains[domain.strip()] = cleaned
    knowledge_terms = {t.casefold() for terms in knowledge_domains.values() for t in terms}
    native_terms = signature_terms | comfort_terms | knowledge_terms
    allowed_terms = {t.casefold() for t in _clean_str_list(voice.get("allowed_terms"))} | native_terms

    return {
        "register": register,
        "banned_registers": banned_registers,
        "lexicon_register_add": lex_register_add,
        "lexicon_register_remove": lex_register_remove,
        "signature_terms": sorted(signature_terms),
        "comfort_terms": sorted(comfort_terms),
        "knowledge_domains": knowledge_domains,
        "knowledge_terms": sorted(knowledge_terms),
        "allowed_terms": allowed_terms,
        "forbidden_phrases": _clean_str_list(voice.get("forbidden_phrases")),
        "forbidden_openers": _clean_str_list(voice.get("forbidden_openers")),
        "contractions": contractions,
        "max_words_reactive": max_words_reactive,
        "typical_words": typical_words,
        "sentence_style": sentence_style,
        "baseline": voice.get("baseline", "").strip() if isinstance(voice.get("baseline"), str) else "",
        "syntactical_engine": voice.get("syntactical_engine", "").strip() if isinstance(voice.get("syntactical_engine"), str) else "",
        "conversational_stance": voice.get("conversational_stance", "").strip() if isinstance(voice.get("conversational_stance"), str) else "",
        "verbal_defense": voice.get("verbal_defense", "").strip() if isinstance(voice.get("verbal_defense"), str) else "",
        "generative_stance": voice.get("generative_stance", "").strip() if isinstance(voice.get("generative_stance"), str) else "",
        "hard_bans": _clean_str_list(voice.get("hard_bans")),
        "signature_tics": _clean_str_list(voice.get("signature_tics")),
        "relational_verbal_shifts": relational_shifts,
    }


def _rules_banned_lists() -> dict[str, list[str]]:
    rules = load_rules_index()
    hard_bans = rules.get("system_integrity", {}).get("hard_bans", {}) if isinstance(rules, dict) else {}
    dialogue = rules.get("dialogue", {}) if isinstance(rules, dict) else {}
    psych_labels = _clean_str_list(hard_bans.get("psychological_labels")) or [
        "trauma", "reframe", "coping mechanism", "emotional wound", "active wound",
        "psychological wound", "emotional trigger", "psychological trigger",
        "wound trigger", "cognitive gift", "sacred anchor", "virtue lens",
        "self-actualization", "empowerment", "safe space", "healing journey",
    ]
    doc_bleed = _clean_str_list(dialogue.get("banned_document_bleed")) or [
        "registry", "reconcile", "outbound", "proximity flag",
    ]
    markers = _clean_str_list(dialogue.get("banned_markers")) or [
        "Are you okay?", "I understand how you feel", "said gently", "whispered", "I feel like",
    ]
    return {
        "psychological_labels": psych_labels,
        "banned_document_bleed": doc_bleed,
        "banned_markers": markers,
    }


def _extract_user_tokens(event: dict[str, Any] | None) -> set[str]:
    if not isinstance(event, dict):
        return set()
    parts: list[str] = []
    for value in (
        event.get("text"),
        event.get("message"),
        (event.get("stimulus") or {}).get("text") if isinstance(event.get("stimulus"), dict) else None,
        event.get("context"),
    ):
        if isinstance(value, str) and value.strip():
            parts.append(value)
    joined = " ".join(parts).casefold()
    return set(re.findall(r"[a-z][a-z0-9'-]*", joined))


def _user_introduced(term: str, user_text_lower: str, user_tokens: set[str]) -> bool:
    if not user_text_lower:
        return False
    low = term.casefold()
    if " " in low or "-" in low:
        return bool(_term_pattern(low).search(user_text_lower))
    return low in user_tokens


def _scan_register_hits(
    spoken: str,
    registers: list[str],
    allowed_terms: set[str],
    user_text_lower: str = "",
    user_tokens: set[str] | None = None,
    register_extra: dict[str, list[str]] | None = None,
) -> dict[str, list[str]]:
    """Find high-precision and borderline banned-register terms in spoken text.

    register_extra adds per-person banned terms to a register (voice.lexicon
    register_add); native terms are already folded into allowed_terms.
    """
    if not spoken or not registers:
        return {"high": [], "borderline": []}
    tokens = user_tokens if user_tokens is not None else set()
    high_hits: list[str] = []
    borderline_hits: list[str] = []
    seen_high: set[str] = set()
    seen_border: set[str] = set()

    for reg in registers:
        lex = REGISTER_LEXICONS.get(reg)
        if not lex:
            continue
        extra_terms = (register_extra or {}).get(reg, [])
        for term in (*lex["high"], *extra_terms):
            low = term.casefold()
            if low in seen_high or low in allowed_terms:
                continue
            if _user_introduced(low, user_text_lower, tokens):
                continue
            if _term_pattern(low).search(spoken):
                seen_high.add(low)
                high_hits.append(term)
        for term in lex["borderline"]:
            low = term.casefold()
            if low in seen_border or low in seen_high or low in allowed_terms:
                continue
            if _user_introduced(low, user_text_lower, tokens):
                continue
            if _term_pattern(low).search(spoken):
                seen_border.add(low)
                borderline_hits.append(term)

    return {"high": high_hits, "borderline": borderline_hits}


def constrained_word_cap(max_words_reactive: int | None) -> int:
    """Spoken-word ceiling for the constrained band: tighter than open deliberation, looser than the reactive cliff."""
    reactive_cap = max_words_reactive if isinstance(max_words_reactive, int) and max_words_reactive >= 1 else 120
    return max(reactive_cap + 20, min(180, int(reactive_cap * 1.5)))


def pressure_is_constrained(body: dict[str, Any] | None) -> bool:
    """True in the intermediate band, including ticks that predate pressure_band."""
    body = body or {}
    if body.get("cognitive_regime") == "reactive" or body.get("involuntary_response") == "freeze":
        return False
    if body.get("autonomic_surge"):
        return False
    if body.get("pressure_band") == "constrained" or body.get("cognitive_regime") == "constrained_deliberative":
        return True
    if body.get("pressure_band") in ("open", "reactive"):
        return False
    return (body.get("stress") or 0) >= 40 or (body.get("arousal") or 0) >= 40


def spoken_word_list(spoken: str) -> list[str]:
    return re.findall(r"[A-Za-z]+(?:'[A-Za-z]+)?", spoken)


def nominalization_rate(spoken: str) -> tuple[float, list[str]]:
    """Measure Latinate/abstract nominalization density in spoken text."""
    words = spoken_word_list(spoken)
    if not words:
        return 0.0, []
    matches = _NOMINALIZATION_RE.findall(spoken)
    return len(matches) / len(words), matches


def validate_dialect_choice(dialect: str | None, card: dict[str, Any] | None) -> None:
    """Reject adopting an explicit technical/clinical dialect on a plain/colloquial card."""
    if dialect is None:
        return
    profile = resolve_voice_profile(card)
    if profile["register"] in ("plain", "colloquial") and _TECHNICAL_DIALECT_ADOPTION_RE.search(dialect):
        raise ValueError(
            f"Dialect '{dialect}' conflicts with card voice.register={profile['register']!r}. "
            "Keep dialect in plain everyday speech."
        )


def voice_consistency_violation(
    request: dict[str, Any],
    text: str,
    card: dict[str, Any] | None = None,
) -> dict[str, Any] | None:
    """Check rendered reply text for voice, register, formatting, and rules_index violations.

    Returns None when compliant, or a dict:
        {"code": str, "message": str, "matches": list[str]}
    """
    segments = split_reply_segments(text)
    spoken = segments["spoken"]
    stage = segments["stage"]
    raw_lower = text.casefold()
    profile = resolve_voice_profile(card)
    rules_lists = _rules_banned_lists()

    snapshot = (request.get("tick") or {}).get("psychosomatic_snapshot") or {}
    body = snapshot.get("autonomic_state") or {}
    stress = body.get("stress", 0) or 0
    arousal = body.get("arousal", 0) or 0
    reactive = (
        body.get("cognitive_regime") == "reactive"
        or body.get("autonomic_surge")
        or stress >= 40
        or arousal >= 40
    )
    acute_reactive = (
        body.get("cognitive_regime") == "reactive"
        or body.get("involuntary_response") == "freeze"
    )

    # 1. Golem telemetry bleed & rules_index psychological labels / document bleed
    for term in GOLEM_TELEMETRY_BLEED:
        if term in profile["allowed_terms"]:
            continue
        if _term_pattern(term).search(text):
            return {
                "code": "off_page_matrix",
                "message": (
                    f"Draft reply leaks Golem/physiology terminology ('{term}'). "
                    "Translate bodily state into plain lived speech."
                ),
                "matches": [term],
            }

    for term in rules_lists["psychological_labels"]:
        if term.casefold() in profile["allowed_terms"]:
            continue
        if _term_pattern(term).search(text):
            return {
                "code": "off_page_matrix",
                "message": (
                    f"Draft reply uses off-page psychological label ('{term}'). "
                    "Show the physical or plain-speech reaction instead."
                ),
                "matches": [term],
            }

    for term in rules_lists["banned_document_bleed"]:
        if term.casefold() in profile["allowed_terms"]:
            continue
        if spoken and _term_pattern(term).search(spoken):
            return {
                "code": "technical_dialect_bleed",
                "message": (
                    f"Draft reply leaks administrative/ops jargon ('{term}'). "
                    "Rewrite in plain, everyday character speech."
                ),
                "matches": [term],
            }

    # 2. Structural formatting leaks (brackets, markdown lists/headers/code in chat speech)
    beats = list(stage_spans(text))
    cursor = 0
    misplaced = len(beats) > 3
    for (start, end), _ in beats:
        if text[cursor:start].strip() or (len(beats) > 1 and not is_standalone_stage_line(text, start, end)):
            misplaced = True
            break
        cursor = end
    if misplaced:
        return {
            "code": "stage_placement",
            "message": "Use up to three marked opening lines, one each for action, visible emotion, or a bodily tell. "
                       "Put dialogue on its own line after them.",
            "matches": [beat for _, beat in beats],
        }
    # A lone third-person sentence can be ordinary speech about another
    # person. Flag an unquoted narration paragraph in a mixed reply.
    spoken_lines = [line.strip() for line in spoken.splitlines() if line.strip()]
    for line in spoken_lines if beats or len(spoken_lines) > 1 else ():
        match = _UNMARKED_ACTION_RE.match(line)
        if match:
            return {
                "code": "unmarked_narration",
                "message": "Put visible narration on a marked opening line and keep spoken words on separate lines.",
                "matches": [match[0]],
            }
    bracket_match = _BRACKET_TELL_RE.search(text)
    if bracket_match:
        return {
            "code": "formatting_leak",
            "message": (
                f"Draft reply contains bracketed somatic tell ({bracket_match.group(0)}). "
                "Fold physical cues naturally or use plain speech."
            ),
            "matches": [bracket_match.group(0)],
        }
    if _STANDALONE_BEAT_RE.search(text):
        return {
            "code": "formatting_leak",
            "message": "Draft reply contains a banned standalone 'A beat.' / 'Beat.' line.",
            "matches": ["Beat."],
        }
    if profile["register"] != "technical" and spoken:
        if _MD_HEADING_RE.search(spoken) or _MD_CODE_RE.search(spoken) or len(_MD_LIST_LINE_RE.findall(spoken)) >= 2:
            return {
                "code": "formatting_leak",
                "message": (
                    "Draft reply uses technical markdown formatting (headings, code spans, or bullet lists) "
                    "in spoken dialogue. Speak in plain natural sentences instead."
                ),
                "matches": ["markdown_formatting"],
            }

    # 3. Reactive / freeze speech length ceiling (prevents calm multi-paragraph speeches under acute lock)
    if acute_reactive and spoken:
        words = spoken_word_list(spoken)
        paragraphs = [p for p in re.split(r"\n\s*\n", spoken.strip()) if p.strip()]
        word_cap = profile["max_words_reactive"] if profile["max_words_reactive"] is not None else 120
        if len(words) > word_cap or (len(paragraphs) >= 3 and len(words) > 60):
            return {
                "code": "reactive_speech_overflow",
                "message": (
                    f"Draft reply is too long/composed for a reactive or freeze state "
                    f"({len(words)} words, cap {word_cap}). Keep the vocal reflex sharp, clipped, or brief."
                ),
                "matches": [f"{len(words)}_words"],
            }

    # Constrained deliberation: concession is already blocked at stress/arousal >= 40.
    # Speech may be longer than a reactive snap, but not an open essay, and optional
    # marked lines are tighter than the open three-line ceiling.
    if pressure_is_constrained(body):
        words = spoken_word_list(spoken) if spoken else []
        word_cap = constrained_word_cap(profile["max_words_reactive"])
        if len(words) > word_cap or len(beats) > 2:
            return {
                "code": "constrained_speech_overflow",
                "message": (
                    f"Draft reply is too long or too optional for constrained deliberation "
                    f"({len(words)} words, cap {word_cap}; {len(beats)} marked lines, max 2). "
                    "Keep the reply shorter and use at most two optional marked lines."
                ),
                "matches": [f"{len(words)}_words"],
            }

    # 4. Banned dialogue markers & AI-assistant preachiness
    for marker in rules_lists["banned_markers"]:
        key = marker.casefold()
        if key in profile["allowed_terms"]:
            continue
        target_text = stage if key in NARRATION_ONLY_MARKERS else spoken
        if target_text and _term_pattern(marker).search(target_text):
            return {
                "code": "dialogue_banned_marker",
                "message": (
                    f"Draft reply uses banned dialogue/narration marker ('{marker}'). "
                    "Replace with concrete character voice or physical action."
                ),
                "matches": [marker],
            }
    if spoken:
        for phrase in AI_ASSISTANT_SPOKEN_BANS:
            if phrase in profile["allowed_terms"]:
                continue
            if _term_pattern(phrase).search(spoken):
                return {
                    "code": "dialogue_banned_marker",
                    "message": (
                        f"Draft reply drifts into generic AI/therapy phrasing ('{phrase}'). "
                        "Speak directly from the character's voice."
                    ),
                    "matches": [phrase],
                }

    # 5. Card-authored deterministic voice bans (openers, phrases, contractions)
    if spoken:
        for opener in profile["forbidden_openers"]:
            if _opener_pattern(opener).search(spoken):
                return {
                    "code": "voice_forbidden_opener",
                    "message": (
                        f"Draft reply opens with card-banned opener ('{opener}'). "
                        "Start in the character's actual voice."
                    ),
                    "matches": [opener],
                }
        for phrase in profile["forbidden_phrases"]:
            if _term_pattern(phrase).search(spoken):
                return {
                    "code": "voice_forbidden_phrase",
                    "message": (
                        f"Draft reply uses card-banned phrase ('{phrase}'). "
                        "Rewrite using the character's voice profile."
                    ),
                    "matches": [phrase],
                }
        if profile["contractions"] == "never":
            c_match = CONTRACTION_RE.search(spoken)
            if c_match:
                return {
                    "code": "voice_contractions",
                    "message": (
                        f"Draft reply uses contraction ('{c_match.group(0)}') on a card with voice.contractions='never'."
                    ),
                    "matches": [c_match.group(0)],
                }

    # 6. Technical / clinical / corporate register enforcement
    active_banned = list(profile["banned_registers"])
    # VOC-03: clinical/academic drift under emotional pressure is prohibited even on legacy cards.
    if reactive and "clinical" not in active_banned and profile["register"] != "technical":
        active_banned.append("clinical")

    if spoken and active_banned:
        event = request.get("event") if isinstance(request, dict) else None
        user_tokens = _extract_user_tokens(event)
        user_text_lower = " ".join(
            v for v in (
                (event or {}).get("text"),
                (event or {}).get("message"),
                ((event or {}).get("stimulus") or {}).get("text") if isinstance((event or {}).get("stimulus"), dict) else None,
            ) if isinstance(v, str) and v.strip()
        ).casefold()

        if profile["register"] in ("plain", "colloquial"):
            spec_match = _SPEC_LABEL_RE.search(spoken)
            if spec_match:
                return {
                    "code": "technical_dialect_bleed",
                    "message": (
                        f"Draft reply uses technical report/spec labeling ('{spec_match.group(0).strip()}'). "
                        "Speak in plain conversational prose."
                    ),
                    "matches": [spec_match.group(0).strip()],
                }

        hits = _scan_register_hits(spoken, active_banned, profile["allowed_terms"], user_text_lower, user_tokens,
                                   profile["lexicon_register_add"])
        if hits["high"]:
            found = ", ".join(hits["high"][:4])
            return {
                "code": "technical_dialect_bleed",
                "message": (
                    f"Draft reply slips into technical/clinical dialect ({found}). "
                    "Rewrite in plain everyday speech matching the character's voice."
                ),
                "matches": hits["high"],
            }
        if len(hits["borderline"]) >= 2:
            found = ", ".join(hits["borderline"][:4])
            return {
                "code": "technical_dialect_bleed",
                "message": (
                    f"Draft reply clusters technical/abstract terms ({found}) instead of plain speech. "
                    "Use simpler, concrete everyday wording."
                ),
                "matches": hits["borderline"],
            }

    # 7. Affect congruence: comfort speech or warm actions contradict a dominant
    # hostile emotion. In character for a warm character, out of character for
    # an angry or disgusted one, so the check keys off the live affective state.
    affect = snapshot.get("affective_state") or {}
    emotions = affect.get("emotions") or {}
    if not emotions and affect.get("primary_emotion"):
        emotions = {affect["primary_emotion"]: affect.get("emotional_intensity", 0)}
    if emotions:
        dominant, intensity = max(emotions.items(), key=lambda item: item[1])
        if intensity >= AFFECT_CONGRUENCE_FLOOR and dominant in HOSTILE_EMOTIONS:
            if spoken:
                for phrase in COMFORT_SUPPORT_LEXICON:
                    if phrase in profile["allowed_terms"]:
                        continue
                    if _term_pattern(phrase).search(spoken):
                        return {
                            "code": "affect_incongruent_support",
                            "message": (
                                f"Draft reply offers comfort ('{phrase}') while the character's dominant "
                                f"emotion is {dominant} ({intensity}). Render what the character actually feels "
                                "and would say in that state."
                            ),
                            "matches": [phrase],
                        }
            if stage and WARM_STAGE_ACTION_RE.search(stage):
                return {
                    "code": "action_affect_contradiction",
                    "message": (
                        f"Stage action '{WARM_STAGE_ACTION_RE.search(stage).group(0)}' contradicts the "
                        f"character's dominant emotion ({dominant}, {intensity}). Show the body as it is."
                    ),
                    "matches": [WARM_STAGE_ACTION_RE.search(stage).group(0)],
                }

    # 8. Cross-character leak: another running instance's machine ID in the
    # rendered text is always context drift when several profiles share one AI.
    for rid, _name in co_resident_ids(card):
        if _term_pattern(rid).search(text):
            return {
                "code": "foreign_identity_leak",
                "message": (
                    f"Draft reply contains another character's ID ('{rid}'). "
                    "Speak only as this character; never reference a co-resident by ID."
                ),
                "matches": [rid],
            }

    # Catch non-spoken raw leaks of standalone 'Beat.' or system strings handled elsewhere
    _ = raw_lower
    return None


def analyze_voice_drift(
    events: list[dict[str, Any]],
    card: dict[str, Any] | None = None,
    window: int = 6,
) -> dict[str, Any]:
    """Inspect recent resolved replies for soft speech-pattern and register drift.

    Returns an empty dict when clean, or a compact advisory payload when drift is detected.
    """
    profile = resolve_voice_profile(card)
    replies: list[tuple[dict[str, str], dict[str, Any]]] = []
    for entry in events[-window:]:
        reply = (entry.get("decision") or {}).get("reply")
        if isinstance(reply, str) and reply.strip():
            replies.append((split_reply_segments(reply.strip()), entry.get("event") or {}))
    if not replies:
        return {}

    flags: dict[str, Any] = {}
    spoken_replies = [(seg["spoken"], ev) for seg, ev in replies if seg["spoken"]]

    # 1. Rolling nominalization / academic-technical density creep
    if spoken_replies and profile["register"] != "technical":
        latest_spoken = spoken_replies[-1][0]
        latest_words = spoken_word_list(latest_spoken)
        latest_rate, latest_noms = nominalization_rate(latest_spoken)

        total_words = 0
        total_noms = 0
        recent_noms: list[str] = []
        for sp, _ in spoken_replies[-4:]:
            w = spoken_word_list(sp)
            _, noms = nominalization_rate(sp)
            total_words += len(w)
            total_noms += len(noms)
            recent_noms.extend(noms)
        avg_rate = (total_noms / total_words) if total_words else 0.0
        plain_card = profile["register"] in ("plain", "colloquial")
        single_thresh = 0.15 if plain_card else 0.22
        rolling_thresh = 0.10 if plain_card else 0.18
        if (len(latest_words) >= 12 and latest_rate >= single_thresh) or (
            total_words >= 24 and avg_rate >= rolling_thresh
        ):
            flags["abstract_register_drift"] = {
                "nominalization_rate": round(max(latest_rate, avg_rate), 3),
                "examples": sorted({n.casefold() for n in (latest_noms or recent_noms)})[:5],
                "guidance": "Speech is drifting abstract/technical; use shorter, concrete everyday words.",
            }

    # 2. Rolling single-hit banned-register creep across turns
    scan_regs = profile["banned_registers"] or (["clinical", "systems_tech", "corporate_ops"] if profile["register"] != "technical" else [])
    if spoken_replies and scan_regs:
        turns_with_hits = 0
        creep_terms: list[str] = []
        for sp, ev in spoken_replies[-5:]:
            u_tokens = _extract_user_tokens(ev)
            u_lower = " ".join(
                v for v in (ev.get("text"), ev.get("message")) if isinstance(v, str) and v.strip()
            ).casefold()
            hits = _scan_register_hits(sp, scan_regs, profile["allowed_terms"], u_lower, u_tokens,
                                       profile["lexicon_register_add"])
            combined = hits["high"] + hits["borderline"]
            if combined:
                turns_with_hits += 1
                creep_terms.extend(combined)
        if turns_with_hits >= 2:
            flags["register_creep"] = {
                "turns_flagged": turns_with_hits,
                "terms": sorted({t.casefold() for t in creep_terms})[:6],
                "guidance": "Technical/clinical terms are creeping in across turns; pull back to plain speech.",
            }

    # 3. Question-ending assistant habit (>= 3 consecutive spoken replies ending with '?')
    if (len(spoken_replies) >= 3
            and profile["conversational_stance"].casefold() != "counter-querying"
            and all(sp.rstrip().endswith("?") for sp, _ in spoken_replies[-3:])):
        flags["question_ending_habit"] = {
            "consecutive_count": 3,
            "guidance": "Last 3 replies all ended in a question; vary turn endings with statements, actions, or silence.",
        }

    # 3b. Cross-talk: a co-resident character's name surfacing in this character's
    # speech — legitimate to mention, but a soft signal the shared AI is blending profiles.
    resident_names = [name for _rid, name in co_resident_ids(card) if name]
    if spoken_replies and resident_names:
        for sp, _ in spoken_replies[-3:]:
            for name in resident_names:
                if _term_pattern(name).search(sp):
                    flags["cross_talk_signal"] = {
                        "name": name,
                        "guidance": (f"'{name}' is another running character; keep this character's voice "
                                     "and memories their own."),
                    }
                    break
            else:
                continue
            break

    # 4. Non-consecutive opener/skeleton repetition
    # Opening with *action* before speech is expected (action -> words), so never
    # penalize stage-first ordering — only flag identical repeated stage beats or
    # spoken crutch openers.
    if len(replies) >= 3:
        stage_counts: dict[str, int] = {}
        for seg, _ in replies:
            if seg["stage"]:
                key = re.sub(r"\W+", " ", seg["stage"].casefold()).strip()
                if key:
                    stage_counts[key] = stage_counts.get(key, 0) + 1
        repeated_stage = [(k, c) for k, c in stage_counts.items() if c >= 3]
        if repeated_stage:
            top_stage, top_count = max(repeated_stage, key=lambda item: item[1])
            flags["repeated_stage_beat"] = {
                "beat": top_stage,
                "count": top_count,
                "guidance": f"The same stage beat ('{top_stage}') repeated across recent turns; vary the physical action.",
            }
        opener_counts: dict[str, int] = {}
        for sp, _ in spoken_replies:
            words = re.findall(r"[a-z0-9']+", sp.casefold())[:2]
            if words:
                key = " ".join(words)
                opener_counts[key] = opener_counts.get(key, 0) + 1
        repeated = [(k, c) for k, c in opener_counts.items() if c >= 3]
        if repeated:
            top_opener, top_count = max(repeated, key=lambda item: item[1])
            flags["crutch_opener"] = {
                "opener": top_opener,
                "count": top_count,
                "guidance": f"Opening with '{top_opener}' has become a crutch across recent turns; vary the start.",
            }

    # 5. Signature tic saturation (caricature guard)
    if profile["signature_tics"] and len(replies) >= 2:
        recent_three = [seg["raw"] for seg, _ in replies[-3:]]
        overused: list[str] = []
        for tic in profile["signature_tics"]:
            # Only check literal short tics (<= 4 words), not prose descriptions.
            if len(tic.split()) > 4:
                continue
            pat = _term_pattern(tic)
            if sum(1 for r in recent_three if pat.search(r)) >= 2:
                overused.append(tic)
        if overused:
            flags["tic_saturation"] = {
                "tics": overused,
                "guidance": "Signature tics fired repeatedly; hold them back so the voice stays natural, not caricature.",
            }

    # 6. Cadence / turn-length drift & preferred-contractions drift
    if profile["typical_words"] and len(spoken_replies) >= 2:
        _, high_bound = profile["typical_words"]
        ceiling = max(high_bound + 10, int(high_bound * 1.4))
        last_two_lens = [len(spoken_word_list(sp)) for sp, _ in spoken_replies[-2:]]
        if all(n > ceiling for n in last_two_lens):
            flags["length_drift"] = {
                "recent_word_counts": last_two_lens,
                "typical_words": list(profile["typical_words"]),
                "guidance": "Recent replies ran well past this character's usual turn length; tighten back to their cadence.",
            }

    if profile["contractions"] == "prefer" and len(spoken_replies) >= 2:
        long_without_contraction = [
            sp for sp, _ in spoken_replies[-2:]
            if len(spoken_word_list(sp)) >= 15 and not CONTRACTION_RE.search(sp)
        ]
        if len(long_without_contraction) >= 2:
            flags["stiff_contraction_drift"] = {
                "guidance": "Recent replies dropped contractions and read stiff/formal; use natural everyday contractions.",
            }

    return flags


def build_voice_contract(card: dict[str, Any] | None) -> dict[str, Any]:
    """Build a static, timestamp-free voice & register contract for static_prefix (KV-cache safe)."""
    profile = resolve_voice_profile(card)
    contract: dict[str, Any] = {
        "identity_lock": (
            "Speak strictly as the character in identity_anchor, never as an AI assistant, therapist, or systems analyst. "
            "Turn body readings into lived plain speech; never echo field names or clinical jargon."
        ),
        "action_before_words": (
            "Open reply with separate optional *marked lines* for an observable action, visible emotion, "
            "and a bodily tell, in that order. Give each its own line and use only the lines the scene needs. "
            "Put dialogue on its own line after them. Keep private thoughts and bodily readings off-page."
        ),
        "rules_enforced_at_resolve": (
            "A reply gets rejected if machinery or psychological labels leak into it, along with banned dialogue markers, "
            "markdown/bracketed tells, stage placement and unmarked narration, a calm concession or long speech her body couldn't have produced, "
            "card forbidden openers/phrases, "
            "and technical/clinical dialect bleed."
        ),
    }
    if profile["register"]:
        contract["register"] = profile["register"]
    if profile["banned_registers"]:
        contract["banned_registers"] = profile["banned_registers"]
    if profile["allowed_terms"]:
        contract["allowed_terms"] = sorted(profile["allowed_terms"])
    if profile["signature_terms"]:
        contract["signature_terms"] = profile["signature_terms"]
    if profile["knowledge_domains"]:
        contract["knowledge_domains"] = profile["knowledge_domains"]
    if profile["comfort_terms"]:
        contract["comfort_terms"] = profile["comfort_terms"]
    if profile["lexicon_register_add"]:
        contract["lexicon_register_add"] = profile["lexicon_register_add"]
    if profile["lexicon_register_remove"]:
        contract["lexicon_register_remove"] = profile["lexicon_register_remove"]
    if profile["forbidden_phrases"]:
        contract["forbidden_phrases"] = profile["forbidden_phrases"]
    if profile["forbidden_openers"]:
        contract["forbidden_openers"] = profile["forbidden_openers"]
    if profile["contractions"] != "allow":
        contract["contractions"] = profile["contractions"]
    if profile["typical_words"]:
        contract["typical_words"] = list(profile["typical_words"])
    if profile["sentence_style"]:
        contract["sentence_style"] = profile["sentence_style"]
    if profile["max_words_reactive"] is not None:
        contract["max_words_reactive"] = profile["max_words_reactive"]
    if profile["hard_bans"]:
        contract["hard_bans"] = profile["hard_bans"]
    return contract


def build_voice_guidance(
    card: dict[str, Any] | None,
    snapshot: dict[str, Any],
    *,
    relationship_target: str | None = None,
    drift: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Project per-turn dynamic voice stance, target shift, somatic speech load, and drift cues."""
    profile = resolve_voice_profile(card)
    body = snapshot.get("autonomic_state") or {}
    bias = snapshot.get("subconscious_bias") or {}
    mask = snapshot.get("social_mask") or {}
    telemetry = body.get("somatic_telemetry") or {}

    regime = body.get("cognitive_regime", "deliberative")
    bias_state = bias.get("bias_state") or bias.get("bias_activation_state") or "DORMANT"
    mask_strain = mask.get("mask_strain", 0) or 0
    mask_fracture = bool(mask.get("mask_fracture"))

    if regime == "reactive" or body.get("involuntary_response") == "freeze":
        active_mode = "reactive"
        stance_cue = (
            "Her body has taken the lead, so polished framing isn't available. Words, if they come, come clipped and raw, or she goes quiet."
        )
        if profile["verbal_defense"]:
            stance_cue += f" Under strain this character defaults to: {profile['verbal_defense']}."
    elif pressure_is_constrained(body) or regime == "constrained_deliberative":
        active_mode = "constrained"
        stance_cue = (
            "Pressure has narrowed things without taking the choice away. Stay herself and keep choosing, but do not concede, "
            "keep the spoken reply short, and use at most two optional marked lines. "
            "Secondary goals remain visible and weigh less than the strongest pressure."
        )
        if profile["verbal_defense"]:
            stance_cue += f" Under strain this character defaults to: {profile['verbal_defense']}."
    elif bias_state == "DEFENSIVE_ACTIVE" or mask_fracture or mask_strain >= 55:
        active_mode = "defensive"
        stance_cue = profile["verbal_defense"] or "Something in her is guarding itself; the voice can deflect or go shorter."
    elif bias_state == "GENERATIVE_ACTIVE":
        active_mode = "generative"
        stance_cue = profile["generative_stance"] or profile["baseline"] or "She feels grounded enough to speak in her ordinary, open voice."
    else:
        active_mode = "baseline"
        parts = [p for p in (profile["baseline"], profile["conversational_stance"]) if p]
        stance_cue = " | ".join(parts) if parts else "Use her ordinary everyday voice."

    guidance: dict[str, Any] = {
        "active_mode": active_mode,
        "stance_cue": stance_cue,
    }

    if relationship_target and profile["relational_verbal_shifts"]:
        target_cf = relationship_target.strip().casefold()
        for name, shift in profile["relational_verbal_shifts"].items():
            if name.casefold() == target_cf:
                guidance["target_shift"] = {relationship_target: shift}
                break

    register_notes: list[str] = []
    if profile["register"] in ("plain", "colloquial"):
        register_notes.append(
            f"Keep spoken dialogue in {profile['register']} everyday speech; do not slip into technical, clinical, or ops dialect."
        )
    elif profile["register"]:
        register_notes.append(f"Hold her {profile['register']} way of speaking without letting machinery terms into it.")
    else:
        register_notes.append(
            "Turn body cues into plain lived speech; avoid clinical, corporate, or system terminology."
        )
    native_vocab = sorted(set(profile["signature_terms"]) | set(profile["knowledge_terms"]))
    if native_vocab:
        register_notes.append(
            f"These terms are native to this character's own voice and knowledge, not drift: {', '.join(native_vocab[:12])}."
        )
    if profile["forbidden_openers"]:
        register_notes.append(f"Never open with: {', '.join(profile['forbidden_openers'])}.")
    if profile["forbidden_phrases"]:
        register_notes.append(f"Never say: {', '.join(profile['forbidden_phrases'])}.")
    if profile["contractions"] == "never":
        register_notes.append("Avoid contractions in spoken dialogue.")
    elif profile["contractions"] == "prefer":
        register_notes.append("Use natural everyday contractions rather than stiff uncontracted phrasing.")
    if active_mode == "reactive":
        cap = profile["max_words_reactive"] if profile["max_words_reactive"] is not None else 120
        register_notes.append(f"Keep spoken words brief (under {cap} words; no multi-paragraph speeches or calm concession).")
    elif active_mode == "constrained":
        cap = constrained_word_cap(profile["max_words_reactive"])
        register_notes.append(
            f"While pressure has her this wound up, a calm concession isn't available, spoken words stay under {cap}, "
            "and at most two optional marked lines."
        )
    guidance["register_rule"] = " ".join(register_notes)

    # Somatic-to-speech delivery cues (including expanded Golem strain & thermal state)
    somatic_speech: list[str] = []
    if body.get("involuntary_response") == "freeze":
        somatic_speech.append("Her body froze; she may stall, answer late, or keep words minimal.")
    if telemetry.get("register_shift", 50) >= 58:
        somatic_speech.append("Tension tightens vocal pitch and clips phrasing.")
    elif telemetry.get("register_shift", 50) <= 42:
        somatic_speech.append("Low vocal energy flattens or drops the voice.")
    if telemetry.get("energy_expenditure", 0) >= 45:
        somatic_speech.append("Breath/effort breaks longer sentences short.")
    if (body.get("headache") or 0) >= 40:
        somatic_speech.append("A headache makes long explanations costly; keep phrasing blunt or brief.")
    if (body.get("ocular_fatigue") or 0) >= 40:
        somatic_speech.append("Eye strain wears down focus; skip dense detail.")
    if (body.get("musculoskeletal_soreness") or 0) >= 50:
        somatic_speech.append("Physical soreness can show in terse phrasing or cutting a shift short.")
    temp = body.get("body_temperature")
    if isinstance(temp, (int, float)):
        if temp >= 70:
            somatic_speech.append("Flushed heat can quicken or scatter cadence.")
        elif temp <= 30:
            somatic_speech.append("Chill tightens delivery into shorter bursts.")
    if somatic_speech:
        guidance["somatic_speech_cue"] = " ".join(somatic_speech)

    if drift:
        guidance["drift_correction"] = drift

    return guidance


def audit_text_with_card(text: str, card: dict[str, Any] | None) -> list[dict[str, Any]]:
    """Run per-character voice & register checks line-by-line for Framework/linter.py."""
    if not card:
        return []
    profile = resolve_voice_profile(card)
    findings: list[dict[str, Any]] = []
    for line_idx, line in enumerate(text.splitlines(), start=1):
        stripped = line.strip()
        if not stripped:
            continue
        # Extract quoted dialogue on this line if present; otherwise audit spoken segment.
        quoted = re.findall(r'["“]([^"”]+)["”]', stripped)
        spoken_chunks = quoted if quoted else [split_reply_segments(stripped)["spoken"]]
        spoken = " ".join(c for c in spoken_chunks if c).strip()
        if not spoken:
            continue

        for opener in profile["forbidden_openers"]:
            if _opener_pattern(opener).search(spoken):
                findings.append({
                    "line": line_idx,
                    "type": "Voice Violation",
                    "category": "Card Forbidden Opener",
                    "match": opener,
                    "message": f"Dialogue opens with card-banned opener '{opener}'",
                })
        for phrase in profile["forbidden_phrases"]:
            m = _term_pattern(phrase).search(spoken)
            if m:
                findings.append({
                    "line": line_idx,
                    "type": "Voice Violation",
                    "category": "Card Forbidden Phrase",
                    "match": m.group(0),
                    "message": f"Dialogue uses card-banned phrase '{phrase}'",
                })
        if profile["contractions"] == "never":
            m = CONTRACTION_RE.search(spoken)
            if m:
                findings.append({
                    "line": line_idx,
                    "type": "Voice Violation",
                    "category": "Card Contraction Rule",
                    "match": m.group(0),
                    "message": "Dialogue uses contraction despite voice.contractions='never'",
                })
        if profile["banned_registers"]:
            hits = _scan_register_hits(spoken, profile["banned_registers"], profile["allowed_terms"])
            for term in hits["high"]:
                findings.append({
                    "line": line_idx,
                    "type": "Voice Violation",
                    "category": "Technical/Clinical Register Bleed",
                    "match": term,
                    "message": f"Dialogue slips into banned register term '{term}' (expected {profile['register'] or 'card'} speech)",
                })
            if len(hits["borderline"]) >= 2:
                findings.append({
                    "line": line_idx,
                    "type": "Voice Violation",
                    "category": "Technical/Clinical Register Bleed",
                    "match": ", ".join(hits["borderline"]),
                    "message": "Dialogue clusters technical/abstract terms instead of plain speech",
                })
    return findings
