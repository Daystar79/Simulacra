"""Learned observations, contextual expectations, and expectation recalculation."""

from __future__ import annotations

import json
import re
import sys
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

_scripts_dir = str(Path(__file__).resolve().parents[1])
if _scripts_dir not in sys.path:
    sys.path.insert(0, _scripts_dir)

from golem_loop_modules import recall
from golem_loop_modules.projection import memory_cue_text, message_text, resolve_relationship_target  # noqa: E402

RECENT_LIMIT = 12

_OBSERVATION_STOPWORDS = {
    "about", "after", "again", "before", "being", "between", "both", "Could", "could",
    "every", "first", "from", "have", "into", "just", "like", "made", "make", "more",
    "most", "Never", "never", "only", "other", "over", "same", "some", "still", "such",
    "than", "that", "their", "them", "then", "there", "these", "they", "this", "those",
    "through", "under", "very", "what", "when", "where", "which", "while", "with", "would",
}


def relevant_expectations(expectations, event, recent, limit=12):
    """Surface matching learned topics, not the entire cumulative expectation map."""
    topics = []
    for candidate in [event.get("topic"), *(item.get("topic") for item in reversed(recent))]:
        if isinstance(candidate, str):
            key = candidate.strip().casefold()
            if key and key not in topics and key in expectations:
                topics.append(key)
        if len(topics) >= limit:
            break
    if len(topics) < limit and isinstance(event, dict):
        haystack = " ".join(
            str(t) for t in (message_text(event), event.get("context")) if isinstance(t, str) and t.strip()
        ).casefold()
        if haystack:
            for key in expectations:
                if key not in topics and re.search(rf"(?<!\w){re.escape(key)}(?!\w)", haystack):
                    topics.append(key)
                    if len(topics) >= limit:
                        break
    return {key: expectations[key] for key in topics}


def topic_key(topic):
    if not isinstance(topic, str) or not topic.strip():
        raise ValueError("A learning topic must be nonempty text")
    return topic.strip().casefold()


def learned_observations(connection, topic, limit=-1):
    records = connection.execute(
        """SELECT events.id, observations.data FROM observations
           JOIN events ON events.id = observations.event_id
           WHERE observations.topic = ? ORDER BY events.due DESC, events.rowid DESC LIMIT ?""",
        (topic_key(topic), limit),
    )
    return [{**json.loads(row["data"]), "event_id": row["id"]} for row in reversed(records.fetchall())]


def relevant_learned_observations(connection, event, limit=RECENT_LIMIT):
    """Retrieve exact topic observations when event.topic is set, or utterance-relevant observations otherwise."""
    if "topic" in event:
        return learned_observations(connection, event["topic"], limit)
    haystack = " ".join(
        str(t) for t in (message_text(event), event.get("context")) if isinstance(t, str) and t.strip()
    ).casefold()
    if not haystack:
        return []
    haystack_words = {
        w for w in re.findall(r"[a-z0-9']+", haystack)
        if len(w) >= 4 and w not in _OBSERVATION_STOPWORDS
    }
    if not haystack_words:
        return []
    topic_scores = {}
    for (obs_topic,) in connection.execute("SELECT DISTINCT topic FROM observations"):
        if not obs_topic:
            continue
        normalized_topic = re.sub(r"[-_]+", " ", obs_topic).strip()
        if len(normalized_topic) >= 4 and re.search(rf"(?<!\w){re.escape(normalized_topic)}(?!\w)", haystack):
            score = 100
        else:
            topic_words = {
                w for w in re.findall(r"[a-z0-9']+", normalized_topic)
                if len(w) >= 4 and w not in _OBSERVATION_STOPWORDS
            }
            if not topic_words:
                continue
            overlap = topic_words & haystack_words
            required = 1 if len(topic_words) == 1 else 2
            if len(overlap) < required:
                continue
            score = len(overlap) * 10 + int(10 * len(overlap) / len(topic_words))
        topic_scores[obs_topic] = score
    if not topic_scores:
        return []
    # Fetch only the winning observations' bodies, even on a long-lived database.
    rows = connection.execute(
        """SELECT id, data FROM (
               SELECT events.id, observations.data, events.due, events.rowid AS sequence
               FROM json_each(?) AS scores
               JOIN observations ON observations.topic = scores.key
               JOIN events ON events.id = observations.event_id
               ORDER BY scores.value DESC, events.due DESC, events.rowid DESC LIMIT ?
           ) ORDER BY due, sequence""",
        (json.dumps(topic_scores), limit),
    )
    return [{**json.loads(row["data"]), "event_id": row["id"]} for row in rows]


def scores(value):
    if not isinstance(value, dict) or any(
        type(value.get(key)) is not int or not 0 <= value[key] <= 100 for key in ("benefit", "cost")
    ):
        raise ValueError("Benefit and cost must each be integer scores from 0 to 100")
    return {key: value[key] for key in ("benefit", "cost")}


def next_expectation(prior, observed):
    if prior is None:
        return dict(observed)
    return {key: round(0.75 * prior[key] + 0.25 * value, 2) for key, value in observed.items()}


def expectation_dimensions(event, experience=None):
    """Relational, situational and contextual cues; no static relationship assumptions."""
    experience = experience or {}
    supplied = experience.get("expectation_context", event.get("expectation_context", {}))
    if not isinstance(supplied, dict):
        raise ValueError("expectation_context must be a mapping")
    result = {}
    for dimension in ("relationship", "situation", "context"):
        value = supplied.get(dimension)
        if isinstance(value, (str, int, float, bool)):
            result[dimension] = str(value).strip().casefold()[:120]
        elif isinstance(value, dict):
            # Canonicalize a small set of explicit current-state cues; no snapshots.
            result[dimension] = {str(k)[:60]: str(v).strip().casefold()[:120]
                                 for k, v in sorted(value.items()) if isinstance(v, (str, int, float, bool))}
        elif value is not None:
            raise ValueError(f"expectation_context.{dimension} must be a scalar or mapping")
    return {key: value for key, value in result.items() if value}


def expectation_matches(entry, dimensions):
    """Rank matching situational evidence without treating past relationship states as current."""
    old = entry.get("dimensions") or {}
    if not old or not dimensions:
        return 0
    score = 0
    for dimension, weight in (("relationship", 4), ("situation", 3), ("context", 2)):
        prior, current = old.get(dimension), dimensions.get(dimension)
        if prior is None or current is None:
            continue
        if isinstance(prior, dict) and isinstance(current, dict):
            overlap = set(prior) & set(current)
            if overlap:
                score += weight * sum(prior[k] == current[k] for k in overlap) / len(overlap)
        elif prior == current:
            score += weight
    return score


def contextual_forecast(config, topic, dimensions, at=None):
    """Return matching observed evidence, falling back to legacy topic estimates."""
    records = config.get("contextual_expectations", {}).get(topic, [])
    if not isinstance(records, list):
        records = []
    ranked = sorted((entry for entry in records if isinstance(entry, dict)),
                    key=lambda entry: expectation_matches(entry, dimensions), reverse=True)
    if ranked and expectation_matches(ranked[0], dimensions) > 0:
        return ranked[0].get("predicted")
    return config.get("expectations", {}).get(topic)


def record_contextual_expectation(config, topic, dimensions, observed, at):
    """Bounded evidence per topic, retaining the relationship state at observation time."""
    if not dimensions:
        return None
    all_records = config.setdefault("contextual_expectations", {})
    records = all_records.setdefault(topic, [])
    if not isinstance(records, list):
        records = []
        all_records[topic] = records
    for entry in records:
        if entry.get("dimensions") == dimensions:
            entry["predicted"] = next_expectation(entry.get("predicted"), observed)
            entry["observations"] = entry.get("observations", 1) + 1
            entry["last_observed_at"] = at
            return entry["predicted"]
    records.append({"dimensions": dimensions, "predicted": dict(observed),
                    "observations": 1, "last_observed_at": at})
    # Cap stored contexts per topic; full episode evidence remains in the ledger.
    if len(records) > 24:
        records.sort(key=lambda item: item.get("last_observed_at", ""))
        del records[:-24]
    return dict(observed)


def recalculate_expectations(connection, config):
    """Replay recorded outcome scores, retaining each topic's original starting forecast and contextual dimensions."""
    rebuilt = {}
    contextual_scratch: dict[str, Any] = {}
    rows = connection.execute(
        """SELECT json_extract(request, '$.assessment'), json_extract(request, '$.at') FROM events
           WHERE status = 'resolved' AND json_type(request, '$.assessment') = 'object'
           ORDER BY due, rowid"""
    )
    for data, event_at in rows:
        assessment = json.loads(data)
        topic = assessment["topic"]
        observed = scores(assessment["observed"])
        prior = rebuilt.get(topic, assessment["forecast"])
        rebuilt[topic] = next_expectation(prior, observed)
        dimensions = assessment.get("dimensions")
        if isinstance(dimensions, dict) and dimensions:
            record_contextual_expectation(contextual_scratch, topic, dimensions, observed, event_at or "")
    if rebuilt:
        estimates = config.setdefault("expectations", {})
        estimates.update(rebuilt)
        if contextual_scratch.get("contextual_expectations"):
            config["contextual_expectations"] = contextual_scratch["contextual_expectations"]
        connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        # Refresh only the active event's relevant topics, not the entire map.
        pending = connection.execute(
            "SELECT id, input, request FROM events WHERE status='pending'"
        ).fetchone()
        if pending and pending["request"]:
            active_event = json.loads(pending["input"])
            active_request = json.loads(pending["request"])
            active_request["expectations"] = relevant_expectations(
                estimates, active_event, active_request.get("recent", []))
            dimensions = expectation_dimensions(active_event)
            relation = active_request.get("relationship_state")
            if relation:
                dimensions["relationship"] = {**relation["values"], "target": resolve_relationship_target(active_event)}
            active_request["situational_expectations"] = {
                topic: contextual_forecast(config, topic, dimensions)
                for topic in active_request["expectations"]
            }
            if active_event.get("expectation"):
                active_request["situational_expectations"][topic_key(active_event["topic"])] = active_event["expectation"]
            connection.execute("UPDATE events SET request=? WHERE id=?",
                               (json.dumps(active_request, separators=(",", ":")), pending["id"]))
    return {
        "expectations": config.get("expectations", {}),
        "contextual_expectations": config.get("contextual_expectations", {}),
    }


def recall_stored_memories(connection, event, stimulus=None, limit=8, *, authored=None, stamp=None, at=None,
                           sensory_cues=()):
    """Recall cue-matched durable memories stored in the SQLite memories table."""
    stim = stimulus if isinstance(stimulus, dict) else (event.get("stimulus") or {})
    explicit_cues = {
        c.strip().casefold() for c in (stim.get("memory_cues") or [])
        if isinstance(c, str) and c.strip()
    }
    explicit_cues.update(sensory_cues)
    conv = stim.get("conversation") if isinstance(stim.get("conversation"), dict) else {}
    haystack = memory_cue_text(event, conv)
    if not haystack and not explicit_cues:
        return []
    recall.ensure_schema(connection)
    if authored is not None:
        recall.sync_authored(connection, authored, stamp)
    return recall.ranked(connection, haystack, explicit_cues, at or event.get("at"), limit,
                         sensory_cues=sensory_cues)


def episode_topic(event):
    topic = event.get("topic")
    return topic.strip().casefold() if isinstance(topic, str) else ""


def episode_details(event, decision):
    return [
        line for line in (
            decision.get("outcome"), decision.get("action"), message_text(event),
            event.get("context"), decision.get("reply"),
        )
        if isinstance(line, str) and line.strip()
    ]


def index_episode(connection, event, decision, sensory_cues=()):
    if event.get("kind") == "idle" and not sensory_cues:
        return
    topic = episode_topic(event)
    terms = recall.content_terms(" ".join([topic, *episode_details(event, decision), *sensory_cues]))
    terms.update(f"sense:{cue}" for cue in sensory_cues)
    if topic:
        terms.add(f"topic:{topic}")
    connection.executemany(
        "INSERT OR IGNORE INTO episode_terms (term, event_id) VALUES (?, ?)",
        ((term, event["id"]) for term in sorted(terms)),
    )


def ensure_episode_index(connection):
    if connection.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='episode_terms'").fetchone():
        return
    connection.execute("""CREATE TABLE episode_terms (
        term TEXT NOT NULL, event_id TEXT NOT NULL, PRIMARY KEY (term, event_id)
    ) WITHOUT ROWID""")
    for row in connection.execute("""SELECT id, input, decision,
            json_extract(request, '$.behavior_resolution.status') AS behavior_status,
            json_extract(request, '$.sensory_memory_cues') AS sensory_cues FROM events
            WHERE status='resolved' AND (coalesce(json_extract(input, '$.kind'), 'incoming') != 'idle'
                 OR json_extract(request, '$.sensory_memory_cues') IS NOT NULL)"""):
        event = {**json.loads(row["input"]), "id": row["id"]}
        decision = {} if row["behavior_status"] in ("blocked", "unavailable") else json.loads(row["decision"] or "{}")
        index_episode(connection, event, decision, json.loads(row["sensory_cues"] or "[]"))


def recall_past_episodes(connection, event, before_timestamp, *, recent_after=None, target=None,
                         limit=4, scan_limit=500, sensory_cues=()):
    """Retrieve cue-matched episodes, retaining more context for recent experiences."""
    stim = event.get("stimulus") if isinstance(event.get("stimulus"), dict) else {}
    conv = stim.get("conversation") if isinstance(stim.get("conversation"), dict) else {}
    topic = episode_topic(event)
    query_parts = [message_text(event), event.get("context"), topic, conv.get("open_topic"),
                   *(stim.get("memory_cues") or []), *sensory_cues]
    terms = recall.content_terms(" ".join(part for part in query_parts if isinstance(part, str)))
    if not terms and not topic and not sensory_cues:
        return []

    ensure_episode_index(connection)
    topic_term = f"topic:{topic}" if topic else ""
    sensory_terms = {f"sense:{cue}" for cue in sensory_cues}
    single_terms = set()
    for cue in sensory_cues:
        cue_terms = recall.content_terms(cue)
        if len(cue_terms) == 1:
            single_terms.update(cue_terms)
    search = terms | sensory_terms | ({topic_term} if topic else set())
    rows = connection.execute(
        """WITH matches AS (
               SELECT t.event_id, count(*) AS overlap, max(t.term = :topic) AS topic_match,
                      max(t.term IN (SELECT value FROM json_each(:sensory_terms))) AS sensory_match
               FROM episode_terms t
               WHERE t.term IN (SELECT value FROM json_each(:terms))
               GROUP BY t.event_id
           )
           SELECT e.id, e.due, e.input, e.decision, m.overlap, m.topic_match,
                  e.due > :recent_after AS within_recent_memory,
                  json_extract(e.request,'$.behavior_resolution.status') AS behavior_status,
                  json_extract(e.request,'$.sensory_memory_cues') AS sensory_cues,
                  coalesce(json_extract(e.request,'$.emotional_intensity'),
                           json_extract(e.request,'$.tick.psychosomatic_snapshot.affective_state.emotional_intensity'),
                           50) AS intensity,
                  coalesce(json_extract(e.request,'$.physical_intensity'),0) AS physical
           FROM matches m JOIN events e ON e.id=m.event_id
           WHERE e.status='resolved' AND e.due < :before
                 AND (m.topic_match OR m.sensory_match OR m.overlap >= :minimum)
           ORDER BY (m.overlap + 3 * m.topic_match) DESC,
                    within_recent_memory DESC, max(intensity, physical) DESC,
                    e.due DESC, e.rowid DESC LIMIT :candidates""",
        {"topic": topic_term, "terms": json.dumps(sorted(search)), "before": before_timestamp,
         "sensory_terms": json.dumps(sorted(sensory_terms | single_terms)),
         "recent_after": recent_after,
         "minimum": 2 if len(terms) >= 2 else 1, "candidates": scan_limit},
    ).fetchall()
    scored = []
    for row in rows:
        past_event = json.loads(row["input"])
        decision = {} if row["behavior_status"] in ("blocked", "unavailable") else json.loads(row["decision"] or "{}")
        details = episode_details(past_event, decision)
        if not details and row["sensory_cues"]:
            details = ["Noticed " + ", ".join(json.loads(row["sensory_cues"])) + "."]
        sentences = [
            sentence.strip()
            for line in details
            for sentence in re.split(r"(?<=[.!?])\s+|\n", line)
            if sentence.strip()
        ]
        if not sentences:
            continue
        best_sentence = max(sentences, key=lambda sentence: len(terms & recall.content_terms(sentence)))
        point = recall.key_point(best_sentence)
        outcome = decision.get("outcome")
        if row["within_recent_memory"] and isinstance(outcome, str) and outcome.strip():
            outcome_point = recall.key_point(outcome)
            if outcome_point != point:
                point = f"{point} {recall.key_point(outcome, limit=79)}"
        past_target = resolve_relationship_target(past_event)
        strength = max(row["intensity"], row["physical"])
        relevance = row["overlap"] + 3 * row["topic_match"]
        scored.append((
            relevance, bool(target and past_target == target), bool(row["within_recent_memory"]),
            strength, row["due"],
            {"id": f"episode:{row['id']}", "kind": "episode", "detail": "key_point",
             "emotional_intensity": row["intensity"], "physical_intensity": row["physical"],
             "strength": strength, "at": datetime.fromtimestamp(row["due"], timezone.utc).isoformat(),
             "summary": f"with {past_target}: {point}" if past_target else point},
        ))
    scored.sort(key=lambda item: item[:-1], reverse=True)
    return [item[-1] for item in scored[:limit]]
