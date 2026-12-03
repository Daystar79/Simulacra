"""Build a starter Simulacra card and provision its private Golem profile."""

import argparse
import copy
import json
import re
import sys
import tempfile
import unicodedata
from pathlib import Path

import yaml

from golem_cards import CARD_DEFAULTS
from golem_loop import initialize_profile
from golem_loop_modules.db import character_database
from golem_paths import REALM_DATA_PATH


REALM_CHOICES = (
    ("I", "hold onto safety, roots, or belonging"),
    ("II", "restore order or rely on structure"),
    ("III", "defend or discover who they are"),
    ("IV", "act decisively and shape what happens"),
    ("V", "make sense of patterns from their past"),
    ("VI", "care for others or repair a bond"),
    ("VII", "stay present and respond to what is here"),
    ("VIII", "reconcile parts of themselves that pull apart"),
    ("IX", "face a transition or an uncertain next step"),
    ("X", "carry what they have learned back into ordinary life"),
)


def ask(prompt):
    print(prompt, end=" ", file=sys.stderr, flush=True)
    line = sys.stdin.readline()
    if not line:
        raise EOFError
    return line.strip()


def character_id_from_name(name):
    normalized = unicodedata.normalize("NFKD", name).encode("ascii", "ignore").decode()
    return re.sub(r"[^a-z0-9]+", "_", normalized.lower()).strip("_")


def interview(characters_dir, explicit_id):
    name = ask("What is the character’s name?")
    while not name:
        name = ask("Enter a name to continue.")
    character_id = explicit_id or character_id_from_name(name)
    if not character_id:
        character_id = ask("Choose a lowercase profile ID for this name.")
    db = character_database(characters_dir, character_id)
    if db.parent.exists() and any(db.parent.iterdir()):
        raise ValueError(f"Character directory already contains files: {db.parent}")

    age_answer = ask("How old are they? Enter a whole number or leave blank for unknown.")
    while age_answer and not re.fullmatch(r"[0-9]{1,4}", age_answer):
        age_answer = ask("Enter their age as a whole number or leave it blank.")
    age = int(age_answer or 0)
    confirmed_adult = age >= 18 and ask("Is their adult age established in canon? [y/N]").lower() in ("y", "yes")
    objective = ask("What do they want to accomplish? Leave blank if still open.")
    reason = ask("Why does it matter to them? Leave blank if unknown.") if objective else ""
    bias = ask("What do they tend to assume when under pressure? Leave blank to skip.")
    voice = ask("How do they sound when they speak? Leave blank to skip.")
    enjoyment = ask("What do they enjoy on their own? Separate interests with semicolons, or leave blank.")

    names = yaml.safe_load(REALM_DATA_PATH.read_text(encoding="utf-8"))["realms"]
    print("Which response feels most like this character under pressure?", file=sys.stderr)
    for key, description in REALM_CHOICES:
        print(f"  {key} {names[key]['name']} · {description}", file=sys.stderr)
    realm = ask("Realm [X if undecided]").upper() or "X"
    while realm not in names:
        realm = ask("Choose a Realm from the list [X if undecided].").upper() or "X"

    card = copy.deepcopy(CARD_DEFAULTS)
    card.update(character_id=character_id, name=name, age=age, canon_adult=confirmed_adult,
                active_focus=f"Realm {realm} — {names[realm]['name']}", cognitive_bias=bias,
                pleasure_sources=[item.strip() for item in enjoyment.split(";") if item.strip()])
    if voice:
        card["voice"]["baseline"] = voice
    if objective:
        card["goals"]["primary_goal"] = {"objective": objective}
        if reason:
            card["motivations"]["primary_motivation"] = {"reason": reason}
            card["goals"]["primary_goal"]["motivation"] = "primary_motivation"
    return card


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--characters-dir", type=Path, required=True, help="Root of the private profiles")
    parser.add_argument("--character-id", help="Override the profile ID derived from the name")
    parser.add_argument("--preview", action="store_true", help="Print the draft YAML without writing files")
    args = parser.parse_args()
    try:
        card = interview(args.characters_dir, args.character_id)
        draft = yaml.safe_dump(card, sort_keys=False, allow_unicode=True)
        if args.preview:
            print(draft, end="")
            return 0
        destination = args.characters_dir / card["character_id"]
        print(f"Draft for {card['name']} · {card['active_focus']} · {destination}", file=sys.stderr)
        if ask("Create this profile? [y/N]").lower() not in ("y", "yes"):
            return 0
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "character.yaml"
            source.write_text(draft, encoding="utf-8")
            profile = initialize_profile(args.characters_dir, card["character_id"], source)
        print(json.dumps(profile, ensure_ascii=False))
    except (EOFError, KeyboardInterrupt):
        print("\nCard builder cancelled.", file=sys.stderr)
        return 1
    except (ValueError, OSError) as exc:
        print(f"Card builder: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
