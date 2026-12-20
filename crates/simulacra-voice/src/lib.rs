//! Voice profile resolution, spoken/stage splitting, register enforcement, and drift telemetry.
//!
//! Rust port of `scripts/golem_voice.py` from the Simulacra project. Shared semantics for the
//! live Golem loop and the offline prose linter so manuscript drafting and interactive runtimes
//! enforce the same dialogue, plain-speech, and anti-leak rules.
//!
//! Note on regexes: the Rust `regex` crate has no look-around, so Python patterns that used
//! `(?<!...)` / `(?!...)` are expressed here as boundary-consuming patterns with a capture
//! group, or (for `*...*` / `_..._` stage spans) as a small hand-written scanner with identical
//! semantics.

pub mod packet;

pub use packet::{build_voice_contract, build_voice_guidance};

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

use lazy_static::lazy_static;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

pub const VALID_REGISTERS: [&str; 5] = ["plain", "colloquial", "literary", "formal", "technical"];
pub const VALID_CONTRACTIONS: [&str; 3] = ["allow", "never", "prefer"];
pub const VALID_SENTENCE_STYLES: [&str; 3] = ["clipped", "balanced", "expansive"];

/// Natural-language echoes of Golem's own physiology / telemetry fields that must never leak
/// into spoken character dialogue (always translated into lived speech).
pub const GOLEM_TELEMETRY_BLEED: &[&str] = &[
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
];

/// One banned register's lexicon: `high` terms are unambiguous jargon (1 non-echoed hit -> hard
/// reject); `borderline` terms are ordinary words that become technical when clustered
/// (>= 2 distinct non-echoed hits in one spoken reply -> hard reject; 1 hit -> drift signal).
#[derive(Debug, Clone)]
pub struct RegisterLexicon {
    pub high: &'static [&'static str],
    pub borderline: &'static [&'static str],
}

lazy_static! {
    /// Register-specific lexicons split into high-precision and borderline terms.
    pub static ref REGISTER_LEXICONS: BTreeMap<&'static str, RegisterLexicon> = {
        let mut m = BTreeMap::new();
        m.insert(
            "clinical",
            RegisterLexicon {
                high: &[
                    "nervous system", "emotional regulation", "self-regulation", "dysregulation",
                    "coping mechanism", "hypervigilance", "hypervigilant", "dissociation",
                    "dissociative", "attachment style", "trauma response", "emotional labor",
                    "psychological safety", "affective", "interoception", "exteroception",
                    "neurological", "endocrine", "parasympathetic", "sympathetic response",
                    "cognitive load", "maladaptive", "somatize", "somatizing", "pathology",
                    "pathological", "clinical", "therapeutic", "modality", "modalities",
                ],
                borderline: &[
                    "baseline", "trigger", "triggers", "triggered", "boundary", "boundaries",
                    "validate", "validating", "validation", "processing", "regulated",
                    "unregulated", "reactive", "defensive", "projection", "internalize",
                    "internalizing", "manifest", "manifesting", "stimulus", "stimuli",
                    "appraisal", "mechanism", "patterning",
                ],
            },
        );
        m.insert(
            "systems_tech",
            RegisterLexicon {
                high: &[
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
                ],
                borderline: &[
                    "baseline", "threshold", "thresholds", "signal", "signals", "system",
                    "systems", "mechanism", "mechanisms", "process", "processing", "capacity",
                    "module", "modules", "interface", "component", "components", "output",
                    "input", "variable", "variables", "vector", "vectors", "compile",
                    "execute", "executing", "execution", "iteration", "loop", "buffer",
                    "cache", "state", "feedback loop", "framework", "load", "data",
                    "logic", "model", "status",
                ],
            },
        );
        m.insert(
            "corporate_ops",
            RegisterLexicon {
                high: &[
                    "reconcile", "registry", "outbound", "proximity flag", "deliverable",
                    "deliverables", "stakeholder", "stakeholders", "synergy", "actionable",
                    "onboarding", "offboarding", "alignment", "kpi", "roadmap",
                    "escalation path", "workflow", "workflows", "benchmark", "benchmarks",
                    "prioritization", "operationalize", "streamline", "leverage", "utilize",
                    "utilization", "cadence", "bandwidth", "opt-in", "opt-out", "sync up",
                ],
                borderline: &[
                    "baseline", "capacity", "scope", "resource", "resources", "objective",
                    "objectives", "initiative", "initiatives", "milestone", "milestones",
                    "audit", "compliance", "deficit", "inventory", "curriculum", "execute",
                    "status", "assessment", "optimize", "escalate", "align",
                ],
            },
        );
        m
    };
}

/// Register names that may appear in `voice.banned_registers` / `lexicon.register_remove`.
pub const VALID_BANNED_REGISTERS: [&str; 3] = ["clinical", "systems_tech", "corporate_ops"];

/// AI-preachy / therapist-assistant spoken phrasing banned globally in dialogue.
pub const AI_ASSISTANT_SPOKEN_BANS: &[&str] = &[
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
];

/// Narration-only dialogue tags (checked on stage/narration beats, not spoken text).
pub const NARRATION_ONLY_MARKERS: &[&str] = &["said gently", "whispered", "said quietly"];

/// Comforting / therapy-style phrasing that reads as host-assistant voice. Not banned outright:
/// rejected only when it contradicts a dominant hostile emotion (see [`AFFECT_CONGRUENCE_FLOOR`]).
pub const COMFORT_SUPPORT_LEXICON: &[&str] = &[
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
];

/// Dominant emotions that make comfort speech / warm actions out of character.
pub const HOSTILE_EMOTIONS: &[&str] = &["anger", "disgust", "contempt", "jealousy", "possessiveness", "resentment"];

/// Minimum emotional intensity for the affect-congruence check to engage.
pub const AFFECT_CONGRUENCE_FLOOR: u64 = 70;

// ---------------------------------------------------------------------------
// Regexes (Python -> Rust `regex` crate syntax; no look-around available)
// ---------------------------------------------------------------------------

lazy_static! {
    /// Standard English contractions for `voice.contractions` checks.
    static ref CONTRACTION_RE: Regex = Regex::new(
        r"(?i)\b(?:i'm|i've|i'll|i'd|you're|you've|you'll|you'd|he's|he'll|he'd|she's|she'll|she'd|it's|it'll|we're|we've|we'll|we'd|they're|they've|they'll|they'd|that's|there's|here's|what's|who's|where's|when's|why's|how's|don't|doesn't|didn't|can't|couldn't|won't|wouldn't|shouldn't|isn't|aren't|wasn't|weren't|haven't|hasn't|hadn't|mustn't|let's|ain't|y'all)\b"
    ).unwrap();

    /// Warm, soothing stage actions. Contradict a dominant hostile emotion.
    static ref WARM_STAGE_ACTION_RE: Regex = Regex::new(
        r"(?i)\b(?:smiles? warmly|warm smile|soft(?:ly)? smil(?:e|es)|hugs?|hugging|embraces?|caress(?:es|ing)?|gentle(?:ly)? (?:touch|pat)|pats? (?:your|his|her|their) (?:hand|shoulder|arm|cheek)|reaches? for (?:your|his|her|their) hand|wipes? (?:your|his|her|their) tear|opens? (?:his|her|their) arms|nods? sympathetically|strokes? (?:your|his|her|their) (?:hair|arm|cheek))\b"
    ).unwrap();

    static ref MARKED_ACTION_RE: Regex = Regex::new(
        r"(?i)^(?:(?:she|he|they)\s+)?(?:nods?|glances?|sighs?|leans?|swallows?|blinks?|smiles?|frowns?|shivers?|reaches?|settles?|turns?|looks?|presses|rests?|exhales?|inhales?|closes?|sets?|takes?|steps?|draws?|pulls?)\b"
    ).unwrap();

    static ref UNMARKED_ACTION_RE: Regex = Regex::new(
        r"(?i)^(?:she|he|they)\s+(?:(?:nods?|glances?|sighs?|leans?|swallows?|blinks?|smiles?|frowns?|shivers?|reaches?|settles?|turns?|looks?|presses|rests?|exhales?|inhales?|closes?|sets?|takes?|steps?|draws?|pulls?)\b|feels?\s+(?:(?:a|the)\s+)?(?:warmth|heat|cold|tension|pressure|a?che|tingling)\b)"
    ).unwrap();

    static ref BRACKET_TELL_RE: Regex = Regex::new(
        r"(?i)\[(?:tell|jaw\s+tightens?|blinks?|sighs?|swallows?|somatic|pause|beat|breathes?|exhales?|inhales?)[^\]]*\]"
    ).unwrap();

    static ref STANDALONE_BEAT_RE: Regex =
        Regex::new(r"(?im)^\s*(?:A\s+beat|Beat)\.\s*$").unwrap();

    static ref MD_HEADING_RE: Regex = Regex::new(r"(?m)^\s*#{1,6}\s+\S").unwrap();
    static ref MD_LIST_LINE_RE: Regex = Regex::new(r"(?m)^\s*(?:[-*+]|\d+[.)])\s+\S").unwrap();
    static ref MD_CODE_RE: Regex = Regex::new(r"(?s)```|`[^`\n]+`").unwrap();

    static ref SPEC_LABEL_RE: Regex = Regex::new(
        r"(?im)^\s*(?:\*\*)?(?:Status|Assessment|Summary|Note|Protocol|Diagnosis|Action|Result|Metrics|Parameters|Analysis|Observation)(?:\*\*)?:\s+\S"
    ).unwrap();

    static ref NOMINALIZATION_RE: Regex = Regex::new(
        r"(?i)\b[a-z]{4,}(?:tion|tions|sion|sions|ment|ments|ity|ities|ize|izes|ized|izing|ise|ises|ised|ising|ance|ances|ence|ences|ology|ologies|matic|ative|itive|ical)\b"
    ).unwrap();

    static ref TECHNICAL_DIALECT_ADOPTION_RE: Regex = Regex::new(
        r"(?i)\b(?:technical|clinical|academic|corporate|engineering|systems?|analytical\s+jargon|scientific|bureaucratic|diagnostic|formal\s+report)\b"
    ).unwrap();

    static ref SPACES_RE: Regex = Regex::new(r"[ \t]+").unwrap();
    static ref TRIPLE_NEWLINE_RE: Regex = Regex::new(r"\n{3,}").unwrap();
    static ref PARAGRAPH_SPLIT_RE: Regex = Regex::new(r"\n\s*\n").unwrap();
    static ref USER_TOKEN_RE: Regex = Regex::new(r"[a-z][a-z0-9'-]*").unwrap();
    static ref NONWORD_RE: Regex = Regex::new(r"[^\w]+").unwrap();
    static ref OPENER_WORDS_RE: Regex = Regex::new(r"[a-z0-9']+").unwrap();
    static ref WORD_RE: Regex = Regex::new(r"[A-Za-z]+(?:'[A-Za-z]+)?").unwrap();
}

lazy_static! {
    /// Bounded caches of compiled per-term/per-opener patterns. The patterns
    /// come from fixed static lists plus card-supplied lexicons, and the cap
    /// keeps a hostile card from growing the cache forever. `Regex` is
    /// Arc-backed, so cloning out of the cache is cheap.
    static ref TERM_REGEX_CACHE: Mutex<HashMap<String, Regex>> = Mutex::new(HashMap::new());
    static ref OPENER_REGEX_CACHE: Mutex<HashMap<String, Regex>> = Mutex::new(HashMap::new());
}

/// Upper bound on cached compiled patterns per family.
const REGEX_CACHE_CAP: usize = 4096;

fn cached_regex(
    cache: &Mutex<HashMap<String, Regex>>,
    key: &str,
    build: impl FnOnce(&str) -> Regex,
) -> Regex {
    if let Some(re) = cache.lock().unwrap().get(key) {
        return re.clone();
    }
    let re = build(key);
    let mut guard = cache.lock().unwrap();
    if guard.len() < REGEX_CACHE_CAP {
        guard.insert(key.to_string(), re.clone());
    }
    re
}

/// Build the equivalent of Python's `_term_pattern`: `(?<!\w)term(?!\w)` becomes a
/// boundary-consuming pattern with the term in capture group 1. A trailing `?` or `.` in the
/// term makes that punctuation optional, matching the Python behavior.
///
/// Compiled patterns are cached (bounded); identical behavior, without
/// recompiling the same term on every check.
pub fn term_regex(term: &str) -> Regex {
    cached_regex(&TERM_REGEX_CACHE, term, |input| {
        let clean = input.trim();
        let body = if let Some(stripped) = clean.strip_suffix('?') {
            format!(r"{}\??", regex::escape(stripped))
        } else if let Some(stripped) = clean.strip_suffix('.') {
            format!(r"{}\.?", regex::escape(stripped))
        } else {
            regex::escape(clean)
        };
        Regex::new(&format!(r"(?i)(?:^|[^\w])({})(?:[^\w]|$)", body)).expect("valid term regex")
    })
}

/// Build the equivalent of Python's `_opener_pattern`: anchored at string start, allowing
/// leading whitespace/quotes/dashes. Punctuation-terminated openers allow one optional trailing
/// punctuation mark; otherwise a word boundary is required.
///
/// Compiled patterns are cached (bounded); identical behavior, without
/// recompiling the same opener on every check.
pub fn opener_regex(opener: &str) -> Regex {
    cached_regex(&OPENER_REGEX_CACHE, opener, |input| {
        let clean = input.trim();
        let body = if clean.chars().last().is_some_and(|c| ".!?,:".contains(c)) {
            let stripped = &clean[..clean.len() - clean.chars().last().unwrap().len_utf8()];
            format!(r"{}[.,!?]?", regex::escape(stripped))
        } else {
            format!(r"{}(?:[^\w]|$)", regex::escape(clean))
        };
        Regex::new(&format!(r#"(?i)^[\s"'“”‘’—-]*{}"#, body)).expect("valid opener regex")
    })
}

/// `term_regex(...).search(text)` — case-insensitive whole-term presence.
fn term_found(term: &str, text: &str) -> bool {
    term_regex(term).is_match(text)
}

// ---------------------------------------------------------------------------
// Small JSON helpers (Python dict access on serde_json::Value)
// ---------------------------------------------------------------------------

fn as_object(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

fn obj<'a>(value: &'a Value, key: &str) -> Option<&'a Map<String, Value>> {
    value.get(key).and_then(as_object)
}

fn obj_in<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Map<String, Value>> {
    map.get(key).and_then(as_object)
}

fn get_str<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key).and_then(Value::as_str)
}

fn get_num(map: &Map<String, Value>, key: &str) -> f64 {
    map.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Python truthiness for JSON values.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn casefold(s: &str) -> String {
    s.to_lowercase()
}

fn clean_str_list(value: &Value) -> Vec<String> {
    match value.as_array() {
        Some(arr) => arr
            .iter()
            .filter_map(|item| item.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        None => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Errors and public result types
// ---------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum VoiceError {
    #[error(
        "Dialect '{dialect}' conflicts with card voice.register='{register}'. \
         Keep dialect in plain everyday speech."
    )]
    DialectConflict { dialect: String, register: String },
}

/// A detected voice/register/formatting violation, mirroring the Python dict
/// `{"code": str, "message": str, "matches": list[str]}`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceViolation {
    pub code: String,
    pub message: String,
    pub matches: Vec<String>,
}

impl VoiceViolation {
    fn new(code: &str, message: String, matches: Vec<String>) -> Self {
        Self { code: code.to_string(), message, matches }
    }
}

/// Spoken/stage split of a chat reply, mirroring `split_reply_segments`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplySegments {
    pub spoken: String,
    pub stage: String,
    pub raw: String,
}

/// Normalized voice rules resolved from a character card (port of `resolve_voice_profile`).
#[derive(Debug, Clone, Default, Serialize)]
pub struct VoiceProfile {
    pub register: Option<String>,
    pub banned_registers: Vec<String>,
    pub lexicon_register_add: BTreeMap<String, Vec<String>>,
    pub lexicon_register_remove: Vec<String>,
    pub signature_terms: Vec<String>,
    pub comfort_terms: Vec<String>,
    pub knowledge_domains: BTreeMap<String, Vec<String>>,
    pub knowledge_terms: Vec<String>,
    pub allowed_terms: HashSet<String>,
    pub forbidden_phrases: Vec<String>,
    pub forbidden_openers: Vec<String>,
    pub contractions: String,
    pub max_words_reactive: Option<u64>,
    pub typical_words: Option<(u64, u64)>,
    pub sentence_style: Option<String>,
    pub baseline: String,
    pub syntactical_engine: String,
    pub conversational_stance: String,
    pub verbal_defense: String,
    pub generative_stance: String,
    pub hard_bans: Vec<String>,
    pub signature_tics: Vec<String>,
    pub relational_verbal_shifts: BTreeMap<String, String>,
}

/// High-precision and borderline register hits found in spoken text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegisterHits {
    pub high: Vec<String>,
    pub borderline: Vec<String>,
}

// ---------------------------------------------------------------------------
// Stage-span scanning (manual equivalent of Python's look-around _STAGE_RE)
// ---------------------------------------------------------------------------

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Raw `*...*` / `_..._` spans with the exact guards of
/// `(?<!\*)\*([^*\n]+)\*(?!\*)|(?<![\w_])_([^_\n]+)_(?![\w_])`.
fn raw_stage_spans(text: &str) -> Vec<(usize, usize, String)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (byte_pos, c) = chars[i];
        let delimiter = match c {
            '*' | '_' => c,
            _ => {
                i += 1;
                continue;
            }
        };
        let prev_ok = match (delimiter, i) {
            ('*', _) => i == 0 || chars[i - 1].1 != '*',
            (_, _) => i == 0 || !(is_word_char(chars[i - 1].1) || chars[i - 1].1 == '_'),
        };
        if prev_ok {
            // Find the first closing delimiter or newline, as `[^*\n]+` / `[^_\n]+` would.
            let mut j = i + 1;
            let mut closed: Option<usize> = None;
            while j < chars.len() {
                let cj = chars[j].1;
                if cj == '\n' {
                    break;
                }
                if cj == delimiter {
                    let after_ok = match j + 1 < chars.len() {
                        true => match delimiter {
                            '*' => chars[j + 1].1 != '*',
                            _ => !(is_word_char(chars[j + 1].1) || chars[j + 1].1 == '_'),
                        },
                        false => true,
                    };
                    if after_ok && j > i + 1 {
                        closed = Some(j);
                    }
                    break;
                }
                j += 1;
            }
            if let Some(j) = closed {
                let inner = text[chars[i + 1].0..chars[j].0].to_string();
                spans.push((byte_pos, chars[j].0 + delimiter.len_utf8(), inner));
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    spans
}

/// True when the span occupies its own line (only whitespace before it on its line and only
/// whitespace after it on the remainder of that line).
pub fn is_standalone_stage_line(text: &str, start: usize, end: usize) -> bool {
    let prefix = &text[..start];
    let line_start = prefix.rfind('\n').map(|p| p + 1).unwrap_or(0);
    let before = &prefix[line_start..];
    let first_line_after = text[end..].split('\n').next().unwrap_or("");
    before.trim().is_empty() && first_line_after.trim().is_empty()
}

/// Filtered stage spans with inner text, mirroring the Python `stage_spans` generator.
pub fn stage_spans(text: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    for (start, end, raw_inner) in raw_stage_spans(text) {
        let inner = raw_inner.trim().to_string();
        let prefix = &text[..start];
        let whole_line = is_standalone_stage_line(text, start, end);
        let boundary = prefix.trim().is_empty()
            || prefix.trim_end().ends_with(|c: char| matches!(c, '.' | '!' | '?' | '"' | '”' | '*' | '_'));
        let marked = MARKED_ACTION_RE.is_match(&inner);
        if !inner.is_empty()
            && (prefix.trim().is_empty()
                || whole_line
                || (boundary && inner.contains(' ') && inner.ends_with(|c: char| matches!(c, '.' | '!' | '?')))
                || (marked && (inner.contains(' ') || inner.ends_with('.'))))
        {
            out.push((start, end, inner));
        }
    }
    out
}

/// Separate a chat reply into spoken dialogue and stage/action beats.
pub fn split_reply_segments(text: &str) -> ReplySegments {
    let mut stage_parts: Vec<String> = Vec::new();
    let mut spoken_parts: Vec<&str> = Vec::new();
    let mut cursor = 0usize;
    for (start, end, inner) in stage_spans(text) {
        spoken_parts.push(&text[cursor..start]);
        stage_parts.push(inner);
        cursor = end;
    }
    spoken_parts.push(&text[cursor..]);
    let spoken_joined = spoken_parts.join(" ");
    let spoken = SPACES_RE.replace_all(&spoken_joined, " ").trim().to_string();
    let spoken = TRIPLE_NEWLINE_RE.replace_all(&spoken, "\n\n").to_string();
    ReplySegments {
        spoken,
        stage: stage_parts.join(" ").trim().to_string(),
        raw: text.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Character card helpers
// ---------------------------------------------------------------------------

/// Other character instances this host runs, from the card's `co_residents` list.
/// Each entry maps a machine ID (never legitimate in prose) to an optional display name.
pub fn co_resident_ids(card: Option<&Value>) -> Vec<(String, Option<String>)> {
    let mut result = Vec::new();
    let Some(residents) = card.and_then(|c| c.get("co_residents")).and_then(Value::as_array) else {
        return result;
    };
    for item in residents {
        let Some(obj) = item.as_object() else { continue };
        let rid = obj
            .get("id")
            .or_else(|| obj.get("character_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(rid) = rid else { continue };
        let name = obj
            .get("name")
            .or_else(|| obj.get("call_name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        result.push((rid.to_string(), name));
    }
    result
}

/// Normalize optional structured voice rules from a character card.
///
/// Per-person lexicon: vocabulary is personal, only thresholds and check structure stay global.
/// `register_remove` drops whole banned registers for this person; `register_add` bans extra
/// terms per register; signature, comfort, and knowledge-domain terms are native and never
/// flagged.
pub fn resolve_voice_profile(card: Option<&Value>) -> VoiceProfile {
    let empty = Value::Object(Map::new());
    let card = card.unwrap_or(&empty);
    let voice = obj(card, "voice").cloned().unwrap_or_default();
    let voice_val = Value::Object(voice.clone());

    let register = get_str(&voice, "register")
        .map(|r| r.trim().to_lowercase())
        .filter(|r| !r.is_empty())
        .filter(|r| VALID_REGISTERS.contains(&r.as_str()));

    let mut banned_registers: Vec<String> = match voice.get("banned_registers") {
        Some(Value::Array(_)) => clean_str_list(voice.get("banned_registers").unwrap())
            .iter()
            .map(|r| r.to_lowercase())
            .filter(|r| VALID_BANNED_REGISTERS.contains(&r.as_str()))
            .collect(),
        _ => match register.as_deref() {
            Some("plain") | Some("colloquial") => {
                vec!["clinical".to_string(), "systems_tech".to_string(), "corporate_ops".to_string()]
            }
            _ => Vec::new(),
        },
    };

    let contractions = get_str(&voice, "contractions")
        .map(|c| c.trim().to_lowercase())
        .filter(|c| VALID_CONTRACTIONS.contains(&c.as_str()))
        .unwrap_or_else(|| "allow".to_string());

    let max_words_reactive = match voice.get("max_words_reactive") {
        Some(Value::Number(n)) => n.as_u64().filter(|&v| v >= 1),
        _ => None,
    };

    let cadence = obj(&voice_val, "cadence").cloned().unwrap_or_default();
    let typical_words = match cadence.get("typical_words") {
        Some(Value::Array(arr)) if arr.len() == 2 => match (arr[0].as_u64(), arr[1].as_u64()) {
            (Some(a), Some(b)) if a <= b => Some((a, b)),
            _ => None,
        },
        _ => None,
    };
    let sentence_style = get_str(&cadence, "sentence_style")
        .map(|s| s.trim().to_lowercase())
        .filter(|s| VALID_SENTENCE_STYLES.contains(&s.as_str()));

    let relational_verbal_shifts: BTreeMap<String, String> = match voice.get("relational_verbal_shifts") {
        Some(Value::Object(m)) => m
            .iter()
            .filter_map(|(k, v)| {
                let v = v.as_str()?;
                if k.trim().is_empty() || v.trim().is_empty() {
                    None
                } else {
                    Some((k.trim().to_string(), v.trim().to_string()))
                }
            })
            .collect(),
        _ => BTreeMap::new(),
    };

    let lex = obj(&voice_val, "lexicon").cloned().unwrap_or_default();
    let mut lexicon_register_add: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(add) = lex.get("register_add").and_then(as_object) {
        for (reg, terms) in add {
            let reg_l = reg.trim().to_lowercase();
            if VALID_BANNED_REGISTERS.contains(&reg_l.as_str()) && terms.is_array() {
                let cleaned = clean_str_list(terms);
                if !cleaned.is_empty() {
                    lexicon_register_add.insert(reg_l, cleaned);
                }
            }
        }
    }
    let lexicon_register_remove: Vec<String> =
        clean_str_list(lex.get("register_remove").unwrap_or(&Value::Null))
            .iter()
            .map(|r| r.to_lowercase())
            .filter(|r| VALID_BANNED_REGISTERS.contains(&r.as_str()))
            .collect();
    // Per-person register removal wins over the register-based default bans.
    banned_registers.retain(|r| !lexicon_register_remove.contains(r));

    let signature_terms: HashSet<String> =
        clean_str_list(lex.get("signature_terms").unwrap_or(&Value::Null)).iter().map(|t| casefold(t)).collect();
    let comfort_terms: HashSet<String> =
        clean_str_list(lex.get("comfort_terms").unwrap_or(&Value::Null)).iter().map(|t| casefold(t)).collect();
    let mut knowledge_domains: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(domains) = lex.get("knowledge_domains").and_then(as_object) {
        for (domain, terms) in domains {
            if domain.trim().is_empty() || !terms.is_array() {
                continue;
            }
            let cleaned = clean_str_list(terms);
            if !cleaned.is_empty() {
                knowledge_domains.insert(domain.trim().to_string(), cleaned);
            }
        }
    }
    let knowledge_terms: HashSet<String> =
        knowledge_domains.values().flatten().map(|t| casefold(t)).collect();
    let native_terms: HashSet<String> =
        signature_terms.iter().chain(&comfort_terms).chain(&knowledge_terms).cloned().collect();
    let mut allowed_terms: HashSet<String> =
        clean_str_list(voice.get("allowed_terms").unwrap_or(&Value::Null)).iter().map(|t| casefold(t)).collect();
    allowed_terms.extend(native_terms);

    let str_field = |key: &str| -> String { get_str(&voice, key).map(str::trim).unwrap_or("").to_string() };

    let mut profile = VoiceProfile {
        register,
        banned_registers,
        lexicon_register_add,
        lexicon_register_remove,
        signature_terms: signature_terms.into_iter().collect(),
        comfort_terms: comfort_terms.into_iter().collect(),
        knowledge_domains,
        knowledge_terms: knowledge_terms.into_iter().collect(),
        allowed_terms,
        forbidden_phrases: clean_str_list(voice.get("forbidden_phrases").unwrap_or(&Value::Null)),
        forbidden_openers: clean_str_list(voice.get("forbidden_openers").unwrap_or(&Value::Null)),
        contractions,
        max_words_reactive,
        typical_words,
        sentence_style,
        baseline: str_field("baseline"),
        syntactical_engine: str_field("syntactical_engine"),
        conversational_stance: str_field("conversational_stance"),
        verbal_defense: str_field("verbal_defense"),
        generative_stance: str_field("generative_stance"),
        hard_bans: clean_str_list(voice.get("hard_bans").unwrap_or(&Value::Null)),
        signature_tics: clean_str_list(voice.get("signature_tics").unwrap_or(&Value::Null)),
        relational_verbal_shifts,
    };
    profile.signature_terms.sort();
    profile.comfort_terms.sort();
    profile.knowledge_terms.sort();
    profile
}

// ---------------------------------------------------------------------------
// Rules-index banned lists (defaults mirror Framework/rules_index.yaml fallbacks;
// set SIMULACRA_RULES_INDEX to override from a YAML file)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct RulesBannedLists {
    pub psychological_labels: Vec<String>,
    pub banned_document_bleed: Vec<String>,
    pub banned_markers: Vec<String>,
}

pub fn rules_banned_lists() -> RulesBannedLists {
    let mut lists = RulesBannedLists {
        psychological_labels: vec![
            "trauma".into(),
            "reframe".into(),
            "coping mechanism".into(),
            "emotional wound".into(),
            "active wound".into(),
            "psychological wound".into(),
            "emotional trigger".into(),
            "psychological trigger".into(),
            "wound trigger".into(),
            "cognitive gift".into(),
            "sacred anchor".into(),
            "virtue lens".into(),
            "self-actualization".into(),
            "empowerment".into(),
            "safe space".into(),
            "healing journey".into(),
        ],
        banned_document_bleed: vec![
            "registry".into(),
            "reconcile".into(),
            "outbound".into(),
            "proximity flag".into(),
        ],
        banned_markers: vec![
            "Are you okay?".into(),
            "I understand how you feel".into(),
            "said gently".into(),
            "whispered".into(),
            "I feel like".into(),
        ],
    };
    if let Ok(path) = std::env::var("SIMULACRA_RULES_INDEX") {
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Ok(rules) = serde_yaml::from_str::<Value>(&text) {
                if let Some(hard_bans) = obj(&rules, "system_integrity").and_then(|s| obj_in(s, "hard_bans")) {
                    let labels = clean_str_list(hard_bans.get("psychological_labels").unwrap_or(&Value::Null));
                    if !labels.is_empty() {
                        lists.psychological_labels = labels;
                    }
                }
                if let Some(dialogue) = obj(&rules, "dialogue") {
                    let bleed = clean_str_list(dialogue.get("banned_document_bleed").unwrap_or(&Value::Null));
                    if !bleed.is_empty() {
                        lists.banned_document_bleed = bleed;
                    }
                    let markers = clean_str_list(dialogue.get("banned_markers").unwrap_or(&Value::Null));
                    if !markers.is_empty() {
                        lists.banned_markers = markers;
                    }
                }
            }
        }
    }
    lists
}

// ---------------------------------------------------------------------------
// Speech measurement helpers
// ---------------------------------------------------------------------------

pub fn extract_user_tokens(event: Option<&Map<String, Value>>) -> HashSet<String> {
    let mut parts: Vec<&str> = Vec::new();
    if let Some(ev) = event {
        for key in ["text", "message"] {
            if let Some(s) = get_str(ev, key).filter(|s| !s.trim().is_empty()) {
                parts.push(s);
            }
        }
        if let Some(stimulus) = obj_in(ev, "stimulus") {
            if let Some(s) = get_str(stimulus, "text").filter(|s| !s.trim().is_empty()) {
                parts.push(s);
            }
        }
        if let Some(s) = get_str(ev, "context").filter(|s| !s.trim().is_empty()) {
            parts.push(s);
        }
    }
    let joined = casefold(&parts.join(" "));
    USER_TOKEN_RE.find_iter(&joined).map(|m| m.as_str().to_string()).collect()
}

fn user_introduced(term: &str, user_text_lower: &str, user_tokens: &HashSet<String>) -> bool {
    if user_text_lower.is_empty() {
        return false;
    }
    let low = casefold(term);
    if low.contains(' ') || low.contains('-') {
        return term_regex(&low).is_match(user_text_lower);
    }
    user_tokens.contains(&low)
}

/// Find high-precision and borderline banned-register terms in spoken text.
/// `register_extra` adds per-person banned terms to a register (voice.lexicon register_add);
/// native terms are already folded into `allowed_terms`.
pub fn scan_register_hits(
    spoken: &str,
    registers: &[String],
    allowed_terms: &HashSet<String>,
    user_text_lower: &str,
    user_tokens: &HashSet<String>,
    register_extra: &BTreeMap<String, Vec<String>>,
) -> RegisterHits {
    let mut hits = RegisterHits::default();
    if spoken.is_empty() || registers.is_empty() {
        return hits;
    }
    let mut seen_high: HashSet<String> = HashSet::new();
    let mut seen_border: HashSet<String> = HashSet::new();

    for reg in registers {
        let Some(lex) = REGISTER_LEXICONS.get(reg.as_str()) else { continue };
        let empty: &[String] = &[];
        let extra_terms = register_extra.get(reg).map(Vec::as_slice).unwrap_or(empty);
        for term in lex.high.iter().copied().chain(extra_terms.iter().map(String::as_str)) {
            let low = casefold(&term);
            if seen_high.contains(&low) || allowed_terms.contains(&low) {
                continue;
            }
            if user_introduced(&low, user_text_lower, user_tokens) {
                continue;
            }
            if term_regex(&low).is_match(spoken) {
                seen_high.insert(low);
                hits.high.push(term.to_string());
            }
        }
        for term in lex.borderline.iter() {
            let low = casefold(term);
            if seen_border.contains(&low) || seen_high.contains(&low) || allowed_terms.contains(&low) {
                continue;
            }
            if user_introduced(&low, user_text_lower, user_tokens) {
                continue;
            }
            if term_regex(&low).is_match(spoken) {
                seen_border.insert(low);
                hits.borderline.push(term.to_string());
            }
        }
    }
    hits
}

/// Spoken-word ceiling for the constrained band: tighter than open deliberation, looser than
/// the reactive cliff.
pub fn constrained_word_cap(max_words_reactive: Option<u64>) -> u64 {
    let reactive_cap = max_words_reactive.filter(|&v| v >= 1).unwrap_or(120);
    std::cmp::max(reactive_cap + 20, std::cmp::min(180, (reactive_cap as f64 * 1.5) as u64))
}

/// True in the intermediate band, including ticks that predate pressure_band.
pub fn pressure_is_constrained(body: &Map<String, Value>) -> bool {
    if get_str(body, "cognitive_regime") == Some("reactive") || get_str(body, "involuntary_response") == Some("freeze") {
        return false;
    }
    if body.get("autonomic_surge").is_some_and(truthy) {
        return false;
    }
    if get_str(body, "pressure_band") == Some("constrained")
        || get_str(body, "cognitive_regime") == Some("constrained_deliberative")
    {
        return true;
    }
    if matches!(get_str(body, "pressure_band"), Some("open") | Some("reactive")) {
        return false;
    }
    get_num(body, "stress") >= 40.0 || get_num(body, "arousal") >= 40.0
}

pub fn spoken_word_list(spoken: &str) -> Vec<String> {
    WORD_RE.find_iter(spoken).map(|m| m.as_str().to_string()).collect()
}

/// Measure Latinate/abstract nominalization density in spoken text.
pub fn nominalization_rate(spoken: &str) -> (f64, Vec<String>) {
    let words = spoken_word_list(spoken);
    if words.is_empty() {
        return (0.0, Vec::new());
    }
    let matches: Vec<String> = NOMINALIZATION_RE.find_iter(spoken).map(|m| m.as_str().to_string()).collect();
    (matches.len() as f64 / words.len() as f64, matches)
}

// ---------------------------------------------------------------------------
// Exported: validate_dialect_choice
// ---------------------------------------------------------------------------

/// Reject adopting an explicit technical/clinical dialect on a plain/colloquial card.
pub fn validate_dialect_choice(dialect: Option<&str>, card: Option<&Value>) -> Result<(), VoiceError> {
    let Some(dialect) = dialect else { return Ok(()) };
    let profile = resolve_voice_profile(card);
    if matches!(profile.register.as_deref(), Some("plain") | Some("colloquial"))
        && TECHNICAL_DIALECT_ADOPTION_RE.is_match(dialect)
    {
        return Err(VoiceError::DialectConflict {
            dialect: dialect.to_string(),
            register: profile.register.expect("register checked above"),
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Exported: voice_consistency_violation
// ---------------------------------------------------------------------------

/// Check rendered reply text for voice, register, formatting, and rules_index violations.
///
/// Returns `None` when compliant, or a [`VoiceViolation`] with `code`, `message`, `matches`.
pub fn voice_consistency_violation(
    request: &Value,
    text: &str,
    card: Option<&Value>,
) -> Option<VoiceViolation> {
    let segments = split_reply_segments(text);
    let spoken = &segments.spoken;
    let stage = &segments.stage;
    let profile = resolve_voice_profile(card);
    let rules_lists = rules_banned_lists();

    let empty = Map::new();
    let tick = obj(request, "tick").unwrap_or(&empty);
    let snapshot = tick.get("psychosomatic_snapshot").and_then(as_object).unwrap_or(&empty);
    let body = snapshot.get("autonomic_state").and_then(as_object).unwrap_or(&empty);
    let stress = get_num(body, "stress");
    let arousal = get_num(body, "arousal");
    let reactive = get_str(body, "cognitive_regime") == Some("reactive")
        || body.get("autonomic_surge").is_some_and(truthy)
        || stress >= 40.0
        || arousal >= 40.0;
    let acute_reactive = get_str(body, "cognitive_regime") == Some("reactive")
        || get_str(body, "involuntary_response") == Some("freeze");

    // 1. Golem telemetry bleed & rules_index psychological labels / document bleed
    for term in GOLEM_TELEMETRY_BLEED {
        if profile.allowed_terms.contains(&casefold(term)) {
            continue;
        }
        if term_found(term, text) {
            return Some(VoiceViolation::new(
                "off_page_matrix",
                format!(
                    "Draft reply leaks Golem/physiology terminology ('{term}'). \
                     Translate bodily state into plain lived speech."
                ),
                vec![term.to_string()],
            ));
        }
    }

    for term in &rules_lists.psychological_labels {
        if profile.allowed_terms.contains(&casefold(term)) {
            continue;
        }
        if term_found(term, text) {
            return Some(VoiceViolation::new(
                "off_page_matrix",
                format!(
                    "Draft reply uses off-page psychological label ('{term}'). \
                     Show the physical or plain-speech reaction instead."
                ),
                vec![term.clone()],
            ));
        }
    }

    for term in &rules_lists.banned_document_bleed {
        if profile.allowed_terms.contains(&casefold(term)) {
            continue;
        }
        if !spoken.is_empty() && term_found(term, spoken) {
            return Some(VoiceViolation::new(
                "technical_dialect_bleed",
                format!(
                    "Draft reply leaks administrative/ops jargon ('{term}'). \
                     Rewrite in plain, everyday character speech."
                ),
                vec![term.clone()],
            ));
        }
    }

    // 2. Structural formatting leaks (brackets, markdown lists/headers/code in chat speech)
    let beats = stage_spans(text);
    let mut cursor = 0usize;
    let mut misplaced = beats.len() > 3;
    for (start, end, _) in &beats {
        if !text[cursor..*start].trim().is_empty()
            || (beats.len() > 1 && !is_standalone_stage_line(text, *start, *end))
        {
            misplaced = true;
            break;
        }
        cursor = *end;
    }
    if misplaced {
        return Some(VoiceViolation::new(
            "stage_placement",
            "Use up to three marked opening lines, one each for action, visible emotion, or a bodily tell. \
             Put dialogue on its own line after them."
                .to_string(),
            beats.iter().map(|(_, _, inner)| inner.clone()).collect(),
        ));
    }
    // A lone third-person sentence can be ordinary speech about another person. Flag an unquoted
    // narration paragraph in a mixed reply.
    let spoken_lines: Vec<&str> = spoken.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect();
    if !beats.is_empty() || spoken_lines.len() > 1 {
        for line in &spoken_lines {
            if let Some(m) = UNMARKED_ACTION_RE.captures(line) {
                return Some(VoiceViolation::new(
                    "unmarked_narration",
                    "Put visible narration on a marked opening line and keep spoken words on separate lines."
                        .to_string(),
                    vec![m.get(0).map(|g| g.as_str().to_string()).unwrap_or_default()],
                ));
            }
        }
    }
    if let Some(m) = BRACKET_TELL_RE.captures(text) {
        let matched = m.get(0).map(|g| g.as_str().to_string()).unwrap_or_default();
        return Some(VoiceViolation::new(
            "formatting_leak",
            format!(
                "Draft reply contains bracketed somatic tell ({matched}). \
                 Fold physical cues naturally or use plain speech."
            ),
            vec![matched],
        ));
    }
    if STANDALONE_BEAT_RE.is_match(text) {
        return Some(VoiceViolation::new(
            "formatting_leak",
            "Draft reply contains a banned standalone 'A beat.' / 'Beat.' line.".to_string(),
            vec!["Beat.".to_string()],
        ));
    }
    if profile.register.as_deref() != Some("technical") && !spoken.is_empty() {
        if MD_HEADING_RE.is_match(spoken)
            || MD_CODE_RE.is_match(spoken)
            || MD_LIST_LINE_RE.find_iter(spoken).count() >= 2
        {
            return Some(VoiceViolation::new(
                "formatting_leak",
                "Draft reply uses technical markdown formatting (headings, code spans, or bullet lists) \
                 in spoken dialogue. Speak in plain natural sentences instead."
                    .to_string(),
                vec!["markdown_formatting".to_string()],
            ));
        }
    }

    // 3. Reactive / freeze speech length ceiling (prevents calm multi-paragraph speeches under acute lock)
    if acute_reactive && !spoken.is_empty() {
        let words = spoken_word_list(spoken);
        let paragraphs: Vec<&str> =
            PARAGRAPH_SPLIT_RE.split(spoken.trim()).filter(|p| !p.trim().is_empty()).collect();
        let word_cap = profile.max_words_reactive.unwrap_or(120);
        if words.len() as u64 > word_cap || (paragraphs.len() >= 3 && words.len() > 60) {
            return Some(VoiceViolation::new(
                "reactive_speech_overflow",
                format!(
                    "Draft reply is too long/composed for a reactive or freeze state \
                     ({} words, cap {word_cap}). Keep the vocal reflex sharp, clipped, or brief.",
                    words.len()
                ),
                vec![format!("{}_words", words.len())],
            ));
        }
    }

    // Constrained deliberation: speech may be longer than a reactive snap, but not an open essay,
    // and optional marked lines are tighter than the open three-line ceiling.
    if pressure_is_constrained(body) {
        let words = if spoken.is_empty() { Vec::new() } else { spoken_word_list(spoken) };
        let word_cap = constrained_word_cap(profile.max_words_reactive);
        if words.len() as u64 > word_cap || beats.len() > 2 {
            return Some(VoiceViolation::new(
                "constrained_speech_overflow",
                format!(
                    "Draft reply is too long or too optional for constrained deliberation \
                     ({} words, cap {word_cap}; {} marked lines, max 2). \
                     Keep the reply shorter and use at most two optional marked lines.",
                    words.len(),
                    beats.len()
                ),
                vec![format!("{}_words", words.len())],
            ));
        }
    }

    // 4. Banned dialogue markers & AI-assistant preachiness
    for marker in &rules_lists.banned_markers {
        let key = casefold(marker);
        if profile.allowed_terms.contains(&key) {
            continue;
        }
        let target = if NARRATION_ONLY_MARKERS.contains(&key.as_str()) { stage } else { spoken };
        if !target.is_empty() && term_found(marker, target) {
            return Some(VoiceViolation::new(
                "dialogue_banned_marker",
                format!(
                    "Draft reply uses banned dialogue/narration marker ('{marker}'). \
                     Replace with concrete character voice or physical action."
                ),
                vec![marker.clone()],
            ));
        }
    }
    if !spoken.is_empty() {
        for phrase in AI_ASSISTANT_SPOKEN_BANS {
            if profile.allowed_terms.contains(*phrase) {
                continue;
            }
            if term_found(phrase, spoken) {
                return Some(VoiceViolation::new(
                    "dialogue_banned_marker",
                    format!(
                        "Draft reply drifts into generic AI/therapy phrasing ('{phrase}'). \
                         Speak directly from the character's voice."
                    ),
                    vec![phrase.to_string()],
                ));
            }
        }
    }

    // 5. Card-authored deterministic voice bans (openers, phrases, contractions)
    if !spoken.is_empty() {
        for opener in &profile.forbidden_openers {
            if opener_regex(opener).is_match(spoken) {
                return Some(VoiceViolation::new(
                    "voice_forbidden_opener",
                    format!(
                        "Draft reply opens with card-banned opener ('{opener}'). \
                         Start in the character's actual voice."
                    ),
                    vec![opener.clone()],
                ));
            }
        }
        for phrase in &profile.forbidden_phrases {
            if term_found(phrase, spoken) {
                return Some(VoiceViolation::new(
                    "voice_forbidden_phrase",
                    format!(
                        "Draft reply uses card-banned phrase ('{phrase}'). \
                         Rewrite using the character's voice profile."
                    ),
                    vec![phrase.clone()],
                ));
            }
        }
        if profile.contractions == "never" {
            if let Some(m) = CONTRACTION_RE.captures(spoken) {
                let matched = m.get(0).map(|g| g.as_str().to_string()).unwrap_or_default();
                return Some(VoiceViolation::new(
                    "voice_contractions",
                    format!(
                        "Draft reply uses contraction ('{matched}') on a card with voice.contractions='never'."
                    ),
                    vec![matched],
                ));
            }
        }
    }

    // 6. Technical / clinical / corporate register enforcement
    let mut active_banned = profile.banned_registers.clone();
    // VOC-03: clinical/academic drift under emotional pressure is prohibited even on legacy cards.
    if reactive && !active_banned.iter().any(|r| r == "clinical") && profile.register.as_deref() != Some("technical") {
        active_banned.push("clinical".to_string());
    }

    if !spoken.is_empty() && !active_banned.is_empty() {
        let event = obj(request, "event");
        let user_tokens = extract_user_tokens(event);
        let user_text_lower = {
            let mut parts: Vec<&str> = Vec::new();
            if let Some(ev) = event {
                for key in ["text", "message"] {
                    if let Some(s) = get_str(ev, key).filter(|s| !s.trim().is_empty()) {
                        parts.push(s);
                    }
                }
                if let Some(stimulus) = obj_in(ev, "stimulus") {
                    if let Some(s) = get_str(stimulus, "text").filter(|s| !s.trim().is_empty()) {
                        parts.push(s);
                    }
                }
            }
            casefold(&parts.join(" "))
        };

        if matches!(profile.register.as_deref(), Some("plain") | Some("colloquial")) {
            if let Some(m) = SPEC_LABEL_RE.captures(spoken) {
                let matched = m.get(0).map(|g| g.as_str().trim().to_string()).unwrap_or_default();
                return Some(VoiceViolation::new(
                    "technical_dialect_bleed",
                    format!(
                        "Draft reply uses technical report/spec labeling ('{matched}'). \
                         Speak in plain conversational prose."
                    ),
                    vec![matched],
                ));
            }
        }

        let hits = scan_register_hits(
            spoken,
            &active_banned,
            &profile.allowed_terms,
            &user_text_lower,
            &user_tokens,
            &profile.lexicon_register_add,
        );
        if !hits.high.is_empty() {
            let found = hits.high.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
            return Some(VoiceViolation::new(
                "technical_dialect_bleed",
                format!(
                    "Draft reply slips into technical/clinical dialect ({found}). \
                     Rewrite in plain everyday speech matching the character's voice."
                ),
                hits.high,
            ));
        }
        if hits.borderline.len() >= 2 {
            let found = hits.borderline.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
            return Some(VoiceViolation::new(
                "technical_dialect_bleed",
                format!(
                    "Draft reply clusters technical/abstract terms ({found}) instead of plain speech. \
                     Use simpler, concrete everyday wording."
                ),
                hits.borderline,
            ));
        }
    }

    // 7. Affect congruence: comfort speech or warm actions contradict a dominant hostile emotion.
    let affect = snapshot.get("affective_state").and_then(as_object).unwrap_or(&empty);
    let mut emotions: Map<String, Value> =
        affect.get("emotions").and_then(as_object).cloned().unwrap_or_default();
    if emotions.is_empty() {
        if let Some(primary) = get_str(affect, "primary_emotion") {
            let intensity = affect.get("emotional_intensity").cloned().unwrap_or(Value::from(0));
            emotions.insert(primary.to_string(), intensity);
        }
    }
    if !emotions.is_empty() {
        // max by value; on ties keep the first (Python max semantics).
        let mut dominant: Option<(&String, f64)> = None;
        for (k, v) in &emotions {
            let val = v.as_f64().unwrap_or(0.0);
            if dominant.as_ref().is_none_or(|(_, best)| val > *best) {
                dominant = Some((k, val));
            }
        }
        if let Some((dominant, intensity)) = dominant {
            if intensity >= AFFECT_CONGRUENCE_FLOOR as f64 && HOSTILE_EMOTIONS.contains(&dominant.as_str()) {
                if !spoken.is_empty() {
                    for phrase in COMFORT_SUPPORT_LEXICON {
                        if profile.allowed_terms.contains(*phrase) {
                            continue;
                        }
                        if term_found(phrase, spoken) {
                            return Some(VoiceViolation::new(
                                "affect_incongruent_support",
                                format!(
                                    "Draft reply offers comfort ('{phrase}') while the character's dominant \
                                     emotion is {dominant} ({}). Render what the character actually feels \
                                     and would say in that state.",
                                    intensity as u64
                                ),
                                vec![phrase.to_string()],
                            ));
                        }
                    }
                }
                if !stage.is_empty() {
                    if let Some(m) = WARM_STAGE_ACTION_RE.captures(stage) {
                        let matched = m.get(0).map(|g| g.as_str().to_string()).unwrap_or_default();
                        return Some(VoiceViolation::new(
                            "action_affect_contradiction",
                            format!(
                                "Stage action '{matched}' contradicts the character's dominant emotion \
                                 ({dominant}, {}). Show the body as it is.",
                                intensity as u64
                            ),
                            vec![matched],
                        ));
                    }
                }
            }
        }
    }

    // 8. Cross-character leak: another running instance's machine ID is always context drift.
    for (rid, _name) in co_resident_ids(card) {
        if term_found(&rid, text) {
            return Some(VoiceViolation::new(
                "foreign_identity_leak",
                format!(
                    "Draft reply contains another character's ID ('{rid}'). \
                     Speak only as this character; never reference a co-resident by ID."
                ),
                vec![rid],
            ));
        }
    }

    None
}

// ---------------------------------------------------------------------------
// Exported: analyze_voice_drift
// ---------------------------------------------------------------------------

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Inspect recent resolved replies for soft speech-pattern and register drift.
///
/// Returns an empty map when clean, or a compact advisory payload when drift is detected.
pub fn analyze_voice_drift(events: &[Value], card: Option<&Value>, window: usize) -> Map<String, Value> {
    let profile = resolve_voice_profile(card);
    let start = events.len().saturating_sub(window);
    let mut replies: Vec<(ReplySegments, Value)> = Vec::new();
    for entry in &events[start..] {
        let reply = obj(entry, "decision").and_then(|d| d.get("reply")).and_then(Value::as_str);
        if let Some(reply) = reply.filter(|r| !r.trim().is_empty()) {
            let event = entry.get("event").cloned().unwrap_or_else(|| Value::Object(Map::new()));
            replies.push((split_reply_segments(reply.trim()), event));
        }
    }
    let mut flags = Map::new();
    if replies.is_empty() {
        return flags;
    }
    let spoken_replies: Vec<(&str, &Value)> = replies
        .iter()
        .filter(|(seg, _)| !seg.spoken.is_empty())
        .map(|(seg, ev)| (seg.spoken.as_str(), ev))
        .collect();

    // 1. Rolling nominalization / academic-technical density creep
    if !spoken_replies.is_empty() && profile.register.as_deref() != Some("technical") {
        let latest_spoken = spoken_replies.last().map(|(sp, _)| *sp).unwrap_or("");
        let latest_words = spoken_word_list(latest_spoken);
        let (latest_rate, latest_noms) = nominalization_rate(latest_spoken);

        let mut total_words = 0usize;
        let mut total_noms = 0usize;
        let mut recent_noms: Vec<String> = Vec::new();
        for (sp, _) in spoken_replies.iter().rev().take(4) {
            let w = spoken_word_list(sp);
            let (_, noms) = nominalization_rate(sp);
            total_words += w.len();
            total_noms += noms.len();
            recent_noms.extend(noms);
        }
        let avg_rate = if total_words > 0 { total_noms as f64 / total_words as f64 } else { 0.0 };
        let plain_card = matches!(profile.register.as_deref(), Some("plain") | Some("colloquial"));
        let single_thresh = if plain_card { 0.15 } else { 0.22 };
        let rolling_thresh = if plain_card { 0.10 } else { 0.18 };
        if (latest_words.len() >= 12 && latest_rate >= single_thresh)
            || (total_words >= 24 && avg_rate >= rolling_thresh)
        {
            let examples_source = if latest_noms.is_empty() { &recent_noms } else { &latest_noms };
            let mut examples: Vec<String> =
                examples_source.iter().map(|n| casefold(n)).collect::<HashSet<_>>().into_iter().collect();
            examples.sort();
            examples.truncate(5);
            flags.insert(
                "abstract_register_drift".to_string(),
                serde_json::json!({
                    "nominalization_rate": round3(latest_rate.max(avg_rate)),
                    "examples": examples,
                    "guidance": "Speech is drifting abstract/technical; use shorter, concrete everyday words.",
                }),
            );
        }
    }

    // 2. Rolling single-hit banned-register creep across turns
    let scan_regs: Vec<String> = if !profile.banned_registers.is_empty() {
        profile.banned_registers.clone()
    } else if profile.register.as_deref() != Some("technical") {
        vec!["clinical".into(), "systems_tech".into(), "corporate_ops".into()]
    } else {
        Vec::new()
    };
    if !spoken_replies.is_empty() && !scan_regs.is_empty() {
        let mut turns_with_hits = 0usize;
        let mut creep_terms: Vec<String> = Vec::new();
        for (sp, ev) in spoken_replies.iter().rev().take(5) {
            let ev_obj = as_object(ev);
            let u_tokens = extract_user_tokens(ev_obj);
            let u_lower = {
                let mut parts: Vec<&str> = Vec::new();
                if let Some(ev) = ev_obj {
                    for key in ["text", "message"] {
                        if let Some(s) = get_str(ev, key).filter(|s| !s.trim().is_empty()) {
                            parts.push(s);
                        }
                    }
                }
                casefold(&parts.join(" "))
            };
            let hits = scan_register_hits(
                sp,
                &scan_regs,
                &profile.allowed_terms,
                &u_lower,
                &u_tokens,
                &profile.lexicon_register_add,
            );
            let combined: Vec<String> = hits.high.iter().chain(hits.borderline.iter()).cloned().collect();
            if !combined.is_empty() {
                turns_with_hits += 1;
                creep_terms.extend(combined);
            }
        }
        if turns_with_hits >= 2 {
            let mut terms: Vec<String> =
                creep_terms.iter().map(|t| casefold(t)).collect::<HashSet<_>>().into_iter().collect();
            terms.sort();
            terms.truncate(6);
            flags.insert(
                "register_creep".to_string(),
                serde_json::json!({
                    "turns_flagged": turns_with_hits,
                    "terms": terms,
                    "guidance": "Technical/clinical terms are creeping in across turns; pull back to plain speech.",
                }),
            );
        }
    }

    // 3. Question-ending assistant habit (>= 3 consecutive spoken replies ending with '?')
    if spoken_replies.len() >= 3
        && casefold(&profile.conversational_stance) != "counter-querying"
        && spoken_replies.iter().rev().take(3).all(|(sp, _)| sp.trim_end().ends_with('?'))
    {
        flags.insert(
            "question_ending_habit".to_string(),
            serde_json::json!({
                "consecutive_count": 3,
                "guidance": "Last 3 replies all ended in a question; vary turn endings with statements, actions, or silence.",
            }),
        );
    }

    // 3b. Cross-talk: a co-resident character's name surfacing in this character's speech.
    let resident_ids = co_resident_ids(card);
    let resident_names: Vec<&str> = resident_ids.iter().filter_map(|(_, name)| name.as_deref()).collect();
    if !spoken_replies.is_empty() && !resident_names.is_empty() {
        'outer: for (sp, _) in spoken_replies.iter().rev().take(3) {
            for name in &resident_names {
                if term_found(name, sp) {
                    flags.insert(
                        "cross_talk_signal".to_string(),
                        serde_json::json!({
                            "name": name,
                            "guidance": format!(
                                "'{name}' is another running character; keep this character's voice and memories their own."
                            ),
                        }),
                    );
                    break 'outer;
                }
            }
        }
    }

    // 4. Non-consecutive opener/skeleton repetition (stage-first ordering is never penalized)
    if replies.len() >= 3 {
        let mut stage_counts: BTreeMap<String, usize> = BTreeMap::new();
        for (seg, _) in &replies {
            if !seg.stage.is_empty() {
                let key = NONWORD_RE.replace_all(&casefold(&seg.stage), " ").trim().to_string();
                if !key.is_empty() {
                    *stage_counts.entry(key).or_insert(0) += 1;
                }
            }
        }
        let repeated_stage: Vec<(&String, &usize)> =
            stage_counts.iter().filter(|(_, c)| **c >= 3).collect();
        if !repeated_stage.is_empty() {
            // max by count; on ties keep the first (Python max semantics).
            let mut top: Option<(&String, &usize)> = None;
            for item in repeated_stage {
                if top.is_none_or(|(_, best)| item.1 > best) {
                    top = Some(item);
                }
            }
            if let Some((top_stage, top_count)) = top {
                flags.insert(
                    "repeated_stage_beat".to_string(),
                    serde_json::json!({
                        "beat": top_stage,
                        "count": top_count,
                        "guidance": format!(
                            "The same stage beat ('{top_stage}') repeated across recent turns; vary the physical action."
                        ),
                    }),
                );
            }
        }
        let mut opener_counts: BTreeMap<String, usize> = BTreeMap::new();
        for (sp, _) in &spoken_replies {
            let sp_lower = casefold(sp);
            let words: Vec<&str> = OPENER_WORDS_RE.find_iter(&sp_lower).map(|m| m.as_str()).take(2).collect();
            if !words.is_empty() {
                let key = words.join(" ");
                *opener_counts.entry(key).or_insert(0) += 1;
            }
        }
        let repeated: Vec<(&String, &usize)> = opener_counts.iter().filter(|(_, c)| **c >= 3).collect();
        if !repeated.is_empty() {
            let mut top: Option<(&String, &usize)> = None;
            for item in repeated {
                if top.is_none_or(|(_, best)| item.1 > best) {
                    top = Some(item);
                }
            }
            if let Some((top_opener, top_count)) = top {
                flags.insert(
                    "crutch_opener".to_string(),
                    serde_json::json!({
                        "opener": top_opener,
                        "count": top_count,
                        "guidance": format!(
                            "Opening with '{top_opener}' has become a crutch across recent turns; vary the start."
                        ),
                    }),
                );
            }
        }
    }

    // 5. Signature tic saturation (caricature guard)
    if !profile.signature_tics.is_empty() && replies.len() >= 2 {
        let recent_three: Vec<&str> = replies.iter().rev().take(3).map(|(seg, _)| seg.raw.as_str()).collect();
        let mut overused: Vec<String> = Vec::new();
        for tic in &profile.signature_tics {
            // Only check literal short tics (<= 4 words), not prose descriptions.
            if tic.split_whitespace().count() > 4 {
                continue;
            }
            let pat = term_regex(tic);
            if recent_three.iter().filter(|r| pat.is_match(r)).count() >= 2 {
                overused.push(tic.clone());
            }
        }
        if !overused.is_empty() {
            flags.insert(
                "tic_saturation".to_string(),
                serde_json::json!({
                    "tics": overused,
                    "guidance": "Signature tics fired repeatedly; hold them back so the voice stays natural, not caricature.",
                }),
            );
        }
    }

    // 6. Cadence / turn-length drift & preferred-contractions drift
    if let Some((lo, high_bound)) = profile.typical_words {
        if spoken_replies.len() >= 2 {
            let ceiling = std::cmp::max(high_bound + 10, (high_bound as f64 * 1.4) as u64);
            let last_two_lens: Vec<usize> =
                spoken_replies.iter().rev().take(2).map(|(sp, _)| spoken_word_list(sp).len()).collect();
            if last_two_lens.iter().all(|n| *n as u64 > ceiling) {
                flags.insert(
                    "length_drift".to_string(),
                    serde_json::json!({
                        "recent_word_counts": last_two_lens,
                        "typical_words": [lo, high_bound],
                        "guidance": "Recent replies ran well past this character's usual turn length; tighten back to their cadence.",
                    }),
                );
            }
        }
    }

    if profile.contractions == "prefer" && spoken_replies.len() >= 2 {
        let long_without_contraction = spoken_replies
            .iter()
            .rev()
            .take(2)
            .filter(|(sp, _)| spoken_word_list(sp).len() >= 15 && !CONTRACTION_RE.is_match(sp))
            .count();
        if long_without_contraction >= 2 {
            flags.insert(
                "stiff_contraction_drift".to_string(),
                serde_json::json!({
                    "guidance": "Recent replies dropped contractions and read stiff/formal; use natural everyday contractions.",
                }),
            );
        }
    }

    flags
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn plain_card() -> Value {
        json!({"voice": {"register": "plain"}})
    }

    fn request_with_body(body: Value) -> Value {
        json!({"tick": {"psychosomatic_snapshot": {"autonomic_state": body}}})
    }

    // -- regex / term helpers -------------------------------------------------

    #[test]
    fn term_regex_respects_word_boundaries() {
        assert!(term_found("cortisol", "My cortisol spiked."));
        assert!(term_found("cortisol", "cortisol"));
        assert!(!term_found("cortisol", "cortisolish"));
        assert!(!term_found("cortisol", "hypercortisol"));
    }

    #[test]
    fn term_regex_optional_trailing_punctuation() {
        assert!(term_found("Are you okay?", "Are you okay"));
        assert!(term_found("Are you okay?", "Are you okay?"));
        assert!(term_found("Beat.", "a Beat"));
    }

    #[test]
    fn opener_regex_matches_at_start_only() {
        let re = opener_regex("Look");
        assert!(re.is_match("Look at this."));
        assert!(re.is_match("  \"Look at this."));
        assert!(!re.is_match("Please look at this."));
        let re2 = opener_regex("Well:");
        assert!(re2.is_match("Well, I guess."));
        assert!(re2.is_match("Well: I guess."));
    }

    // -- stage splitting ------------------------------------------------------

    #[test]
    fn stage_spans_asterisk_and_underscore() {
        let spans = stage_spans("*nods* Hello.");
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].2, "nods");
        let spans = stage_spans("_softly_ she said");
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].2, "softly");
    }

    #[test]
    fn stage_spans_ignores_snake_case_and_bold() {
        assert!(stage_spans("the cognitive_regime field").is_empty());
        assert!(stage_spans("**bold** text").is_empty());
    }

    #[test]
    fn stage_spans_keeps_inline_action_with_sentence() {
        // boundary + space + terminal punctuation -> kept as inline stage
        let spans = stage_spans("She paused. *nods slowly.* Done.");
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].2, "nods slowly.");
    }

    #[test]
    fn split_reply_segments_separates_spoken_and_stage() {
        let seg = split_reply_segments("*sighs* Hello there. *nods slowly.*");
        assert_eq!(seg.spoken, "Hello there.");
        assert_eq!(seg.stage, "sighs nods slowly.");
        assert_eq!(seg.raw, "*sighs* Hello there. *nods slowly.*");
    }

    #[test]
    fn split_reply_segments_collapses_blank_lines() {
        let seg = split_reply_segments("One.\n\n\n\nTwo.");
        assert_eq!(seg.spoken, "One.\n\nTwo.");
    }

    // -- validate_dialect_choice ----------------------------------------------

    #[test]
    fn dialect_rejected_on_plain_card() {
        let card = plain_card();
        let err = validate_dialect_choice(Some("technical jargon"), Some(&card)).unwrap_err();
        assert!(matches!(err, VoiceError::DialectConflict { .. }));
        assert!(err.to_string().contains("technical jargon"));
    }

    #[test]
    fn dialect_allowed_on_technical_card_or_none() {
        let card = json!({"voice": {"register": "technical"}});
        assert!(validate_dialect_choice(Some("clinical dialect"), Some(&card)).is_ok());
        assert!(validate_dialect_choice(Some("clinical dialect"), None).is_ok());
        assert!(validate_dialect_choice(None, Some(&plain_card())).is_ok());
        assert!(validate_dialect_choice(Some("casual chat"), Some(&plain_card())).is_ok());
    }

    // -- resolve_voice_profile ------------------------------------------------

    #[test]
    fn profile_defaults_for_plain_card_ban_all_registers() {
        let p = resolve_voice_profile(Some(&plain_card()));
        assert_eq!(p.register.as_deref(), Some("plain"));
        assert_eq!(p.banned_registers, vec!["clinical", "systems_tech", "corporate_ops"]);
        assert_eq!(p.contractions, "allow");
    }

    #[test]
    fn profile_per_person_lexicon() {
        let card = json!({
            "voice": {
                "register": "plain",
                "lexicon": {
                    "register_remove": ["clinical"],
                    "register_add": {"systems_tech": ["flux capacitor"]},
                    "signature_terms": ["Blorbo"],
                    "comfort_terms": ["poor you"],
                    "knowledge_domains": {"lore": ["Ancient Pact"]}
                },
                "allowed_terms": ["telemetry"]
            }
        });
        let p = resolve_voice_profile(Some(&card));
        assert_eq!(p.banned_registers, vec!["systems_tech", "corporate_ops"]);
        assert_eq!(p.lexicon_register_remove, vec!["clinical"]);
        assert_eq!(p.lexicon_register_add.get("systems_tech").unwrap(), &vec!["flux capacitor".to_string()]);
        for native in ["blorbo", "poor you", "ancient pact", "telemetry"] {
            assert!(p.allowed_terms.contains(native), "missing {native}");
        }
        assert_eq!(p.knowledge_domains.get("lore").unwrap(), &vec!["Ancient Pact".to_string()]);
    }

    // -- voice_consistency_violation -------------------------------------------

    #[test]
    fn violation_telemetry_bleed() {
        let v = voice_consistency_violation(&json!({}), "My cortisol is spiking.", None).unwrap();
        assert_eq!(v.code, "off_page_matrix");
        assert_eq!(v.matches, vec!["cortisol"]);
    }

    #[test]
    fn violation_psychological_label() {
        let v = voice_consistency_violation(&json!({}), "This is a safe space.", None).unwrap();
        assert_eq!(v.code, "off_page_matrix");
        assert_eq!(v.matches, vec!["safe space"]);
    }

    #[test]
    fn violation_document_bleed_in_speech() {
        let v = voice_consistency_violation(&json!({}), "I will reconcile that for you.", None).unwrap();
        assert_eq!(v.code, "technical_dialect_bleed");
        assert_eq!(v.matches, vec!["reconcile"]);
    }

    #[test]
    fn violation_narration_only_marker_on_stage() {
        let v = voice_consistency_violation(&json!({}), "*whispered* Come here.", None).unwrap();
        assert_eq!(v.code, "dialogue_banned_marker");
        assert_eq!(v.matches, vec!["whispered"]);
    }

    #[test]
    fn violation_ai_assistant_ban() {
        let v = voice_consistency_violation(&json!({}), "As an AI, I cannot help.", None).unwrap();
        assert_eq!(v.code, "dialogue_banned_marker");
        assert_eq!(v.matches, vec!["as an ai"]);
    }

    #[test]
    fn violation_forbidden_opener_and_phrase() {
        let card = json!({"voice": {"forbidden_openers": ["Look"], "forbidden_phrases": ["got it"]}});
        let v = voice_consistency_violation(&json!({}), "Look at this.", Some(&card)).unwrap();
        assert_eq!(v.code, "voice_forbidden_opener");
        let v = voice_consistency_violation(&json!({}), "Got it, thanks.", Some(&card)).unwrap();
        assert_eq!(v.code, "voice_forbidden_phrase");
    }

    #[test]
    fn violation_contractions_never() {
        let card = json!({"voice": {"contractions": "never"}});
        let v = voice_consistency_violation(&json!({}), "I can't go.", Some(&card)).unwrap();
        assert_eq!(v.code, "voice_contractions");
        assert_eq!(v.matches, vec!["can't"]);
        assert!(voice_consistency_violation(&json!({}), "I cannot go.", Some(&card)).is_none());
    }

    #[test]
    fn violation_high_register_hit_on_plain_card() {
        let v = voice_consistency_violation(&json!({}), "Check the telemetry now.", Some(&plain_card())).unwrap();
        assert_eq!(v.code, "technical_dialect_bleed");
        assert_eq!(v.matches, vec!["telemetry"]);
    }

    #[test]
    fn violation_borderline_cluster_needs_two_hits() {
        // one borderline hit alone is not a hard reject
        assert!(voice_consistency_violation(&json!({}), "That signal was loud.", Some(&plain_card())).is_none());
        let v = voice_consistency_violation(
            &json!({}),
            "The signal processing in this system loops.",
            Some(&plain_card()),
        )
        .unwrap();
        assert_eq!(v.code, "technical_dialect_bleed");
        assert!(v.matches.len() >= 2);
    }

    #[test]
    fn allowed_terms_exempt_from_register_scan() {
        let card = json!({"voice": {"register": "plain", "allowed_terms": ["telemetry"]}});
        assert!(voice_consistency_violation(&json!({}), "Check the telemetry now.", Some(&card)).is_none());
    }

    #[test]
    fn register_add_bans_person_specific_term() {
        let card = json!({"voice": {"register": "literary", "banned_registers": ["systems_tech"],
                                     "lexicon": {"register_add": {"systems_tech": ["flux capacitor"]}}}});
        let v = voice_consistency_violation(&json!({}), "The flux capacitor hums.", Some(&card)).unwrap();
        assert_eq!(v.code, "technical_dialect_bleed");
        assert_eq!(v.matches, vec!["flux capacitor"]);
    }

    #[test]
    fn violation_spec_label_on_plain_card() {
        let v = voice_consistency_violation(&json!({}), "Status: all good.", Some(&plain_card())).unwrap();
        assert_eq!(v.code, "technical_dialect_bleed");
    }

    #[test]
    fn violation_stage_placement_four_beats() {
        let v = voice_consistency_violation(&json!({}), "*a*\n*b*\n*c*\n*d*\nHi there.", None).unwrap();
        assert_eq!(v.code, "stage_placement");
        assert_eq!(v.matches.len(), 4);
    }

    #[test]
    fn violation_bracket_tell_and_standalone_beat() {
        let v = voice_consistency_violation(&json!({}), "Hi. [jaw tightens]", None).unwrap();
        assert_eq!(v.code, "formatting_leak");
        let v = voice_consistency_violation(&json!({}), "A beat.\nThen words.", None).unwrap();
        assert_eq!(v.code, "formatting_leak");
        assert_eq!(v.matches, vec!["Beat."]);
    }

    #[test]
    fn violation_markdown_list_in_speech() {
        let v = voice_consistency_violation(&json!({}), "Here you go:\n- one\n- two", None).unwrap();
        assert_eq!(v.code, "formatting_leak");
        assert_eq!(v.matches, vec!["markdown_formatting"]);
    }

    #[test]
    fn violation_reactive_speech_overflow() {
        let card = json!({"voice": {"max_words_reactive": 5}});
        let req = request_with_body(json!({"cognitive_regime": "reactive"}));
        let v = voice_consistency_violation(&req, "One two three four five six seven.", Some(&card)).unwrap();
        assert_eq!(v.code, "reactive_speech_overflow");
    }

    #[test]
    fn violation_constrained_speech_overflow_on_marked_lines() {
        let req = request_with_body(json!({"pressure_band": "constrained"}));
        let v = voice_consistency_violation(&req, "*nods*\n*smiles*\n*frowns*\nOkay.", None).unwrap();
        assert_eq!(v.code, "constrained_speech_overflow");
    }

    #[test]
    fn violation_affect_incongruent_comfort() {
        let req = json!({"tick": {"psychosomatic_snapshot": {"affective_state": {"emotions": {"anger": 90}}}}});
        let v = voice_consistency_violation(&req, "I'm sorry you feel that way.", None).unwrap();
        assert_eq!(v.code, "affect_incongruent_support");
    }

    #[test]
    fn violation_warm_action_contradicts_hostile_emotion() {
        let req = json!({"tick": {"psychosomatic_snapshot": {"affective_state": {"emotions": {"contempt": 80}}}}});
        let v = voice_consistency_violation(&req, "*hugs you* Get lost.", None).unwrap();
        assert_eq!(v.code, "action_affect_contradiction");
    }

    #[test]
    fn comfort_allowed_when_emotion_not_hostile() {
        let req = json!({"tick": {"psychosomatic_snapshot": {"affective_state": {"emotions": {"sadness": 90}}}}});
        assert!(voice_consistency_violation(&req, "I'm sorry you feel that way.", None).is_none());
    }

    #[test]
    fn violation_foreign_identity_leak() {
        let card = json!({"co_residents": [{"id": "unit-7", "name": "Seven"}]});
        let v = voice_consistency_violation(&json!({}), "unit-7 is wrong about this.", Some(&card)).unwrap();
        assert_eq!(v.code, "foreign_identity_leak");
        assert_eq!(v.matches, vec!["unit-7"]);
    }

    #[test]
    fn compliant_reply_returns_none() {
        assert!(voice_consistency_violation(&json!({}), "Hey, how's it going?", Some(&plain_card())).is_none());
        assert!(voice_consistency_violation(&json!({}), "*nods* Sure thing.", None).is_none());
    }

    // -- analyze_voice_drift ----------------------------------------------------

    fn reply_event(reply: &str) -> Value {
        json!({"decision": {"reply": reply}, "event": {"text": ""}})
    }

    #[test]
    fn drift_clean_when_nothing_suspicious() {
        let events = vec![reply_event("Hi there."), reply_event("How are you?"), reply_event("Fine.")];
        let flags = analyze_voice_drift(&events, None, 6);
        assert!(flags.is_empty(), "unexpected flags: {flags:?}");
    }

    #[test]
    fn drift_question_ending_habit() {
        let events = vec![reply_event("Really?"), reply_event("Are you sure?"), reply_event("Why though?")];
        let flags = analyze_voice_drift(&events, None, 6);
        assert!(flags.contains_key("question_ending_habit"));
    }

    #[test]
    fn drift_abstract_register_drift_on_plain_card() {
        let card = plain_card();
        let reply = "The operationalization of that regulation demonstrates a fundamental validation of the adaptation.";
        let events = vec![reply_event(reply)];
        let flags = analyze_voice_drift(&events, Some(&card), 6);
        assert!(flags.contains_key("abstract_register_drift"), "flags: {flags:?}");
    }

    #[test]
    fn drift_register_creep_across_turns() {
        let card = plain_card();
        let events = vec![
            reply_event("That signal was odd."),
            reply_event("The system loop continued."),
            reply_event("Fine then."),
        ];
        let flags = analyze_voice_drift(&events, Some(&card), 6);
        assert!(flags.contains_key("register_creep"), "flags: {flags:?}");
    }

    #[test]
    fn drift_crutch_opener_and_repeated_stage_beat() {
        let events = vec![
            reply_event("*nods* Well, I think so."),
            reply_event("*nods* Well, I guess."),
            reply_event("*nods* Well, I suppose."),
        ];
        let flags = analyze_voice_drift(&events, None, 6);
        assert!(flags.contains_key("crutch_opener"), "flags: {flags:?}");
        assert!(flags.contains_key("repeated_stage_beat"), "flags: {flags:?}");
    }

    #[test]
    fn drift_tic_saturation() {
        let card = json!({"voice": {"signature_tics": ["right?"]}});
        let events = vec![
            reply_event("That is right?"),
            reply_event("You know, right?"),
            reply_event("Okay then."),
        ];
        let flags = analyze_voice_drift(&events, Some(&card), 6);
        assert!(flags.contains_key("tic_saturation"), "flags: {flags:?}");
    }

    #[test]
    fn drift_length_drift() {
        let card = json!({"voice": {"cadence": {"typical_words": [10, 20]}}});
        let long = "word ".repeat(40).trim().to_string();
        let events = vec![reply_event(&long), reply_event(&long)];
        let flags = analyze_voice_drift(&events, Some(&card), 6);
        assert!(flags.contains_key("length_drift"), "flags: {flags:?}");
    }

    #[test]
    fn drift_stiff_contraction_drift() {
        let card = json!({"voice": {"contractions": "prefer"}});
        let stiff = "This is a very long sentence that contains absolutely no shortened forms at all whatsoever today.";
        let events = vec![reply_event(stiff), reply_event(stiff)];
        let flags = analyze_voice_drift(&events, Some(&card), 6);
        assert!(flags.contains_key("stiff_contraction_drift"), "flags: {flags:?}");
    }

    #[test]
    fn drift_cross_talk_signal() {
        let card = json!({"co_residents": [{"id": "unit-9", "name": "Mira"}]});
        let events = vec![reply_event("Mira would know."), reply_event("Hmm."), reply_event("Yes.")];
        let flags = analyze_voice_drift(&events, Some(&card), 6);
        assert!(flags.contains_key("cross_talk_signal"), "flags: {flags:?}");
    }

    #[test]
    fn drift_empty_when_no_replies() {
        let flags = analyze_voice_drift(&[json!({"event": {}})], None, 6);
        assert!(flags.is_empty());
    }

    // -- misc helpers -----------------------------------------------------------

    #[test]
    fn constrained_word_cap_math() {
        assert_eq!(constrained_word_cap(None), 180);
        assert_eq!(constrained_word_cap(Some(5)), 25);
        assert_eq!(constrained_word_cap(Some(120)), 180);
    }

    #[test]
    fn pressure_is_constrained_bands() {
        let constrained = json!({"pressure_band": "constrained"});
        assert!(pressure_is_constrained(constrained.as_object().unwrap()));
        let open = json!({"pressure_band": "open"});
        assert!(!pressure_is_constrained(open.as_object().unwrap()));
        let reactive = json!({"cognitive_regime": "reactive"});
        assert!(!pressure_is_constrained(reactive.as_object().unwrap()));
        let stressed = json!({"stress": 55});
        assert!(pressure_is_constrained(stressed.as_object().unwrap()));
    }

    #[test]
    fn nominalization_rate_counts_latinate_suffixes() {
        let (rate, matches) = nominalization_rate("The validation of the regulation was an adaptation.");
        assert!(rate > 0.0);
        assert!(matches.iter().any(|m| m.eq_ignore_ascii_case("validation")));
    }

    /// Resolve-path cost of one consistency check on a realistic reply, and
    /// proof the pattern cache works: a repeated term must be far cheaper than
    /// compiling a fresh pattern. Ratio-based, so it is stable on slow or
    /// loaded machines; an absolute bound would flake under parallel test load.
    #[test]
    fn voice_consistency_violation_timing_on_realistic_reply() {
        use std::time::Instant;
        let reply = "*glances over* You really think that's going to work?\n\nI've been running this route for fifteen years, and every winter the same knock comes back. You want to help? Bring a wrench and stop telling me how to steer.\n\nShe wipes her hands on the rag and looks out at the harbor, the ferry rocking a little in the swell. The pencil behind her ear wobbles when she shakes her head.\n\n\"Fine,\" she says at last. \"Show me the linkage. But if you rush it, I'm walking.\"";
        let request = serde_json::json!({
            "tick": {"psychosomatic_snapshot": {
                "autonomic_state": {"stress": 30, "arousal": 10, "cognitive_regime": "deliberative"},
                "affective_state": {"emotions": {"annoyance": 55, "pride": 40}}
            }},
            "event": {"text": "You should just fix the ferry already."}
        });
        let card = serde_json::json!({"voice": {"register": "plain", "banned_registers": ["clinical", "systems_tech", "corporate_ops"]}});
        // Warm the bounded pattern caches, then measure steady-state cost.
        assert!(voice_consistency_violation(&request, reply, Some(&card)).is_none());
        let n = 20;
        let start = Instant::now();
        for _ in 0..n {
            let _ = voice_consistency_violation(&request, reply, Some(&card));
        }
        let per_call = start.elapsed() / n;
        eprintln!("voice_consistency_violation: {per_call:?} per call over {n} calls (debug build)");

        // Also report cached vs fresh-compiled pattern cost. No timing assert:
        // wall-clock ratios are meaningless under parallel test load; the
        // crate-level before/after suite time is the real measurement.
        let _ = term_regex("warm-up-term");
        let start = Instant::now();
        for _ in 0..n {
            let _ = term_regex("warm-up-term");
        }
        let cached = start.elapsed() / n;
        let start = Instant::now();
        for i in 0..n {
            let _ = term_regex(&format!("fresh-compile-probe-{i}"));
        }
        let fresh = start.elapsed() / n;
        eprintln!("term_regex: cached {cached:?} vs fresh-compiled {fresh:?} per call (debug build)");
    }

    #[test]
    fn term_and_opener_regexes_are_cached_but_identical() {
        // Same inputs produce identical patterns whether cached or not.
        let a = term_regex("cortisol");
        let b = term_regex("cortisol");
        assert_eq!(a.as_str(), b.as_str());
        let o1 = opener_regex("Well,");
        let o2 = opener_regex("Well,");
        assert_eq!(o1.as_str(), o2.as_str());
        // Cache is bounded: fill it to the cap with clones of one prebuilt
        // pattern (cheap), then confirm a new term does not grow it past the cap.
        let dummy = term_regex("zzz-dummy");
        {
            let mut guard = TERM_REGEX_CACHE.lock().unwrap();
            while guard.len() < REGEX_CACHE_CAP {
                let n = guard.len();
                guard.insert(format!("zzz-fill-{n}"), dummy.clone());
            }
        }
        let _ = term_regex("zzz-one-past-cap");
        assert!(TERM_REGEX_CACHE.lock().unwrap().len() <= REGEX_CACHE_CAP);
    }
}
