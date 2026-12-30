"""Persistent event loop and host handoff for the Golem CLI.

Public facade over golem_loop_modules/ (db, activities, projection, cache,
learning, lifecycle). Keeps SQLite connection/transaction orchestration,
provisioning, boundary enforcement, wake_character, execute, and the CLI.
"""

from __future__ import annotations

import argparse
from copy import deepcopy
import hashlib
import json
import os
import shutil
import sqlite3
import sys
import tempfile
import time
from contextlib import closing, contextmanager
from datetime import datetime, timezone
from pathlib import Path
from uuid import UUID

import yaml

_SCRIPTS_DIR = str(Path(__file__).resolve().parent)
if _SCRIPTS_DIR not in sys.path:
    sys.path.insert(0, _SCRIPTS_DIR)

if __package__:
    from . import golem, goal_evolution
else:
    import golem
    import goal_evolution

from golem_logs import mirror_memories  # legacy YAML mirror (one-shot CLI)
from golem_loop_modules import behavior, host_notes, operator_queue, reading, recall, world
from golem_loop_modules.decision_packet import PacketError
from golem_loop_modules.activities import (  # noqa: E402, F401
    active_activity,
    apply_activity_decision,
    schedule_activity_due,
)
from golem_loop_modules.cache import (  # noqa: E402, F401
    IDENTITY_SEED_FIELDS,
    _RESIDENT_CHARACTERS,
    _character_cache_key,
    _ensure_character_cache_table,
    _store_character_cache,
    _stored_character_cache,
    build_identity_anchor,
    cached_identity,
    extract_memory_cues,
    identity_seed_hash,
    load_cached_character,
    migrate_runtime_row,
    runtime_config,
    setup,
)
from golem_loop_modules.db import (  # noqa: E402, F401
    _SCHEMA_ENSURED,
    character_database,
    check_character_files,
    clear_activity_and_archive,
    compact_event_requests,
    completed_event,
    ensure_activity_schema,
    file_lock,
    load_durable,
    merge_goal_updates_durable,
    mirror_memories_durable,
    pending_log_entries,
    parse_decision_packet,
    read_decision,
    read_object,
    save_durable,
)
from golem_loop_modules.learning import (  # noqa: E402, F401
    RECENT_LIMIT,
    _OBSERVATION_STOPWORDS,
    contextual_forecast,
    ensure_episode_index,
    expectation_dimensions,
    expectation_matches,
    learned_observations,
    next_expectation,
    recalculate_expectations,
    recall_past_episodes,
    recall_stored_memories,
    record_contextual_expectation,
    relevant_expectations,
    relevant_learned_observations,
    scores,
    topic_key,
)
from golem_loop_modules.lifecycle import (  # noqa: E402, F401
    ACTIVE_MEMORY_WINDOW_SECONDS,
    advance,
    apply_appraisal,
    body_tick,
    character_consistency_violation,
    copied_card_field,
    enqueue,
    maintain_scheduled_sleep,
    operator_flags,
    recent_events,
    resolve,
    wake_status,
)
from golem_loop_modules.projection import (  # noqa: E402, F401
    compact_recent_events,
    decision_context,
    expression_guidance,
    intimacy_render,
    message_text,
    pending_request,
    prompt_cache_split,
    repeated_action_pattern,
    repeated_reply_pattern,
    resolve_relationship_target,
)


def _runtime_connection(db: Path):
    connection = sqlite3.connect(db)
    connection.row_factory = sqlite3.Row
    # WAL persists in the database file once set; repeated statements are
    # cheap. synchronous=NORMAL is durable under WAL and removes the
    # per-commit rollback-journal fsync from the hot path.
    connection.execute("PRAGMA journal_mode=WAL")
    connection.execute("PRAGMA synchronous=NORMAL")
    connection.execute("PRAGMA busy_timeout=5000")
    connection.execute("PRAGMA foreign_keys=ON")
    return connection


def flush_memory_log(connection):
    """Publish only committed memories into the database durable state.
    Retry interrupted mirrors idempotently."""
    try:
        pending = connection.execute("SELECT 1 FROM memory_log_queue LIMIT 1").fetchone()
    except sqlite3.OperationalError as exc:
        if str(exc) != "no such table: memory_log_queue":
            raise
        return
    if pending:
        with connection:
            connection.execute("BEGIN IMMEDIATE")
            entries = pending_log_entries(connection)
            if entries:
                config = runtime_config(connection)
                if config.get("lifecycle") not in ("deleting", "deleted"):
                    mirror_memories_durable(connection, entries, config.get("character_id"))
                connection.execute("DELETE FROM memory_log_queue")


@contextmanager
def staged_transaction(connection):
    """One committed transaction on an already-open runtime connection."""
    with connection:
        connection.execute("BEGIN IMMEDIATE")
        yield connection


@contextmanager
def transaction(db: Path, *, mirror=True):
    connection = _runtime_connection(db)
    try:
        with staged_transaction(connection):
            yield connection
        if mirror:
            flush_memory_log(connection)
    finally:
        connection.close()


class _ResolveFailure(Exception):
    """A resolve() validation error whose operator-queue record must wait for rollback.

    The CLI runs resolve inside the outer BEGIN IMMEDIATE transaction, so a second
    connection cannot write the failure record until that transaction has rolled
    back. This carries the original error across the rollback; main() records the
    failure on a fresh connection and re-raises the original message.
    """

    def __init__(self, original: Exception, event_id: str):
        super().__init__(str(original))
        self.original = original
        self.event_id = event_id


def context_guid(value):
    try:
        guid = UUID(value)
    except (AttributeError, TypeError, ValueError) as exc:
        raise ValueError("Host context GUID must be a UUID") from exc
    if not guid.int:
        raise ValueError("Host context GUID must be nonzero")
    return str(guid)


def verify_host_context(config, context_file):
    """Verify a trusted host loader's manifest outside the model packet."""
    expected = config.get("host_context_guid")
    if expected is None:
        if context_file is not None:
            raise ValueError("Register a host context GUID for this profile first")
        return
    path = context_file() if callable(context_file) else context_file
    if path is None:
        raise ValueError("This character requires a host context file")
    try:
        manifest = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, UnicodeError, ValueError) as exc:
        raise ValueError("Cannot read host context file") from exc
    if (not isinstance(manifest, dict) or manifest.get("character_id") != config["character_id"]
            or context_guid(manifest.get("context_guid")) != expected):
        raise ValueError("Host context GUID does not match the character binding")


def bind_host_context(connection, config, value):
    if not config.get("character_id"):
        raise ValueError("A host context binding requires a stable character ID")
    guid = context_guid(value)
    current = config.get("host_context_guid")
    if current == guid:
        return {"status": "bound"}
    if current is not None:
        raise ValueError("This character already has a different host context binding")
    if connection.execute("SELECT 1 FROM events WHERE status='pending'").fetchone():
        raise ValueError("Finish the pending turn before binding a host context")
    config["host_context_guid"] = guid
    connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    return {"status": "bound"}


def maintain_character(db, *, character_id):
    """Run Golem's scheduled maintenance for a trusted, explicitly routed profile."""
    db = Path(db).resolve()
    if not character_id or not db.is_file():
        raise ValueError("Maintenance requires an existing database and a character ID")
    with transaction(db, mirror=False) as connection:
        ensure_activity_schema(connection)
        config = runtime_config(connection)
        if config.get("character_id") != character_id:
            raise ValueError("Character ID does not match the selected database")
        if config.get("lifecycle"):
            return {"status": config["lifecycle"]}
        return maintain_scheduled_sleep(connection, config, datetime.now(timezone.utc))


def check_character_wake(db, *, character_id=None, require_profile=False):
    """Read scheduling metadata on a trusted route before starting a model host."""
    database = Path(db).resolve(strict=True)
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as connection:
        connection.row_factory = sqlite3.Row
        # Use one snapshot for the runtime, queue and delivery checks. Avoid
        # runtime_config here because it may migrate or adopt the profile.
        connection.execute("BEGIN")
        row = connection.execute("SELECT data FROM runtime WHERE id=1").fetchone()
        if row is None:
            raise ValueError("Initialize the character database first")
        config = json.loads(row["data"])
        if config.get("character_id") != character_id:
            raise ValueError("Character ID does not match the selected database")
        if require_profile and not config.get("profile") and not config.get("lifecycle"):
            raise ValueError("Use --db for this legacy runtime or import it into a new character directory")
        if config.get("profile") and database.parent.name != character_id:
            raise ValueError("Profile database must stay in its character's directory")
        return wake_status(connection, config, datetime.now(timezone.utc))


def execute(db, args):
    if args.command == "wake-status":
        return check_character_wake(db, character_id=getattr(args, "character_id", None),
                                    require_profile=bool(getattr(args, "characters_dir", None)))
    if args.command == "integrity-check":
        from recover_characters import integrity_check
        return integrity_check(Path(db))
    if args.command == "rebuild-state":
        from recover_characters import rebuild_state_from_ledger
        return rebuild_state_from_ledger(Path(db))
    with transaction(db, mirror=args.command not in {
        "context-notes", "configure-behavior", "configure-reading", "behavior-claim", "behavior-result", "behavior-deliveries", "behavior-metrics",
        "world-claim", "world-result", "world-actions",
    }) as connection:
        now = datetime.now(timezone.utc)
        if args.command == "init":
            return setup(connection, args, now)
        ensure_activity_schema(connection)
        config = runtime_config(connection, getattr(args, "character_id", None),
                                skip_identity_verify=(args.command == "identity-update"))
        if getattr(args, "characters_dir", None) and not config.get("profile") and not config.get("lifecycle"):
            raise ValueError("Use --db for this legacy runtime or import it into a new character directory")
        tag = {"character_id": config["character_id"]} if config.get("character_id") else {}
        if config.get("lifecycle"):
            return {"status": config["lifecycle"]}
        if args.command == "bind-context":
            return {**tag, **bind_host_context(connection, config, args.context_guid)}
        verify_host_context(config, getattr(args, "context_file", None))
        if args.command == "maintenance":
            # Same host-context gate as prepare/resolve: maintenance must not
            # close a scheduled sleep without the trusted binding check.
            if not getattr(args, "character_id", None):
                raise ValueError("Maintenance requires a stable character ID")
            return {**tag, **maintain_scheduled_sleep(connection, config, now)}
        if args.command == "configure-behavior":
            return {**tag, **behavior.configure(connection, config, read_object(args.settings), now)}
        if args.command == "configure-reading":
            return {**tag, **reading.configure(connection, config, read_object(args.settings), now)}
        if args.command == "reading":
            return {**tag, "shelf": reading.shelf_payload(config)}
        if args.command == "behavior-claim":
            return {"delivery": behavior.claim(connection, config, now)}
        if args.command == "behavior-result":
            return behavior.acknowledge(connection, read_object(args.result), now)
        if args.command == "behavior-deliveries":
            rows = connection.execute("""SELECT id, recipient, status FROM behavior_delivery
                WHERE status IN ('pending','in_flight','unknown') ORDER BY changed, rowid LIMIT 100""")
            return {"deliveries": [dict(row) for row in rows]}
        if args.command == "behavior-metrics":
            return {**tag, **behavior.metrics(connection)}
        if args.command == "world-claim":
            return {**tag, "action": world.claim(connection, config, read_object(args.inventory), now)}
        if args.command == "world-result":
            return {**tag, **world.acknowledge(connection, config, read_object(args.result), now)}
        if args.command == "world-actions":
            return {**tag, "actions": world.outstanding(connection, config)}
        if args.command == "context-notes":
            if not (config.get("profile") and config.get("host_context_guid")):
                raise ValueError("Scoped notes require a private profile bound to a host context")
            if args.notes_command == "append":
                return {**tag, **host_notes.append_note(connection, read_object(args.entry), now)}
            return {**tag, "notes": host_notes.list_notes(connection, args.kind, args.limit)}
        if args.command == "run":
            world_path = getattr(args, "world", None)
            return advance(connection, config, now,
                           world_snapshot=read_object(world_path) if world_path else None)
        if args.command == "recalculate-expectations":
            return recalculate_expectations(connection, config)
        if args.command == "drift-report":
            from golem_loop_modules import drift
            return {**tag, **drift.drift_report(connection, config, window=getattr(args, "window", 200))}
        if args.command == "rejection-summary":
            from golem_loop_modules import residue
            return {**tag, **residue.rejection_summary(connection, getattr(args, "limit", 100))}
        if args.command == "identity-update":
            from golem_loop_modules.cache import authorize_identity_update
            import golem as _golem
            # Load the changed card directly, bypassing the identity-hash
            # verification that runtime_config performs, so the command can
            # authorize the very change it is meant to sanction.
            card = _golem.load_character(Path(config["card"]), config.get("slug"))
            return {**tag, **authorize_identity_update(
                connection, config, card,
                actor=getattr(args, "actor", "operator"),
                reason=args.reason)}
        if args.command == "compact-history":
            return compact_event_requests(connection, apply=args.apply)
        if args.command == "migrate":
            seeded = behavior.ensure_default(config, now)
            backfilled = behavior.ensure_default_capabilities(config)
            seed_fields_backfilled = False
            card_path = Path(config["card"])
            if (config.get("identity_seed_hash") and "identity_seed_absent_fields" not in config
                    and card_path.is_file()):
                # Existing databases predate absent-seed tracking. Backfill it
                # only while the loaded card still matches the stored seed
                # hash; a differing card is tampering and gets no backfill.
                loaded = golem.load_character(card_path, config.get("slug"))
                if identity_seed_hash(loaded) == config["identity_seed_hash"]:
                    config["identity_seed_absent_fields"] = [f for f in IDENTITY_SEED_FIELDS if f not in loaded]
                    seed_fields_backfilled = True
            if seeded or backfilled or seed_fields_backfilled:
                connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
            ensure_episode_index(connection)
            recall.ensure_memory_terms(connection)
            # Sync authored memories from the character log so recall is
            # populated immediately after migration, not on the first turn.
            state, _, _ = load_cached_character(config, connection)
            recall.sync_authored(connection, state.get("memories", {}), state.get("_memory_version", ""))
            return {**tag, "migrate": {
                "behavior_defaulted": seeded,
                "behavior_capabilities_backfilled": backfilled,
                "identity_seed_absent_fields_backfilled": seed_fields_backfilled,
                "identity_seed_absent_fields": config.get("identity_seed_absent_fields"),
                "behavior_settings": config.get("behavior_settings"),
                "episode_terms": connection.execute("SELECT count(*) FROM episode_terms").fetchone()[0],
                "recall_cards": connection.execute("SELECT count(*) FROM recall_cards").fetchone()[0],
                "memory_cues": connection.execute("SELECT count(*) FROM memory_cues").fetchone()[0],
                "memory_terms": connection.execute("SELECT count(*) FROM memory_terms").fetchone()[0],
                "note": "Schema, behavior tables, and recall indexes are applied on first read; "
                        "this command builds them eagerly and reports the result",
            }}
        if args.command == "compress-memories":
            return {**tag, **recall.compress_old_memories(connection, at=now.isoformat())}
        if args.command == "reconcile-stores":
            from golem_loop_modules.db import reconcile_memory_stores
            return {**tag, **reconcile_memory_stores(connection)}
        if args.command == "enqueue" or (args.command == "prepare" and args.event is not None):
            event = read_object(args.event)
            if event.get("kind") == "incoming" and config.get("owned_files"):
                raise ValueError("Send incoming messages through the host boundary assessment")
            queued = enqueue(connection, event, config["history"], now,
                             actor_id=getattr(args, "actor_id", None))
            if args.command == "enqueue":
                return queued
            if not queued["queued"]:
                receipt = completed_event(connection, event["id"])
                if receipt:
                    return {**tag, **receipt}
        if args.command == "prepare":
            world_path = getattr(args, "world", None)
            result = advance(connection, config, now, world_snapshot=read_object(world_path) if world_path else None)
            if result["status"] in ("pending", "waiting_for_host"):
                req = pending_request(connection)
                payload = prompt_cache_split(req) if getattr(args, "split_cache", False) else decision_context(req)
                return {"status": "pending", "request": payload}
            return result
        if args.command == "resolve":
            decision = read_decision(args.decision)
            try:
                result = resolve(connection, decision, config["history"], now)
            except ValueError as exc:
                # The outer transaction still holds BEGIN IMMEDIATE here, so a
                # second connection would fail with "database is locked" and mask
                # the real validation error. Roll back first, then record.
                raise _ResolveFailure(exc, decision.get("id", "")) from exc
            if getattr(args, "receipt", False):
                receipt = {**tag, **completed_event(connection, decision["id"])}
                if result.get("body_feedback_warnings"):
                    receipt["body_feedback_warnings"] = result["body_feedback_warnings"]
                if getattr(args, "body_feedback", False):
                    feedback = result.get("body_response")
                    if not result["resolved"]:
                        saved = connection.execute(
                            "SELECT json_extract(request, '$.body_response') FROM events WHERE id=?",
                            (decision["id"],),
                        ).fetchone()[0]
                        feedback = json.loads(saved) if saved else None
                    if feedback is not None:
                        receipt["body_response"] = feedback
                return receipt
            return result
        if args.command == "operator-queue":
            return {**tag, **operator_queue.snapshot(connection, getattr(args, "limit", 50))}
        if args.command == "operator-retry":
            return {**tag, **operator_queue.retry_event(
                connection, args.event_id, getattr(args, "actor", "cli"), args.reason)}
        if args.command == "operator-clear":
            return {**tag, **operator_queue.clear_parked(
                connection, getattr(args, "event_id", None), getattr(args, "actor", "cli"), args.reason)}
        if args.command == "pending":
            return pending_request(connection)
        if args.command == "turn-schema":
            from golem_loop_modules import lifecycle
            return {**tag, "schema": lifecycle.turn_schema(pending_request(connection))}
        if args.command == "timeline":
            return recent_events(connection, args.limit)
        if args.command == "learned":
            return learned_observations(connection, args.topic)
        if args.command == "remember":
            from golem_memory import add_memory

            memory = read_object(args.memory)
            durable = load_durable(connection)
            if durable is None:
                durable = {"schema_version": 2, "revision": 0, "character_id": config.get("character_id"), "memories": {}}
            if config.get("character_id") and durable.get("character_id") not in (None, config["character_id"]):
                raise ValueError("Cannot save a memory to a different character's durable state")
            saved = add_memory(durable, memory)
            if saved:
                save_durable(connection, durable)
                # Index the new memory immediately so recall finds it without
                # waiting for the character_log.yaml mtime to change.
                state, _, _ = load_cached_character(config, connection)
                recall.sync_authored(connection, state.get("memories", {}),
                                     state.get("_memory_version", ""))
            return {**tag, "memory_saved": saved}
        activities = [dict(row) | {"data": json.loads(row["data"])} for row in connection.execute(
            "SELECT * FROM activities ORDER BY started_at")]
        from golem_loop_modules import residue as _residue
        return {"history": config["history"], "expectations": config.get("expectations", {}),
                "foreground_focus": config.get("foreground_focus"),
                "activities": activities, "pending": pending_request(connection),
                "operator_flags": operator_flags(connection),
                "need_deferrals": config.get("need_deferrals", []),
                "body_check_stats": config.get("body_check_stats", {}),
                "voice_drift_stats": config.get("voice_drift_stats", {}),
                "rejection_summary": _residue.rejection_summary(connection, limit=20),
                "recent": recent_events(connection)}


def commit_goal_updates(db, *, character_id=None):
    """Merge the host-approved batch of pending goal amendments into the
    database durable state."""
    with transaction(Path(db).resolve(strict=True)) as connection:
        config = runtime_config(connection, character_id)
        if config.get("lifecycle"):
            raise ValueError("This character runtime is closed")
        changes = config.get("goal_changes", {})
        if not changes:
            return False
        changed = merge_goal_updates_durable(connection, changes, config.get("character_id"))
        del config["goal_changes"]
        connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        return changed


def initialize_character(db, card, *, log=None, slug=None, idle_seconds=3600,
                         import_history=None, history_at=None, owned_files=(), character_id=None):
    """Create a new character runtime once. Existing databases are preserved."""
    args = argparse.Namespace(
        card=Path(card), log=Path(log) if log else None, slug=slug, idle_seconds=idle_seconds,
        import_history=Path(import_history) if import_history else None, history_at=history_at,
        character_id=character_id,
    )
    with transaction(Path(db)) as connection:
        result = setup(connection, args, datetime.now(timezone.utc))
        if owned_files:
            config = runtime_config(connection)
            directory = Path(db).resolve().parent
            names = set()
            for path in map(Path, owned_files):
                if (path.is_symlink() or path.resolve(strict=True).parent != directory
                        or not path.is_file() or path.suffix.lower() not in {".yaml", ".yml", ".json"}
                        or path.name.startswith("_") or path.resolve() == Path(db).resolve()):
                    raise ValueError("Deletion requires individually owned character files beside the database")
                names.add(path.name)
            required = [Path(path).resolve() for path in (card, log, import_history) if path]
            if any(path.parent != directory or path.name not in names for path in required):
                raise ValueError("Register the character card, configured log and imported history as owned files")
            if "characters" in yaml.safe_load(Path(card).read_text(encoding="utf-8")):
                raise ValueError("A shared character pack cannot be registered for deletion")
            config["owned_files"] = sorted(names)
            connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        return result


def initialize_profile(characters_dir, character_id, card=None, *, log=None, slug=None,
                       idle_seconds=3600, import_history=None, history_at=None, from_db=None):
    """Publish a complete, physically independent character directory in one rename."""
    db = character_database(characters_dir, character_id)
    directory = db.parent
    if directory.exists() and any(directory.iterdir()):
        raise ValueError(f"Character directory already contains files: {directory}")
    if from_db and any((card, log, slug, import_history, history_at)):
        raise ValueError("An existing database supplies its own card, log, slug and history")
    if not from_db and not card:
        raise ValueError("Provide a character card or an existing database")
    directory.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=directory.parent) as staging:
        profile = Path(staging) / "profile"
        profile.mkdir(mode=0o700)
        staged_db = profile / db.name
        if from_db:
            original = Path(from_db).resolve(strict=True)
            with closing(sqlite3.connect(original.as_uri() + "?mode=ro", uri=True)) as src:
                with closing(sqlite3.connect(staged_db)) as dst:
                    src.backup(dst)
            with transaction(staged_db, mirror=False) as connection:
                row = connection.execute("SELECT data FROM runtime WHERE id=1").fetchone()
                if row is None:
                    raise ValueError("Source database has no initialized character")
                old = json.loads(row["data"])
                foreign_tick = connection.execute(
                    """SELECT id FROM events WHERE
                       json_extract(request,'$.tick.psychosomatic_snapshot.character_id') != ? LIMIT 1""",
                    (character_id,),
                ).fetchone()
                if foreign_tick:
                    raise ValueError(f"Recorded tick for another character at event {foreign_tick['id']}")
            if old.get("lifecycle") or old.get("character_id", character_id) != character_id:
                raise ValueError("Existing database is closed or belongs to another character")
            card = original.parent / "character.yaml" if old.get("profile") else Path(old["card"])
            log = original.parent / "character_log.yaml" if old.get("profile") else old.get("log")
            slug = old.get("slug")

        source = Path(card).read_text(encoding="utf-8")
        selected, location = golem.selected_card(yaml.safe_load(source), slug if from_db else slug or character_id)
        if from_db:
            previous_state, _ = golem.overlay_log(selected, Path(log) if log else None)
            if previous_state["character_id"] != character_id:
                raise ValueError("Imported card and log belong to a different character")
        if location:
            selected = dict(selected)
            selected.setdefault("character_id", location[-1])
            source = yaml.safe_dump(selected, sort_keys=False, allow_unicode=True)
        elif "character_id" not in selected:
            selected["character_id"] = character_id
            source = golem.insert_card_defaults(source, selected, (), [((), "character_id", character_id)])
        log_text = Path(log).read_text(encoding="utf-8") if log else ""
        durable = yaml.safe_load(log_text) or {}
        if not isinstance(durable, dict):
            raise ValueError("Character log must be a YAML mapping")
        if "character_id" not in durable:
            durable["character_id"] = character_id
            log_text = yaml.safe_dump(durable, sort_keys=False, allow_unicode=True)
        local_card, local_log = profile / "character.yaml", profile / "character_log.yaml"
        local_card.write_text(source, encoding="utf-8")
        local_log.write_text(log_text, encoding="utf-8")
        if not from_db:
            initialize_character(staged_db, local_card, log=local_log, character_id=character_id,
                                 idle_seconds=idle_seconds, import_history=import_history, history_at=history_at)
        with transaction(staged_db, mirror=False) as connection:
            ensure_activity_schema(connection)
            config = json.loads(connection.execute("SELECT data FROM runtime WHERE id=1").fetchone()[0])
            config.update(character_id=character_id, slug=None, card=str(local_card), log=str(local_log))
            load_cached_character(config, connection)
            if from_db:
                fresh = _RESIDENT_CHARACTERS.get(_character_cache_key(
                    config, Path(local_card).stat().st_mtime_ns,
                    Path(local_log).stat().st_mtime_ns if local_log.exists() else None))
                if fresh and fresh["state"].get("character_id") != character_id:
                    raise ValueError("Cached database identity does not match the requested character")
            if from_db and config.get("owned_files"):
                names = {local_card.name, local_log.name}
                previous = {Path(card).name}
                if log:
                    previous.add(Path(log).name)
                for name in set(config["owned_files"]) - previous:
                    src_file = original.parent / name
                    if (Path(name).name != name or src_file.is_symlink() or not src_file.is_file()
                            or (profile / name).exists()):
                        raise ValueError(f"Cannot copy registered character file {name!r}")
                    shutil.copy2(src_file, profile / name)
                    names.add(name)
                config["owned_files"] = sorted(names)
            config.update(profile=True, card=str(directory / local_card.name), log=str(directory / local_log.name))
            connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
            if from_db:
                pending_request(connection)  # Verify ownership of an interrupted legacy turn before publishing.
        os.rename(profile, directory)
    return {"initialized": True, "character_id": character_id, "database": str(db)}


def _finish_deletion(db, connection, config):
    clear_activity_and_archive(connection)
    connection.execute("DELETE FROM observations")
    connection.execute("DELETE FROM events")
    # Only names validated at provisioning enter this manifest. Never traverse directories.
    for name in config["owned_files"]:
        path = db.parent / name
        if path.is_symlink() or (path.exists() and not path.is_file()):
            raise ValueError(f"Character file changed type during deletion: {name}")
        path.unlink(missing_ok=True)
    tombstone = {key: config[key] for key in ("character_id",) if key in config}
    tombstone["lifecycle"] = "deleted"
    connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(tombstone),))


def report_abuse(db, *, actor_id, event_id):
    """Record a host-confirmed incident. Actor and delivery IDs come from the trusted transport."""
    db = Path(db).resolve(strict=True)
    if any(not isinstance(value, str) or not value.strip() for value in (event_id, actor_id)):
        raise ValueError("A confirmed incident requires stable actor and event IDs")
    actor = hashlib.sha256(actor_id.encode()).hexdigest()
    incident = hashlib.sha256(event_id.encode()).hexdigest()
    with transaction(db) as connection:
        ensure_activity_schema(connection)
        config = runtime_config(connection)
        status = config.get("lifecycle")
        if status == "deleted":
            return {"status": status}
        if status != "deleting":
            incidents = config.setdefault("abuse_incidents", {})
            previous = incidents.get(actor)
            config["lifecycle"] = "ended"
            if previous and previous != incident and config.get("owned_files"):
                connection.execute("PRAGMA secure_delete=ON")
                config = {key: config[key] for key in ("owned_files", "character_id") if key in config}
                config["lifecycle"] = "deleting"
            else:
                incidents.setdefault(actor, incident)
                connection.execute("UPDATE events SET status='cancelled', request=NULL WHERE status IN ('pending','queued')")
            connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        status = config["lifecycle"]
    if status == "deleting":
        with transaction(db) as connection:
            config = runtime_config(connection)
            if config["lifecycle"] == "deleting":
                _finish_deletion(db, connection, config)
        status = "deleted"
    return {"status": status}


def assess_contact(db, event, actor_id, screen):
    event_id = event.get("id")
    if any(not isinstance(value, str) or not value.strip() for value in (actor_id, event_id)):
        raise ValueError("Boundary assessment requires trusted actor and message IDs")
    actor = hashlib.sha256(actor_id.encode()).hexdigest()
    with transaction(db) as connection:
        config = runtime_config(connection)
        previous = config.get("boundaries", {}).get(actor)
        if previous and previous["id"] == event_id:
            if config.get("lifecycle"):
                return {"status": config["lifecycle"]}
            return {"status": "boundary", **previous}
    verdict = screen(event, {"previous_boundary": previous, "status": config.get("lifecycle", "active")})
    if verdict is None:
        return None
    if not isinstance(verdict, dict):
        raise ValueError("Expected a host boundary decision or None")
    if verdict.get("action") == "end_session":
        return report_abuse(db, actor_id=actor_id, event_id=event_id)
    reply = verdict.get("reply")
    if verdict.get("action") != "set_boundary" or not isinstance(reply, str) or not reply.strip():
        raise ValueError("A boundary decision requires set_boundary with a reply, or end_session")
    with transaction(db) as connection:
        config = runtime_config(connection)
        if config.get("lifecycle"):
            return {"status": config["lifecycle"]}
        previous = {"id": event_id, "reply": reply}
        config.setdefault("boundaries", {})[actor] = previous
        connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    return {"status": "boundary", **previous}


def wake_character(db, decide, *, event=None, max_events=64, screen_abuse=None, actor_id=None,
                   split_cache=False, character_id=None, context_file=None,
                   regenerate=None, max_retries=1, world_snapshot=None):
    """Run a host heartbeat. decide(request) returns a decision dict or raw JSON packet.

    Optionally pass regenerate(request, correction) for up to two replacement
    packets. Both callbacks must be side-effect free. No retry occurs by default.

    The callback receives the compact decision context: the projection a
    host prompt needs, without the full tick internals that remain stored in
    SQLite. Pass split_cache=True for a KV-cache-ready
    {prefix_hash, static_prefix, dynamic_turn} split. Bound profiles require
    context_file, a manifest path or a callback returning the active manifest path.
    world_snapshot is an optional inventory polled by the trusted host for this wake.
    """
    db = Path(db).resolve()
    if not db.is_file():
        raise ValueError("Initialize the character database first")
    if regenerate is not None and not callable(regenerate):
        raise ValueError("regenerate must be a callback")
    if type(max_retries) is not int or not 0 <= max_retries <= 2:
        raise ValueError("max_retries must be between zero and two")
    if not callable(decide) or type(max_events) is not int or max_events < 1:
        raise ValueError("wake_character requires a decision callback and a positive event limit")
    connection = _runtime_connection(db)
    try:
        return _wake_with_connection(connection, db, decide, event=event, max_events=max_events,
                                     screen_abuse=screen_abuse, actor_id=actor_id,
                                     split_cache=split_cache, character_id=character_id, context_file=context_file,
                                     regenerate=regenerate, max_retries=max_retries, world_snapshot=world_snapshot)
    finally:
        connection.close()


def _wake_with_connection(connection, db, decide, *, event=None, max_events=64,
                          screen_abuse=None, actor_id=None, split_cache=False, character_id=None, context_file=None,
                          regenerate=None, max_retries=1, world_snapshot=None):
    with staged_transaction(connection):
        ensure_activity_schema(connection)
        config = runtime_config(connection, character_id)
        if config.get("lifecycle") != "deleted":
            verify_host_context(config, context_file)
        owner = config.get("character_id")
        if owner and event is not None and event.get("character_id", owner) != owner:
            raise ValueError("Event character ID does not match the selected database")
    flush_memory_log(connection)
    tag = {"character_id": owner} if owner else {}

    if event is not None and event.get("kind") == "incoming":
        with staged_transaction(connection):
            config = runtime_config(connection)
        if config.get("lifecycle") == "deleted":
            return {"status": "deleted"}
        if config.get("owned_files") and screen_abuse is None and config.get("lifecycle") != "deleting":
            raise ValueError("A deletion-enabled runtime requires a host boundary assessment for incoming turns")
        if screen_abuse is not None and config.get("lifecycle") != "deleting":
            boundary = assess_contact(db, event, actor_id, screen_abuse)
            if boundary is not None:
                return {**tag, **boundary}

    with staged_transaction(connection):
        config = runtime_config(connection)
        if config.get("lifecycle") != "deleted":
            verify_host_context(config, context_file)
        if config.get("lifecycle") == "deleting":
            _finish_deletion(db, connection, config)
            return {"status": "deleted"}
        if config.get("lifecycle"):
            return {"status": config["lifecycle"]}
        if event is not None:
            enqueue(connection, event, config["history"], datetime.now(timezone.utc), actor_id=actor_id)

    handled = []
    evaluated = False
    with file_lock(db.with_name(db.name + ".wake.lock")):
        for _ in range(max_events):
            with staged_transaction(connection):
                config = runtime_config(connection)
                if config.get("lifecycle"):
                    return {"status": config["lifecycle"]}
                verify_host_context(config, context_file)
                if not handled and event is not None:
                    receipt = completed_event(connection, event["id"])
                    if receipt:
                        return {"events": [{**tag, **receipt, "resolved": False}]}
                request = pending_request(connection)
                if request is None:
                    # Autonomous evaluation only runs on an idle wake: never in
                    # the same batch that already handled an event (user message,
                    # world event, activity). It fires on the following wake instead.
                    result = advance(connection, config, datetime.now(timezone.utc),
                                     allow_idle=not handled,
                                     allow_autonomous=not evaluated and not handled,
                                     world_snapshot=world_snapshot)
                    if result["status"] == "idle":
                        break
                    if result["status"] == "failed":
                        handled.append(result)
                        continue
                    request = pending_request(connection)
            # The event and body tick are durable before host work starts.
            event_id = request["event"]["id"]
            evaluated |= request["event"].get("trigger") == "behavior_timer"
            if split_cache:
                payload = prompt_cache_split(request)
            else:
                payload = decision_context(request)
            model_seconds = 0.0
            retries = max_retries if regenerate is not None else 0
            correction = None
            for attempt in range(retries + 1):
                # Callbacks run outside the transaction. A failed attempt cannot
                # alter the next prompt or re-run advance, enqueue or body_tick.
                started = time.monotonic()
                if attempt:
                    raw = regenerate(deepcopy(payload), correction)
                else:
                    raw = decide(deepcopy(payload) if retries else payload)
                model_seconds += time.monotonic() - started
                try:
                    decision = parse_decision_packet(raw)
                    if "id" not in decision:
                        raise PacketError("Include the pending event ID in id.")
                    if decision.get("id") != event_id:
                        raise ValueError("Host must return a decision matching the pending event ID")
                    try:
                        with staged_transaction(connection):
                            config = runtime_config(connection, character_id)
                            if config.get("lifecycle"):
                                return {"status": config["lifecycle"]}
                            verify_host_context(config, context_file)
                            result = resolve(connection, decision, config["history"], datetime.now(timezone.utc))
                            if result["resolved"] and request["event"].get("trigger") == "behavior_timer":
                                elapsed_ms = round(model_seconds * 1000)
                                connection.execute("UPDATE events SET request=json_set(request, '$.behavior_model_ms', ?) WHERE id=?",
                                                   (elapsed_ms, event_id))
                    except ValueError as exc:
                        with staged_transaction(connection):
                            cfg = runtime_config(connection)
                            park_limit = int(cfg.get("operator_park_limit", 3))
                            operator_queue.record_failure(
                                connection, event_id, "resolve", str(exc),
                                job_id=f"wake:{event_id}", park_limit=park_limit,
                            )
                        raise
                    break
                except PacketError as exc:
                    if attempt == retries:
                        from golem_loop_modules import residue as _residue
                        with staged_transaction(connection):
                            _residue.record_rejection(connection, event_id, "packet_gate", str(exc)[:200])
                        raise
                    correction = f"{exc} Return one complete corrected decision for the same event."
            if result.get("remembered"):
                flush_memory_log(connection)
            handled.append({**tag, **result})
    return {"events": handled}


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    paths = parser.add_mutually_exclusive_group(required=True)
    paths.add_argument("--db", type=Path, help="Existing single-character database path")
    paths.add_argument("--characters-dir", type=Path, help="Parent of private character directories")
    parser.add_argument("--character-id", help="Stable character ID from the host route")
    parser.add_argument("--context-file", type=Path, help="Manifest from the host's selected context loader")
    commands = parser.add_subparsers(dest="command", required=True)
    init = commands.add_parser("init")
    init_source = init.add_mutually_exclusive_group(required=True)
    init_source.add_argument("--card", type=Path)
    init_source.add_argument("--from-db", type=Path, help="Copy an existing quiescent character database into a new profile")
    init.add_argument("--slug")
    init.add_argument("--log", type=Path)
    init.add_argument("--import-history", type=Path)
    init.add_argument("--history-at", help="Timestamp of imported untimestamped history")
    init.add_argument("--idle-seconds", type=int, default=3600,
                      help="Idle seconds before the first autonomous turn (default: 3600)")
    run = commands.add_parser("run")
    run.add_argument("--once", action="store_true", help="Process at most one ready event")
    run.add_argument("--world", type=Path,
                     help="Trusted host observations and current tool inventory for heartbeat-prepared turns (use - for stdin)")
    prepare = commands.add_parser("prepare", help="Prepare or resume one compact host decision")
    prepare.add_argument("--event", type=Path, help="Queue this event first (use - for stdin)")
    prepare.add_argument("--actor-id", help="Trusted speaker ID; fills relationship_target on incoming events")
    prepare.add_argument("--world", type=Path, help="Trusted host observations and current tool inventory")
    prepare.add_argument("--split-cache", action="store_true", help="Split output into static_prefix + dynamic_turn for KV caching")
    commands.add_parser("wake-status", help="Check for due work without opening a character turn")
    commands.add_parser("maintenance", help="Finish an already scheduled sleep without preparing a character turn")
    commands.add_parser("configure-behavior", help="Configure the Autonomous Actions timer and authorized capabilities").add_argument(
        "settings", type=Path, help="Host settings JSON, or - for stdin")
    commands.add_parser("configure-reading", help="Register the books on this character's reading shelf").add_argument(
        "settings", type=Path, help="Host settings JSON, or - for stdin")
    commands.add_parser("reading", help="Show the reading shelf and this character's place in each book")
    commands.add_parser("behavior-claim", help="Claim one authorized outbound message for the host to deliver")
    commands.add_parser("behavior-result", help="Record the actual result of an outbound delivery").add_argument(
        "result", type=Path, help="Delivery result JSON, or - for stdin")
    commands.add_parser("behavior-deliveries", help="List operational IDs for outstanding outbound deliveries")
    commands.add_parser("behavior-metrics", help="Report private counts and model time for Autonomous Actions")
    commands.add_parser("world-claim", help="Claim a world action using a freshly polled inventory").add_argument(
        "inventory", type=Path, help="Trusted inventory JSON file or - for stdin")
    commands.add_parser("world-result", help="Record the observed result of a claimed world action").add_argument(
        "result", type=Path, help="Result JSON file or - for stdin")
    commands.add_parser("world-actions", help="List outstanding world actions for host reconciliation")
    binding = commands.add_parser("bind-context", help="Register the trusted context GUID")
    binding.add_argument("context_guid")
    notes = commands.add_parser("context-notes", help="Read or append private continuity and Daylight records")
    notes_commands = notes.add_subparsers(dest="notes_command", required=True)
    notes_commands.add_parser("append").add_argument("entry", type=Path, help="Note JSON file or - for stdin")
    list_notes = notes_commands.add_parser("list")
    list_notes.add_argument("kind", choices=host_notes.KINDS)
    list_notes.add_argument("--limit", type=int, default=20)
    commands.add_parser("pending")
    commands.add_parser("turn-schema", help="JSON Schema for the pending event's resolve() decision, derived from resolver rules")
    commands.add_parser("integrity-check", help="Run SQLite integrity_check, FK audit, and ledger sanity")
    commands.add_parser("rebuild-state", help="Reconstruct memories from resolved event decisions in the ledger")
    op_queue = commands.add_parser("operator-queue", help="Show operator queue state and recent actions")
    op_queue.add_argument("--limit", type=int, default=50)
    op_retry = commands.add_parser("operator-retry", help="Unpark a pending event for retry")
    op_retry.add_argument("event_id")
    op_retry.add_argument("--actor", default="cli")
    op_retry.add_argument("--reason", default="manual retry")
    op_clear = commands.add_parser("operator-clear", help="Clear parked tracking for one event or all")
    op_clear.add_argument("--event-id", default=None)
    op_clear.add_argument("--actor", default="cli")
    op_clear.add_argument("--reason", default="manual clear")
    commands.add_parser("status")
    commands.add_parser("recalculate-expectations", help="Refresh current estimates from recorded outcomes")
    drift_cmd = commands.add_parser("drift-report", help="Measurable drift report from ledger data, scored against identity anchor")
    drift_cmd.add_argument("--window", type=int, default=200)
    rej_cmd = commands.add_parser("rejection-summary", help="Aggregate gate rejections and annulments for host review")
    rej_cmd.add_argument("--limit", type=int, default=100)
    id_cmd = commands.add_parser("identity-update", help="Authorize a legitimate identity-core change (sanctioned growth path)")
    id_cmd.add_argument("--actor", default="operator")
    id_cmd.add_argument("--reason", required=True, help="Why this identity change is legitimate (e.g. trauma, growth)")
    compact = commands.add_parser("compact-history", help="Losslessly compress completed event requests")
    compact.add_argument("--apply", action="store_true", help="Archive completed requests (default is preview)")
    commands.add_parser("migrate", help="Apply schema, recall-index, and behavior-default migrations to an existing database")
    commands.add_parser("compress-memories", help="Gist old low-strength memories into key points; full text is archived losslessly")
    commands.add_parser("reconcile-stores", help="Detect and repair memories vs durable_state divergence")
    commands.add_parser("timeline").add_argument("--limit", type=int, default=100)
    commands.add_parser("learned").add_argument("topic")
    commands.add_parser("remember", help="Save an approved memory in this character's log").add_argument(
        "memory", type=Path, help="Memory JSON file or - for stdin")
    enqueue_parser = commands.add_parser("enqueue")
    enqueue_parser.add_argument("event", type=Path)
    enqueue_parser.add_argument("--actor-id", help="Trusted speaker ID; fills relationship_target on incoming events")
    finish = commands.add_parser("resolve")
    finish.add_argument("decision", type=Path)
    finish.add_argument("--receipt", action="store_true", help="Return only the accepted event ID, status and reply")
    finish.add_argument("--body-feedback", action="store_true", help="Include private body response in the receipt")
    args = parser.parse_args(argv)
    if not getattr(args, "command", None):
        # A bare invocation is a harness error, not a silent success.
        parser.print_usage(sys.stderr)
        return 2
    if args.command == "resolve" and args.body_feedback and not args.receipt:
        parser.error("--body-feedback requires --receipt")
    if args.command == "prepare" and args.world == args.event == Path("-"):
        parser.error("Read either --event or --world from stdin")
    if args.command == "timeline" and args.limit < 1:
        parser.error("--limit must be positive")
    if args.command == "context-notes" and args.notes_command == "list" and not 1 <= args.limit <= 100:
        parser.error("--limit must be between 1 and 100")
    try:
        if args.characters_dir is not None:
            args.db = character_database(args.characters_dir, args.character_id)
            if args.command == "init":
                result = initialize_profile(args.characters_dir, args.character_id, args.card, log=args.log,
                                            slug=args.slug, idle_seconds=args.idle_seconds,
                                            import_history=args.import_history, history_at=args.history_at, from_db=args.from_db)
                print(json.dumps(result))
                return 0
        if args.command == "init" and args.from_db:
            parser.error("--from-db requires --characters-dir and --character-id")
        if args.command != "init" and not args.db.is_file():
            parser.error("Initialize the character database first")
        if args.command != "run" or args.once:
            # Tight separators: this is the host-facing packet boundary, where
            # every byte between tokens reaches the LLM prompt verbatim.
            print(json.dumps(execute(args.db, args), ensure_ascii=False, separators=(",", ":")), flush=True)
            return 0
        while True:
            result = execute(args.db, args)
            if result["status"] in ("ended", "deleting", "deleted"):
                return 0
            if result["status"] in ("pending", "failed"):
                print(json.dumps(result, separators=(",", ":")), flush=True)
            else:
                time.sleep(1)
    except KeyboardInterrupt:
        return 0
    except _ResolveFailure as exc:
        # The resolve transaction has rolled back; record the failure on a fresh
        # connection, then surface the original validation error to the host.
        try:
            with closing(_runtime_connection(args.db)) as err_conn:
                with staged_transaction(err_conn):
                    cfg = runtime_config(err_conn)
                    park_limit = int(cfg.get("operator_park_limit", 3))
                    operator_queue.record_failure(
                        err_conn, exc.event_id, "resolve", str(exc.original),
                        job_id=f"cli:{exc.event_id}", park_limit=park_limit,
                    )
        except (OSError, sqlite3.Error):
            pass
        parser.exit(1, f"{exc.original}\n")
    except (OSError, ValueError, sqlite3.Error) as exc:
        parser.exit(1, f"{exc}\n")


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
