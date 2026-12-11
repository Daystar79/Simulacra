#!/usr/bin/env python3
"""Validate a psychosomatic state JSON against Framework/Schemas/psychosomatic_state.json.

Uses the stdlib only (no jsonschema dependency). The schema file is the
single source of truth: validate() is a small generic interpreter for the
JSON Schema keywords the framework schema uses (type, enum, required,
properties, additionalProperties, items, minItems, minimum, maximum, anyOf).
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_SCHEMA = ROOT / "Framework" / "Schemas" / "psychosomatic_state.json"
EXAMPLE = ROOT / "Framework" / "Schemas" / "examples" / "psychosomatic_state.example.json"


def load_json(path: Path) -> Any:
    with path.open(encoding="utf-8") as f:
        return json.load(f)


_JSON_TYPES = {
    "object": lambda v: isinstance(v, dict),
    "array": lambda v: isinstance(v, list),
    "string": lambda v: isinstance(v, str),
    "integer": lambda v: isinstance(v, int) and not isinstance(v, bool),
    "boolean": lambda v: isinstance(v, bool),
    "number": lambda v: isinstance(v, (int, float)) and not isinstance(v, bool),
}


def _check(node: Any, schema: dict, path: str, errors: list[str]) -> None:
    label = path or "$"

    if "anyOf" in schema and not any(not _probe(node, alt) for alt in schema["anyOf"]):
        errors.append(f"{label}: does not match any allowed alternative")

    expected = schema.get("type")
    if expected is not None and expected in _JSON_TYPES and not _JSON_TYPES[expected](node):
        errors.append(f"{label}: expected {expected}, got {type(node).__name__}")
        return

    if "enum" in schema and node not in schema["enum"]:
        errors.append(f"{label}: invalid value {node!r}")

    if isinstance(node, (int, float)) and not isinstance(node, bool):
        lo, hi = schema.get("minimum"), schema.get("maximum")
        if (lo is not None and node < lo) or (hi is not None and node > hi):
            if lo == 0 and hi == 100:
                errors.append(f"{label}: {node} out of range 0–100")
            else:
                errors.append(f"{label}: {node} out of range {lo}–{hi}")

    if isinstance(node, dict):
        for key in schema.get("required", []):
            if key not in node:
                errors.append(f"{label}: missing required key '{key}'")
        properties = schema.get("properties", {})
        for key, sub in properties.items():
            if key in node:
                _check(node[key], sub, f"{path}.{key}" if path else key, errors)
        extra = schema.get("additionalProperties", True)
        for key, value in node.items():
            if key in properties:
                continue
            if extra is False:
                errors.append(f"{label}: unexpected key '{key}'")
            elif isinstance(extra, dict):
                _check(value, extra, f"{path}.{key}" if path else key, errors)

    if isinstance(node, list):
        items = schema.get("items")
        if isinstance(items, dict):
            for index, element in enumerate(node):
                _check(element, items, f"{label}[{index}]", errors)
        min_items = schema.get("minItems")
        if min_items is not None and len(node) < min_items:
            errors.append(f"{label}: requires at least {min_items} items (got {len(node)})")


def _probe(node: Any, schema: dict) -> list[str]:
    errors: list[str] = []
    _check(node, schema, "", errors)
    return errors


def validate(state: dict, schema: dict) -> list[str]:
    errors: list[str] = []
    _check(state, schema, "", errors)
    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "state_file",
        nargs="?",
        type=Path,
        default=EXAMPLE,
        help=f"Path to state JSON or directory containing JSON states (default: example at {EXAMPLE.relative_to(ROOT)})",
    )
    parser.add_argument(
        "--schema",
        type=Path,
        default=DEFAULT_SCHEMA,
        help="Path to schema JSON",
    )
    args = parser.parse_args(argv)

    if not args.schema.is_file():
        print(f"Schema not found: {args.schema}", file=sys.stderr)
        return 2

    schema = load_json(args.schema)

    if args.state_file.is_dir():
        files = [p for p in sorted(args.state_file.rglob("*.json")) if p.resolve() != args.schema.resolve()]
        if not files:
            print(f"No JSON files found in {args.state_file}")
            return 0
        total_errors = 0
        for f in files:
            try:
                state = load_json(f)
            except Exception as e:
                print(f"INVALID (JSON decode error: {e}) — {f}")
                total_errors += 1
                continue
            if not isinstance(state, dict):
                print(f"INVALID (root must be object) — {f}")
                total_errors += 1
                continue
            errors = validate(state, schema)
            if errors:
                print(f"INVALID ({len(errors)} issue(s)) — {f}")
                for e in errors:
                    print(f"  - {e}")
                total_errors += 1
            else:
                print(f"OK — {f}")
        return 1 if total_errors > 0 else 0

    if not args.state_file.is_file():
        print(f"State file not found: {args.state_file}", file=sys.stderr)
        return 2

    try:
        state = load_json(args.state_file)
    except Exception as e:
        print(f"INVALID (JSON decode error: {e}) — {args.state_file}")
        return 1
    if not isinstance(state, dict):
        print("State root must be a JSON object", file=sys.stderr)
        return 1

    errors = validate(state, schema)
    if errors:
        print(f"INVALID ({len(errors)} issue(s)) — {args.state_file}")
        for e in errors:
            print(f"  - {e}")
        return 1

    print(f"OK — {args.state_file}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
