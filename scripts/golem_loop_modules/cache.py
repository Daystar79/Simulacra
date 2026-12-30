"""Resident character hydration, runtime config, and setup."""

from __future__ import annotations

import hashlib
import json
import sqlite3
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

import yaml

_scripts_dir = str(Path(__file__).resolve().parents[1])
if _scripts_dir not in sys.path:
    sys.path.insert(0, _scripts_dir)

import golem  # noqa: E402
import relationship_memory  # noqa: E402
from golem_loop_modules import behavior  # noqa: E402
from golem_loop_modules.recall import cue_occurs
from golem_loop_modules.db import (  # noqa: E402
    check_character_files,
    clear_activity_and_archive,
    ensure_activity_schema,
    ensure_contact_indexes,
    ensure_durable_schema,
    import_log_yaml,
    load_durable,
    read_object,
)
from golem_loop_modules.projection import memory_cue_text  # noqa: E402

# Resident character instances. The hydrated character survives between
# cognitive wakes inside one host process; the persistent database remains
# the authoritative identity and health record. Memo hit does not copy:
# Golem's tick reads the shared instance and never writes into it, so a
# resident host avoids both the YAML parse and the deep-copy round trip.
_RESIDENT_CHARACTERS: dict[tuple, dict] = {}


def _character_cache_key(config, card_mtime, log_mtime):
    card_path = Path(config["card"])
    log_path = Path(config["log"]) if config.get("log") else None
    goal_changes = config.get("goal_changes") or {}
    return (
        str(card_path.resolve()), str(log_path.resolve()) if log_path else None,
        config.get("slug"), config.get("character_id"), card_mtime, log_mtime,
        json.dumps(goal_changes, sort_keys=True, default=str),
    )


def _ensure_character_cache_table(connection):
    connection.execute("""CREATE TABLE IF NOT EXISTS character_cache (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        data TEXT NOT NULL
    )""")


def _stored_character_cache(connection, key):
    """Read the persisted hydrate for cross-process CLI hosts; None when stale."""
    try:
        row = connection.execute("SELECT data FROM character_cache WHERE id = 1").fetchone()
    except sqlite3.OperationalError:
        return None
    if not row:
        return None
    stored = json.loads(row["data"])
    if not isinstance(stored, dict):
        return None
    if (stored.get("key") != list(key)):
        return None
    inner = stored.get("entry") or {}
    state, card, durable = inner.get("state"), inner.get("card"), inner.get("durable")
    if not isinstance(state, dict) or not isinstance(card, dict):
        return None
    state["_memory_version"] = json.dumps([key[1], key[5], key[6] if len(key) > 6 else None])
    entry = {"state": state, "card": card, "durable": durable}
    _RESIDENT_CHARACTERS[key] = entry
    return entry


def _store_character_cache(connection, key, entry):
    _ensure_character_cache_table(connection)
    connection.execute(
        "INSERT OR REPLACE INTO character_cache (id, data) VALUES (1, ?)",
        (json.dumps({"key": list(key), "entry": entry}, separators=(",", ":"), default=str),),
    )


def load_cached_character(config, connection=None):
    """Return the resident hydrated character, hydrating once and reusing thereafter.

    The returned (state, card, durable) objects are shared between calls for as
    long as the character files, character id, slug, and pending goal changes
    stay unchanged. Treat them as read-only: Golem ticks read the instance and
    never write into it. The persistent database, not the cache, is
    authoritative, and any change to the card or log mtime rehydrates.
    """
    card_path = Path(config["card"])
    log_path = Path(config["log"]) if config.get("log") else None
    card_mtime = card_path.stat().st_mtime_ns
    log_mtime = log_path.stat().st_mtime_ns if log_path and log_path.exists() else None
    # The database durable row is authoritative. A legacy YAML log is
    # imported once into the database and then only read as a fallback when
    # the database has no durable state yet.
    durable = None
    if connection is not None:
        ensure_durable_schema(connection)
        durable = load_durable(connection)
        if durable is None and log_path is not None:
            durable = import_log_yaml(connection, log_path)
    # Durable commits (memories, goal updates) change the row without touching
    # any file mtime, so the durable revision/timestamp joins the cache key. Read
    # just those two fields instead of parsing the whole durable blob per call.
    durable_stamp = None
    if connection is not None:
        try:
            row = connection.execute(
                "SELECT json_extract(data, '$.revision'), json_extract(data, '$.updated_at') "
                "FROM durable_state WHERE id=1").fetchone()
        except sqlite3.OperationalError:
            row = None
        durable_stamp = (row[0], row[1]) if row else None
    key = _character_cache_key(config, card_mtime, log_mtime) + (durable_stamp,)
    entry = _RESIDENT_CHARACTERS.get(key)
    if entry is not None:
        return entry["state"], entry["card"], entry["durable"]
    if connection is not None:
        entry = _stored_character_cache(connection, key)
        if entry is not None:
            return entry["state"], entry["card"], entry["durable"]
    card = golem.load_character(card_path, config.get("slug"))
    if config.get("profile"):
        verify_identity_core(config, card)
    if durable is not None:
        state = golem.overlay_durable(card, durable, goal_changes=config.get("goal_changes") or {})
    else:
        state, durable = golem.overlay_log(card, log_path, goal_changes=config.get("goal_changes") or {})
    check_character_files(config, card, durable)
    if config.get("character_id"):
        state["character_id"] = config["character_id"]
    state["_memory_version"] = json.dumps([key[1], key[5], durable_stamp])
    entry = {"card": card, "state": state, "durable": durable}
    _RESIDENT_CHARACTERS[key] = entry
    if connection is not None:
        _store_character_cache(connection, key, entry)
    return state, card, durable


def cached_identity(connection):
    """Owner fallback for legacy databases without a character id on the runtime row."""
    entry = None
    try:
        row = connection.execute("SELECT data FROM character_cache WHERE id = 1").fetchone()
        entry = json.loads(row["data"]) if row else None
    except sqlite3.OperationalError:
        entry = None
    if isinstance(entry, dict):
        inner = entry.get("entry") or {}
        state = inner.get("state") or {}
        if isinstance(state, dict) and state.get("character_id"):
            return state["character_id"]
    return None


def migrate_runtime_row(connection, config):
    """Move a legacy embedded character cache out of the runtime row (one-time)."""
    if "cached_character" not in config:
        return config
    legacy = config.pop("cached_character")
    _ensure_character_cache_table(connection)
    card_path = Path(config["card"])
    log_path = Path(config["log"]) if config.get("log") else None
    key = _character_cache_key(
        config,
        card_path.stat().st_mtime_ns if card_path.exists() else None,
        log_path.stat().st_mtime_ns if log_path and log_path.exists() else None,
    )
    stored = {
        "card_mtime": legacy.get("card_mtime"), "log_mtime": legacy.get("log_mtime"),
        "goal_changes": legacy.get("goal_changes"),
        "card": legacy.get("card"), "state": legacy.get("state"),
        "durable": legacy.get("durable"),
    }
    connection.execute("INSERT OR REPLACE INTO character_cache (id, data) VALUES (1, ?)",
                       (json.dumps({"key": list(key), "entry": stored}, separators=(",", ":"), default=str),))
    connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    return config


IDENTITY_SEED_FIELDS = (
    "name", "call_name", "birthday",
)

IDENTITY_EVOLVABLE_FIELDS = (
    "cognitive_bias", "cognitive_gift", "voice", "cultural_bias",
    "depth_of_knowledge", "history_anchors", "physical",
    "pleasure_sources", "physical_pleasure_sources", "sexual_pleasure_sources",
    "intimacy_boundaries", "co_residents",
)

IDENTITY_CORE_FIELDS = IDENTITY_SEED_FIELDS + IDENTITY_EVOLVABLE_FIELDS


def _hash_fields(card: dict, fields: tuple) -> str:
    core = {key: card[key] for key in fields if key in card}
    blob = json.dumps(core, sort_keys=True, ensure_ascii=False, default=str)
    return hashlib.sha256(blob.encode("utf-8")).hexdigest()


def identity_seed_hash(card: dict) -> str:
    """Hash of the immutable seed fields. Never changes after creation."""
    return _hash_fields(card, IDENTITY_SEED_FIELDS)


def identity_core_hash(card: dict) -> str:
    """Hash of all identity-core fields. May be updated via the sanctioned path."""
    return _hash_fields(card, IDENTITY_CORE_FIELDS)


def verify_identity_core(config: dict, card: dict) -> None:
    """Verify card integrity against stored hashes.

    The seed hash (name, birthday, call_name) must never change — a mismatch
    means outside tampering with the character's fundamental identity.
    Exception: a seed field that was absent at creation may be filled in once
    via the audited identity-update path (tracked in identity_seed_absent_fields).
    The core hash may differ if an authorized identity update was recorded
    (see authorize_identity_update); an unrecorded core-hash change is also
    tampering. The core hash is verified even when the seed diff is a fill-only
    change, so an unauthorized core edit cannot slip past alongside a pending
    seed fill.
    """
    stored_seed = config.get("identity_seed_hash")
    if stored_seed is not None and identity_seed_hash(card) != stored_seed:
        absent = set(config.get("identity_seed_absent_fields") or [])
        if not (absent and _seed_diff_is_fill_only(config, card, absent)):
            raise ValueError(
                "Character card seed identity (name, birthday) has changed. "
                "This cannot be altered through any sanctioned path."
            )
    stored_core = config.get("identity_core_hash")
    if stored_core is None:
        return
    current_core = identity_core_hash(card)
    if current_core != stored_core:
        authorized = config.get("identity_core_authorized_hashes", [])
        if current_core not in authorized:
            raise ValueError(
                "Character card identity core has changed outside the sanctioned path. "
                "Use the identity-update command to authorize legitimate identity evolution, "
                "or restore the original card fields."
            )


def _seed_diff_is_fill_only(config: dict, card: dict, absent: set) -> bool:
    """True when the seed hash differs only by filling in a previously-absent field."""
    stored_seed = config.get("identity_seed_hash")
    if stored_seed is None:
        return False
    # Reconstruct what the seed hash would be with the absent fields removed
    # from the current card; if it matches the stored hash, the only change
    # is that an absent field is now present.
    stripped = {k: v for k, v in card.items() if k not in absent}
    return identity_seed_hash(stripped) == stored_seed


def authorize_identity_update(connection, config: dict, card: dict, *, actor: str, reason: str) -> dict:
    """Sanctioned path for identity evolution: record the new core hash as authorized.

    This is how growth inside the system (shock, trauma, accumulated life) is
    legitimately reflected in the card: an explicit, audited update rather than
    silent adoption via mtime rehydrate. A seed field that was absent at
    creation (e.g. birthday) may be filled in once through this path.
    """
    new_core = identity_core_hash(card)
    new_seed = identity_seed_hash(card)
    stored_seed = config.get("identity_seed_hash")
    if stored_seed is not None and new_seed != stored_seed:
        absent = set(config.get("identity_seed_absent_fields") or [])
        if not (absent and _seed_diff_is_fill_only(config, card, absent)):
            raise ValueError("Seed identity fields (name, birthday) cannot be changed.")
        # Allow filling in a previously-absent seed field; record it.
        config["identity_seed_hash"] = new_seed
    authorized = config.setdefault("identity_core_authorized_hashes", [])
    if new_core not in authorized:
        authorized.append(new_core)
    config["identity_core_hash"] = new_core
    audit = config.setdefault("identity_update_audit", [])
    audit.append({
        "at": datetime.now(timezone.utc).isoformat(),
        "actor": actor,
        "reason": reason,
        "core_hash": new_core,
    })
    connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    return {"authorized": True, "core_hash": new_core, "audit_entries": len(audit)}


def build_identity_anchor(card, state):
    """Extract core identity and voice constraints without dumping full memories or history."""
    anchor = {
        key: card[key]
        for key in ("name", "call_name", "character_id", "cognitive_bias", "cognitive_gift", "voice",
                    "pleasure_sources", "physical_pleasure_sources", "co_residents")
        if key in card
    }
    # Culture and history are identity facts, like birthday: the character
    # should not have to recall them by cue. Carry them in the anchor so every
    # packet states them outright (they previously sat in the card where no
    # turn could see them, and only the leak detector referenced them).
    for key in ("cultural_bias", "depth_of_knowledge", "history_anchors", "physical"):
        if key in card:
            anchor[key] = card[key]
    # Birthday and age are identity facts, not memories: a character should
    # not have to recall them by cue. Carry them in the anchor so every
    # packet states them outright (added 2026-12-24 at Robert's direction —
    # without this, Talia's 2001-11-30 birthday sat in her card where no
    # turn could ever see it).
    birthday = card.get("birthday")
    if isinstance(birthday, str) and birthday.strip():
        anchor["birthday"] = birthday.strip()
    age = state.get("age") if isinstance(state, dict) else None
    if not (type(age) is int and age > 0):
        age = golem.card_age(card)
    if type(age) is int and age > 0:
        anchor["age"] = age
    boundaries = card.get("intimacy_boundaries")
    if isinstance(boundaries, list):
        boundaries = [item for item in boundaries if isinstance(item, str) and item.strip()]
        if boundaries:
            anchor["intimacy_boundaries"] = boundaries
    if golem.canon_adult(state) and card.get("sexual_pleasure_sources"):
        anchor["sexual_pleasure_sources"] = card["sexual_pleasure_sources"]
    for key in ("active_focus", "defense_posture", "social_facade"):
        if key in state:
            anchor[key] = state[key]
    # Secondary coping routes belong in the packet. The card's own list
    # wins; durable weights fill in when a card only carries numbers.
    anchors = card.get("latent_anchors")
    if isinstance(anchors, list) and anchors:
        anchor["latent_anchors"] = anchors
    elif state.get("latent_weights"):
        anchor["latent_anchors"] = [
            {"realm": str(key).replace("Realm_", ""), "weight": weight}
            for key, weight in state["latent_weights"].items()]
    return anchor


def extract_memory_cues(event, stimulus, memories):
    """Match stored memory cues against incoming event text for on-demand recall."""
    explicit = stimulus.get("memory_cues", [])
    seen = golem.cue_keys(explicit)
    conversation = stimulus.get("conversation", {})
    if not isinstance(conversation, dict):
        raise ValueError("Conversation must be an object")
    haystack = memory_cue_text(event, conversation)
    if not haystack or not isinstance(memories, dict):
        return explicit
    matched = list(explicit)
    for bucket in ("detailed", "footnote", "dream"):
        for entry in memories.get(bucket) or []:
            if not isinstance(entry, dict):
                continue
            for cue in entry.get("cues") or []:
                cue_text = str(cue).strip()
                if not cue_text or cue_text.casefold() in seen:
                    continue
                if cue_occurs(cue_text.casefold(), haystack):
                    matched.append(cue_text)
                    seen.add(cue_text.casefold())
    return matched


def runtime_config(connection, character_id=None, *, skip_identity_verify=False):
    config = json.loads(connection.execute("SELECT data FROM runtime WHERE id = 1").fetchone()["data"])
    config = migrate_runtime_row(connection, config)
    if config.get("profile"):
        directory = Path(connection.execute("PRAGMA database_list").fetchone()["file"]).parent
        if directory.name != config["character_id"]:
            raise ValueError("Profile database must stay in its character's directory")
        for field, filename in (("card", "character.yaml"), ("log", "character_log.yaml")):
            path = directory / filename
            if path.is_symlink() or not path.is_file() or path.stat().st_nlink != 1:
                raise ValueError(f"Profile requires a private {filename} in {directory}")
            config[field] = str(path)
    if character_id is not None and config.get("character_id") != character_id:
        if config.get("character_id") or config.get("lifecycle"):
            raise ValueError("Character ID does not match the selected database")
        # Adopt an existing single-character database in place. Verify the
        # stored identity and current files before enabling scoped decisions.
        config["character_id"] = character_id
        load_cached_character(config, connection)
        # Adoption is a provisioning write, not a read: seed the behavior
        # defaults here so the newly adopted character can schedule its timer.
        behavior.ensure_default(config, datetime.now(timezone.utc))
        behavior.ensure_default_capabilities(config)
        connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    if config.get("lifecycle") == "deleted":
        # Older tombstones can still have rows in the two newer ledger tables.
        clear_activity_and_archive(connection)
    elif "relationship_store_version" not in config:
        relationship_memory.initialize(connection, config)
        connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    # Behavior defaults are seeded only by explicit provisioning (setup/migrate/
    # configure-behavior), never by a read path: opening a dormant profile for
    # status or inspection must not schedule autonomous wakes.
    if not config.get("lifecycle") and "identity_seed_hash" not in config:
        card_path = Path(config["card"])
        if card_path.is_file():
            loaded = golem.load_character(card_path, config.get("slug"))
            config["identity_seed_hash"] = identity_seed_hash(loaded)
            config["identity_core_hash"] = identity_core_hash(loaded)
            config["identity_core_authorized_hashes"] = [config["identity_core_hash"]]
            config["identity_seed_absent_fields"] = [f for f in IDENTITY_SEED_FIELDS if f not in loaded]
            connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    elif (not config.get("lifecycle") and config.get("identity_seed_hash")
          and config.get("profile") and not skip_identity_verify):
        card_path = Path(config["card"])
        if card_path.is_file():
            verify_identity_core(config, golem.load_character(card_path, config.get("slug")))
    return config


def setup(connection, args, now):
    ensure_activity_schema(connection)
    ensure_durable_schema(connection)
    card = args.card.resolve(strict=True)
    log = args.log.resolve(strict=True) if args.log else None
    if log is not None:
        # Seed the database durable state from a legacy YAML log on first init.
        import_log_yaml(connection, log)
    owner = getattr(args, "character_id", None)
    slug = args.slug
    data = yaml.safe_load(card.read_text(encoding="utf-8"))
    if owner and not slug:
        # Select by route for a shared pack. Single-card files retain their own identity.
        if isinstance(data, dict) and isinstance(data.get("characters"), dict):
            slug = owner
    history = read_object(args.import_history) if args.import_history else {}
    if args.history_at:
        if history.get("last_event_at"):
            raise ValueError("Imported history already has a timestamp")
        history["last_event_at"] = golem.parse_event_time(args.history_at).isoformat()
    elif history.get("last_event_at"):
        history["last_event_at"] = golem.parse_event_time(history["last_event_at"]).isoformat()
    else:
        history["last_event_at"] = now.isoformat()
    if args.idle_seconds < 1:
        raise ValueError("--idle-seconds must be at least 1")
    config = {
        "card": str(card), "log": str(log) if log else None, "slug": slug,
        **({"character_id": owner} if owner else {}),
        "idle_seconds": args.idle_seconds, "history": history,
        "idle_at": (now + timedelta(seconds=args.idle_seconds)).timestamp(),
    }
    behavior.ensure_default(config, now)
    loaded_card = golem.load_character(card, slug)
    config["identity_seed_hash"] = identity_seed_hash(loaded_card)
    config["identity_core_hash"] = identity_core_hash(loaded_card)
    config["identity_core_authorized_hashes"] = [config["identity_core_hash"]]
    config["identity_seed_absent_fields"] = [f for f in IDENTITY_SEED_FIELDS if f not in loaded_card]
    load_cached_character(config, connection)
    connection.execute("CREATE TABLE runtime (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL)")
    connection.execute("""
        CREATE TABLE events (
            id TEXT PRIMARY KEY,
            due REAL NOT NULL,
            input TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'queued',
            request TEXT,
            decision TEXT
        )
    """)
    connection.execute("CREATE INDEX due_events ON events (status, due)")
    ensure_contact_indexes(connection)
    connection.execute("CREATE TABLE observations (event_id TEXT PRIMARY KEY, topic TEXT NOT NULL, data TEXT NOT NULL)")
    connection.execute("CREATE INDEX observation_topics ON observations (topic)")
    relationship_memory.initialize(connection, config)
    connection.execute("INSERT INTO runtime VALUES (1, ?)", (json.dumps(config),))
    return {"initialized": True}
