# Simulacra bugs — Dec 2, 2026

## 1. Log template datetime crash (first run dies)
- `Characters/_log_template.yaml` has an unquoted `updated_at`. PyYAML loads it as a `datetime`.
- `scripts/golem_loop_modules/cache.py` (~line 82, `_store_character_cache`) `json.dumps` the hydrated log and raises `TypeError: Object of type datetime is not JSON serializable`.
- Fix: have init start with an empty log (no template needed with the SQLite db), and add `default=str` to the cache `json.dumps` as a guard for old logs.

## 2. Hunger/fatigue nag at low values
- Hunger, fatigue and sleep debt get appended to the `feels` string whenever the value is above zero, so hunger 18 shows up as a cue every turn (`recent_cues` fills with "hunger (stomach)").
- `suggested_evaluation` only flips at >= 60, so the two disagree.
- Fix: threshold the feels-string cues (around 40 for hunger), ideally card-tunable.

## 3. Meals and activities never enter memory unless the host logs them
- Not a code bug, but a docs gap: eating and sleeping only count if the host logs `food_intake` / `activity`. A bare number reset means she never knows she ate.
- Fix: spell this out in the host docs / TURN guide, with an example meal event.

## 4. Tests
- 2 in-place-update tests failed on the box because a deploy subprocess couldn't import PyYAML (probably runs outside the venv). Check the subprocess uses `sys.executable`.

## 5. Packaging / repo hygiene
- No `requirements.txt` / `pyproject.toml` (PyYAML at least).
- `PROJECT_SCOPE.md` still has local `file:///mnt/Books/...` paths.
- README examples use personal character slugs; swap for a demo character.
- PRIVACY: the LICENSE Required Notice, README contact email and GitHub display name still use the alias, not Robert Weast.
- GitHub: add a description and topics.

## 6. Idle events give the character nothing to act on
- Idle/heartbeat prepares are a bare "time passed", so the character has no reason to act and just sleeps or sits (seen with Talia on Muse and Golem).
- Fix: include a small world stimulus plus options (read, create, check projects, message someone) in idle prepares, ideally drawn from the card's interests and open projects.

## Planned
- Card builder script: plain questions, Ten Realms placement, writes a valid card, empty log, runs init.
