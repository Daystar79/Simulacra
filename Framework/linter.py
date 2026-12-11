#!/usr/bin/env python3
"""
Psyche Matrix Framework Linter
------------------------------
Scans drafted prose files or directories for system leaks, psychological jargon,
banned dialogue markers, and repetitive filler phrases.
"""

import os
import re
import sys
import argparse
from pathlib import Path
from typing import Any, Dict, List, Tuple, Optional

try:
    import yaml
except ImportError:  # pragma: no cover
    yaml = None  # type: ignore[assignment]

RULES_INDEX_PATH = Path(__file__).resolve().parent / "rules_index.yaml"
_SCRIPTS_DIR = Path(__file__).resolve().parents[1] / "scripts"
if _SCRIPTS_DIR.is_dir() and str(_SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(_SCRIPTS_DIR))
try:
    import golem_voice  # type: ignore[import-not-found]
except ImportError:  # pragma: no cover
    golem_voice = None  # type: ignore[assignment]


def _load_rules_index(path: Path = RULES_INDEX_PATH) -> Dict[str, Any]:
    """Load canonical rule lists from Framework/rules_index.yaml when available."""
    if yaml is None or not path.is_file():
        return {}
    try:
        data = yaml.safe_load(path.read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except Exception:
        return {}


def _build_rules_patterns(rules: Dict[str, Any]) -> Tuple[List[Tuple[re.Pattern, str, str]], List[Tuple[re.Pattern, str, str]]]:
    psych_labels = (
        rules.get("system_integrity", {}).get("hard_bans", {}).get("psychological_labels")
        or [
            "trauma", "reframe", "coping mechanism", "emotional wound", "active wound",
            "psychological wound", "emotional trigger", "psychological trigger",
            "wound trigger", "cognitive gift", "sacred anchor", "virtue lens",
            "self-actualization", "empowerment", "safe space", "healing journey",
        ]
    )
    psych_alts = [
        r"self-actualiz\w+" if label == "self-actualization" else re.escape(label)
        for label in psych_labels
    ]
    psych_pattern = (
        re.compile(r"\b(" + "|".join(psych_alts) + r")\b", re.IGNORECASE),
        "Psychological Labels (Therapy Speak)",
        "Psychological/therapy labels (show body instead)",
    )

    banned_markers = (
        rules.get("dialogue", {}).get("banned_markers")
        or ["whispered", "Are you okay?", "I understand how you feel", "I feel like", "said gently"]
    )
    marker_patterns: List[Tuple[re.Pattern, str, str]] = []
    for marker in banned_markers:
        if marker.endswith("?"):
            pat = re.compile(r"\b" + re.escape(marker[:-1]) + r"\??", re.IGNORECASE)
        else:
            pat = re.compile(r"\b" + re.escape(marker) + r"\b", re.IGNORECASE)
        marker_patterns.append((pat, "Dialogue Tags & Markers", f"Banned dialogue marker '{marker}'"))

    watchlist = (
        rules.get("cleanup_pass", {}).get("watchlist")
        or ["looked at", "for a moment", "said quietly", "genuinely", "already"]
    )
    watchlist_patterns: List[Tuple[re.Pattern, str, str]] = []
    seen_watch = set()
    for term in list(watchlist) + ["a long moment"]:
        key = term.casefold()
        if key in seen_watch:
            continue
        seen_watch.add(key)
        cat = "Dialogue Tags & Markers" if key == "said quietly" else "Filler Phrases (Watchlist)"
        watchlist_patterns.append((re.compile(r"\b" + re.escape(term) + r"\b", re.IGNORECASE), cat, f"Repetitive filler '{term}'"))

    return [psych_pattern], marker_patterns + watchlist_patterns


_RULES_INDEX = _load_rules_index()
_YAML_LEAK_PATTERNS, _YAML_BANNED_PATTERNS = _build_rules_patterns(_RULES_INDEX)

# Pre-compile regex patterns for performance optimization
# Define regex patterns for system leaks and psychological jargon
SYSTEM_LEAKS_PATTERNS: List[Tuple[re.Pattern, str, str]] = [
    (re.compile(r"\bRealm (I|II|III|IV|V|VI|VII|VIII|IX|X|\d+)\b", re.IGNORECASE), "Framework Jargon", "Realm [N] references on-page"),
    (re.compile(r"\bFocus Lock\b", re.IGNORECASE), "Framework Jargon", "Focus Lock status leak"),
    (re.compile(r"\bBias State\b", re.IGNORECASE), "Framework Jargon", "Bias State status leak"),
    (re.compile(r"\b(DEFENSIVE_ACTIVE|GENERATIVE_ACTIVE|DORMANT)\b"), "Framework Jargon", "Internal bias activation state leak"),
    (re.compile(r"\btransformation_weights\b", re.IGNORECASE), "Framework Jargon", "transformation_weights leak"),
    (re.compile(r"\btransformation_history\b", re.IGNORECASE), "Framework Jargon", "transformation_history leak"),
    (re.compile(r"\bPrism Distortion\b", re.IGNORECASE), "Framework Jargon", "Prism Distortion engine reference"),
    (re.compile(r"\bGenerative Prism\b", re.IGNORECASE), "Framework Jargon", "Generative Prism engine reference"),
    (re.compile(r"\bGreat Wheel\b", re.IGNORECASE), "Framework Jargon", "Great Wheel reference"),
    (re.compile(r"\b(cognitive_regime|bypassed_reactive|polyvagal_mode|ventral_grounded|sympathetic_mobilized|dorsal_freeze|dissociated_tunnel)\b", re.IGNORECASE), "Engine Circuit & Polyvagal Labels", "Autonomic polyvagal / cognitive regime status leak"),
    (re.compile(r"\b(subconscious_visceral_truth|conscious_rationalization|internal_friction|relational_momentum|relational_ambivalence|sensory_tunneling)\b", re.IGNORECASE), "Engine Inner Split / State Labels", "Inner split / state variable leak"),
    (re.compile(r"\b(mask_strain|mask_fracture|fracture_tell|facade_type)\b", re.IGNORECASE), "Social Mask Engine Labels", "Social mask engine label leak"),
    (re.compile(r"\bdefense_posture\b", re.IGNORECASE), "Defense Posture Engine Labels", "defense_posture engine reference"),
    *_YAML_LEAK_PATTERNS,
    (re.compile(r"\bDebt Ledger\b", re.IGNORECASE), "Engine Bias & Gift Names", "Debt Ledger bias name leak"),
    (re.compile(r"\bSaviour Complex\b", re.IGNORECASE), "Engine Bias & Gift Names", "Saviour Complex bias name leak"),
    (re.compile(r"\bSystem Architect\b", re.IGNORECASE), "Engine Bias & Gift Names", "System Architect bias name leak"),
    (re.compile(r"\bMirror (bias|reflector)\b", re.IGNORECASE), "Engine Bias & Gift Names", "Mirror bias name leak"),
    (re.compile(r"\b(Insulation|Dissolution)\s+(bias|engine|state|mechanism|complex)\b", re.IGNORECASE), "Engine Bias & Gift Names", "Insulation/Dissolution bias name leak"),
    (re.compile(r"\bSacred Stewardship\b", re.IGNORECASE), "Engine Bias & Gift Names", "Sacred Stewardship gift name leak"),
    (re.compile(r"\bTrue Sanctuary\b", re.IGNORECASE), "Engine Bias & Gift Names", "True Sanctuary gift name leak"),
    (re.compile(r"\bIlluminated Symmetry\b", re.IGNORECASE), "Engine Bias & Gift Names", "Illuminated Symmetry gift name leak"),
    (re.compile(r"\bResonant Truth\b", re.IGNORECASE), "Engine Bias & Gift Names", "Resonant Truth gift name leak"),
    (re.compile(r"\bSanctuary Bridge\b", re.IGNORECASE), "Engine Bias & Gift Names", "Sanctuary Bridge gift name leak"),
    (re.compile(r"\bThreshold Vision\b", re.IGNORECASE), "Engine Bias & Gift Names", "Threshold Vision gift name leak"),
    (re.compile(r"\b(look up|database|search the web|search web|as an AI|my database|retriev\w+ records|external search)\b", re.IGNORECASE), "Out-of-Character Lookup / Temporal Leaks", "Out-of-character AI lookup / temporal leak"),
    (re.compile(r"\b(it'?s important to remember|to be fair|let'?s look at this|while that is a common|actually, from a|safety guidelines?|safety protocols?|respectful conversation|inappropriate content|moral perspective|ethical considerations?|cannot fulfill this request)\b", re.IGNORECASE), "AI Safety / Preachy Tone Leaks", "AI safety tone / preachiness / correction leak"),
]

# Pre-compile banned phrases patterns
BANNED_PHRASES_PATTERNS: List[Tuple[re.Pattern, str, str]] = [
    *_YAML_BANNED_PATTERNS,
    (re.compile(r"^\s*(A\s+beat|Beat)\.\s*$", re.MULTILINE | re.IGNORECASE), "Pattern Limits", "Banned standalone beat — replace with physical reaction"),
    (re.compile(r"\[(tell|jaw\s+tightens?|blinks?|sighs?|swallows?|somatic)[^\]]*\]", re.IGNORECASE), "Formatting / Somatics", "Bracketed somatic direction — fold tells into prose without brackets"),
    (re.compile(r"\bproximity flag\b", re.IGNORECASE), "Document Bleed", "Document bleed term 'proximity flag'"),
    (re.compile(r"\b(wound|trigger|mirror|gift|virtue|insulation|dissolution)\b", re.IGNORECASE), "Contextual Watchlist (Warning Only)", "Watchlist term (verify context does not leak framework/therapy jargon)"),
]

# Continuous action separators rule
ACTION_SEPARATORS = re.compile(r"^---$")

def _load_card(card_path: str, slug: Optional[str] = None) -> Dict[str, Any]:
    if yaml is None:
        raise RuntimeError("PyYAML is required for --card auditing.")
    raw = yaml.safe_load(Path(card_path).read_text(encoding="utf-8"))
    if not isinstance(raw, dict):
        raise ValueError("Character card must be a YAML mapping")
    if isinstance(raw.get("characters"), dict):
        cards = raw["characters"]
        key = slug or next(iter(cards), None)
        if key not in cards or not isinstance(cards[key], dict):
            raise ValueError(f"Slug '{key}' not found in card pack")
        return cards[key]
    return raw


def audit_file(filepath: str, card: Optional[Dict[str, Any]] = None) -> List[Dict[str, Any]]:
    """Audits a single file and returns a list of findings."""
    findings: List[Dict[str, Any]] = []
    
    try:
        with open(filepath, 'r', encoding='utf-8') as f:
            lines = f.readlines()
    except Exception as e:
        return [{"line": 0, "type": "Error", "message": f"Could not read file: {e}"}]
        
    hr_count = 0
    
    # First, let's detect if frontmatter is present at the start of the file
    has_frontmatter = len(lines) > 0 and lines[0].strip() == "---"
    frontmatter_end_line = -1
    
    if has_frontmatter:
        # Search for the closing '---'
        for line_idx in range(1, len(lines)):
            if lines[line_idx].strip() == "---":
                frontmatter_end_line = line_idx + 1 # 1-indexed
                break
                
    for line_idx, line in enumerate(lines, start=1):
        # Handle YAML frontmatter (skip checking leaks/fillers in headers)
        if has_frontmatter:
            if frontmatter_end_line != -1:
                if line_idx <= frontmatter_end_line:
                    # Skip all checks inside frontmatter
                    # Frontmatter '---' delimiters are NOT continuous action breaks
                    continue
            else:
                # Malformed frontmatter (never closed)
                if line_idx == 1:
                    findings.append({
                        "line": 1,
                        "type": "Formatting Violation",
                        "category": "YAML Frontmatter",
                        "match": "---",
                        "message": "Malformed YAML frontmatter. The opening '---' was never closed."
                    })
                # If malformed, we check everything except line 1
                if line.strip() == "---" and line_idx > 1:
                    hr_count += 1
                    
        # Check for horizontal rules using compiled ACTION_SEPARATORS
        if ACTION_SEPARATORS.match(line.strip()):
            hr_count += 1
            
        if has_frontmatter and frontmatter_end_line != -1 and line_idx <= frontmatter_end_line:
            continue
            
        # 1. Audit System Leaks (using pre-compiled patterns)
        critical_spans = []
        for compiled_pattern, category, desc in SYSTEM_LEAKS_PATTERNS:
            matches = compiled_pattern.finditer(line)
            for match in matches:
                critical_spans.append(match.span())
                findings.append({
                    "line": line_idx,
                    "type": "System Leak",
                    "category": category,
                    "match": match.group(0),
                    "message": desc
                })
                    
        # 2. Audit Banned Phrases (using pre-compiled patterns)
        for compiled_pattern, category, desc in BANNED_PHRASES_PATTERNS:
            matches = compiled_pattern.finditer(line)
            for match in matches:
                # Avoid overlapping warning findings if the text is already flagged as a critical leak
                start, end = match.span()
                if any(c_start <= start < c_end or c_start < end <= c_end for c_start, c_end in critical_spans):
                    continue
                findings.append({
                    "line": line_idx,
                    "type": "Banned/Filler Phrase",
                    "category": category,
                    "match": match.group(0),
                    "message": desc
                })
                    
    # 3. Check for excess horizontal rules (excluding frontmatter)
    actual_hr_count = hr_count
    # Frontmatter '---' lines are not counted in hr_count, so no adjustment needed
    
    if actual_hr_count > 2:
        findings.append({
            "line": 0,
            "type": "Formatting Violation",
            "category": "Continuous Action Break",
            "match": "---",
            "message": f"Found {actual_hr_count} horizontal rules. Rules must never separate continuous real-time action (use standard paragraph breaks instead)."
        })

    if card is not None and golem_voice is not None:
        body_start = frontmatter_end_line if (has_frontmatter and frontmatter_end_line != -1) else 0
        body_text = "".join(lines[body_start:])
        for vf in golem_voice.audit_text_with_card(body_text, card):
            vf["line"] = vf["line"] + body_start
            findings.append(vf)

    return findings

DOC_FILES = {
    "README.md",
    "CHANGELOG.md",
    "PROJECT_SCOPE.md",
    "DISCLAIMER.md",
    "LICENSE",
}

IGNORED_DIR_NAMES = {
    ".git",
    ".system_generated",
    "__pycache__",
    "Characters",
    "Framework",
    "Simulator",
    "Images",
    "Releases",
    "Build",
    "Research",
    "node_modules",
    ".obsidian",
}


def iter_target_files(path: str, extensions: Optional[List[str]] = None):
    """Yield auditable file paths recursively under a directory."""
    if extensions is None:
        extensions = [".md", ".txt"]
    for root, dirs, files in os.walk(path):
        # Prune ignored directories from traversal
        dirs[:] = [d for d in dirs if d not in IGNORED_DIR_NAMES]
        rel_root = os.path.relpath(root, path)
        root_parts = rel_root.split(os.path.sep)
        if any(ignored in root_parts for ignored in IGNORED_DIR_NAMES):
            continue
        for file in files:
            if file in DOC_FILES or file.startswith("_template") or file.startswith("."):
                continue
            if any(file.endswith(ext) for ext in extensions):
                yield os.path.join(root, file)


def audit_directory(path: str, extensions: Optional[List[str]] = None, card: Optional[Dict[str, Any]] = None) -> Tuple[Dict[str, List[Dict[str, Any]]], int]:
    """Recursively audits a directory for matching file extensions.
    Returns a tuple: (results_dict, audited_count)"""
    results: Dict[str, List[Dict[str, Any]]] = {}
    audited_count: int = 0
    for filepath in iter_target_files(path, extensions):
        audited_count += 1
        findings = audit_file(filepath, card=card)
        if findings:
            results[filepath] = findings
    return results, audited_count


def main():
    parser = argparse.ArgumentParser(description="Psyche Matrix Prose Linter")
    parser.add_argument("target", help="File or directory path to audit")
    parser.add_argument("--ext", help="File extensions to scan (comma-separated, default: .md,.txt)", default=".md,.txt")
    parser.add_argument("--only-critical", action="store_true", help="Report only critical system leaks")
    parser.add_argument("--broadcast", action="store_true", help="Also check broadcast skit constraints (banned openers, clinical drill leaks)")
    parser.add_argument("--card", help="Optional character card YAML for per-character voice and register enforcement", default=None)
    parser.add_argument("--slug", help="Optional character slug when --card points to a multi-character pack", default=None)
    parser.add_argument("--json", action="store_true", help="Output results in JSON format")

    args = parser.parse_args()

    card_data: Optional[Dict[str, Any]] = None
    if args.card:
        try:
            card_data = _load_card(args.card, args.slug)
        except Exception as exc:
            print(f"Error: Could not load character card: {exc}", file=sys.stderr)
            sys.exit(1)

    target_path = os.path.abspath(args.target)
    if not os.path.exists(target_path):
        print(f"Error: Target path does not exist: {target_path}", file=sys.stderr)
        sys.exit(1)

    extensions = [ext.strip() if ext.startswith('.') else f".{ext.strip()}" for ext in args.ext.split(',')]

    total_findings = 0
    file_count = 0
    has_critical = False
    files_with_findings = 0

    if os.path.isdir(target_path):
        results, audited_count = audit_directory(target_path, extensions, card=card_data)
        file_count = audited_count
    else:
        file_count = 1
        findings = audit_file(target_path, card=card_data)
        results = {target_path: findings} if findings else {}

    if args.broadcast:
        bc_patterns = [
            (re.compile(r'(^|["“])\s*Of course\.', re.IGNORECASE), "Broadcast Style", "Banned 'Of course.' opener"),
            (re.compile(r'\b(exact deficit|mechanics under repetition|repeat the baseline|center-rail|execute one|inventory|curriculum)\b', re.IGNORECASE), "Broadcast Register Leak", "Clinical/corporate/trainer diction in broadcast skit"),
            (re.compile(r'\bunhurried\b', re.IGNORECASE), "Broadcast Filler", "Overused card-parroted adjective 'unhurried'"),
        ]
        targets = list(iter_target_files(target_path, extensions)) if os.path.isdir(target_path) else [target_path]
        for fp in targets:
            with open(fp, "r", encoding="utf-8") as f_bc:
                for idx_bc, line_bc in enumerate(f_bc, 1):
                    for pat, cat, msg in bc_patterns:
                        m_bc = pat.search(line_bc)
                        if m_bc:
                            results.setdefault(fp, []).append({"line": idx_bc, "type": "Broadcast Constraint", "category": cat, "match": m_bc.group(0), "message": msg})

    critical_types = ("System Leak", "Broadcast Constraint", "Voice Violation")
    filtered_results: Dict[str, List[Dict[str, Any]]] = {}
    for filepath, findings in results.items():
        if args.only_critical:
            f_list = [f for f in findings if f.get("type") in critical_types]
        else:
            f_list = findings
        if f_list:
            filtered_results[filepath] = f_list
            total_findings += len(f_list)
            if any(f.get("type") in critical_types for f in f_list):
                has_critical = True

    files_with_findings = len(filtered_results)

    if args.json:
        import json
        payload = {
            "target": target_path,
            "audited_files": file_count,
            "files_with_findings": files_with_findings,
            "total_findings": total_findings,
            "has_critical_leaks": has_critical,
            "results": filtered_results,
        }
        print(json.dumps(payload, indent=2))
        sys.exit(1 if has_critical else 0)

    print("==================================================")
    print("      Psyche Matrix Framework Prose Linter        ")
    print("==================================================")
    print(f"Scanning target: {target_path}")
    print(f"Extensions: {', '.join(extensions)}")
    print("--------------------------------------------------")

    for filepath, findings in filtered_results.items():
        rel_path = os.path.relpath(filepath, target_path) if os.path.isdir(target_path) else os.path.basename(filepath)
        print(f"\n[!] File: {rel_path} ({len(findings)} findings)")
        for f in findings:
            line_str = f"Line {f['line']}" if f['line'] > 0 else "File-level"
            print(f"    - {line_str} | [{f['type']}] ({f['category']}): Found '{f['match']}' -> {f['message']}")

    print("\n--------------------------------------------------")
    findings_context = f" ({files_with_findings} file(s) with findings)" if files_with_findings > 0 else ""
    print(f"Scan complete. Audited {file_count} file(s){findings_context} with {total_findings} total finding(s).")

    if total_findings > 0:
        if has_critical:
            print("[STATUS] FAIL: Critical system leaks detected. Cleanup required before saving.")
            sys.exit(1)
        else:
            print("[STATUS] WARNING: Non-critical filler/banned phrases detected.")
            sys.exit(0)
    else:
        print("[STATUS] PASS: Prose is clean and compliant with framework standards.")
        sys.exit(0)

if __name__ == "__main__":
    main()
