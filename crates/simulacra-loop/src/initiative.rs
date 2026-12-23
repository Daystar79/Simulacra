//! Feasible next steps for wants the character already has (port of
//! `golem_loop_modules/initiative.py`, Simulacra@0ad12bc + 4b79214).
//! Persistent wants (goals, motivations, curiosity, felt pulls) meet the
//! branches, tools, books, and contacts that are actually available; the
//! offer confers no permission and the character may always decline.

use crate::projection::text::message_text;
use crate::{arr, get_s, Json, LoopError, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map};
use simulacra_memory::learning::{contextual_forecast, scores, topic_key};
use simulacra_memory::recall::{content_terms, cue_occurs};
use std::collections::{BTreeMap, BTreeSet};

/// Match familiar action words when a simulated branch is available. Tool
/// descriptions, shelf titles, and authorized recipient IDs supply other cues.
pub const BRANCH_TERMS: &[(&str, &[&str])] = &[
    ("write", &["write", "draft", "poem", "verse", "notebook"]),
    ("read", &["read", "book", "passage"]),
    ("learn", &["learn", "study", "practice"]),
    ("investigate", &["investigate", "research", "question"]),
    ("reflect", &["reflect", "ponder"]),
    ("draw", &["draw", "paint", "sketch"]),
    ("compose", &["compose", "music", "song"]),
    ("organize", &["organize", "sort", "tidy"]),
    ("rest", &["rest", "relax"]),
];
pub const READY_RESULTS: &[&str] = &["completed", "blocked", "unavailable", "failed"];
pub const CONTACT_TERMS: &[&str] = &["share", "talk", "conversation", "message", "letter", "invite", "company", "together"];

fn num(v: Option<&Json>) -> f64 {
    v.and_then(|v| v.as_f64()).unwrap_or(0.0)
}

/// Wants drawn from felt emotion, bodily drive, and relational pull
/// (Simulacra 4b79214). An intimate want is offered from the character's own
/// state — attraction, sexual drive, or even boredom — not from how well they
/// know the person. The act itself is gated separately in `selected`, and the
/// recipient can always decline. Adult eligibility is enforced upstream in Golem.
fn romantic_wants(request: &Json, context: &Json) -> Vec<(String, String)> {
    let mut wants = Vec::new();
    let snapshot = &request["tick"]["psychosomatic_snapshot"];
    let emotions = snapshot.pointer("/affective_state/emotions").cloned().unwrap_or(Json::Object(Map::new()));
    // Rust keeps appraisal_effects on next_history rather than inside the
    // snapshot; read both so either runtime shape works.
    let appraisal = snapshot
        .get("appraisal_effects")
        .cloned()
        .or_else(|| request.pointer("/tick/next_history/appraisal_effects").cloned())
        .unwrap_or(Json::Object(Map::new()));
    let autonomic = snapshot.get("autonomic_state").cloned().unwrap_or(Json::Object(Map::new()));
    let endocrine = snapshot
        .get("endocrine_state")
        .cloned()
        .or_else(|| autonomic.get("endocrine_state").cloned())
        .unwrap_or(Json::Object(Map::new()));
    let relational = context.get("relational_context").cloned().unwrap_or(Json::Object(Map::new()));
    let boredom_level = num(context.pointer("/drives/boredom/level"));
    let longing = num(emotions.get("longing")).max(num(emotions.get("loneliness")));
    let jealousy = num(emotions.get("jealousy"));
    let drive = num(autonomic.get("sexual_drive"))
        .max(num(endocrine.get("testosterone")))
        .max(num(endocrine.get("estradiol")));
    for contact in arr(context.get("contacts").unwrap_or(&Json::Null)) {
        if !contact.get("available").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let Some(person) = get_s(contact, "id") else { continue };
        let bond = relational.get(person).cloned().unwrap_or(Json::Object(Map::new()));
        let attr_e = num(bond.get("attraction_emotional"));
        let attr_p = num(bond.get("attraction_physical"));
        let attraction = num(appraisal.get("attraction")).max(attr_e).max(attr_p);
        if longing >= 20.0 {
            wants.push((
                format!("contact:{person}:longing"),
                format!("Reach out to {person} — you miss them and the ache is at {longing:.0} out of 100."),
            ));
        }
        if jealousy >= 20.0 {
            wants.push((
                format!("contact:{person}:jealousy"),
                format!("Something about {person} is sitting wrong — jealousy is at {jealousy:.0} out of 100."),
            ));
        }
        // The character's own desire, whatever its source: appraisal attraction,
        // bodily drive, or plain boredom looking for company.
        let desire = attraction
            .max(if attraction >= 20.0 { drive } else { 0.0 })
            .max(if attraction >= 20.0 { boredom_level } else { 0.0 });
        if desire >= 40.0 {
            wants.push((
                format!("contact:{person}:intimate"),
                format!("You want {person} — the pull is at {desire:.0} out of 100. You could reach out and see; they are free to say no."),
            ));
        } else if attraction >= 25.0 && attr_e >= 40.0 {
            wants.push((
                format!("contact:{person}:romantic"),
                format!("You are drawn to {person} — you could call, or tell them how you feel."),
            ));
        }
    }
    wants
}

/// Surface up to two feasible opportunities on the request's behavior_context.
pub fn prepare(config: &Json, request: &mut Json, outstanding: &[Json]) {
    if request.get("behavior_context").is_none()
        || get_s(&request["tick"]["next_history"], "activity") == Some("sleeping")
    {
        return;
    }
    let context = request.get("behavior_context").cloned().unwrap_or(Json::Object(Map::new()));
    let mut wants: Vec<(String, String)> = Vec::new();
    if let Some(goals) = request.get("current_goals").and_then(|g| g.as_object()) {
        for (key, goal) in goals {
            if get_s(goal, "status").unwrap_or("active") == "active" {
                if let Some(objective) = get_s(goal, "objective") {
                    wants.push((format!("goal:{key}"), objective.to_string()));
                }
            }
        }
    }
    if let Some(motives) = request.get("motivations").and_then(|m| m.as_object()) {
        for (key, motive) in motives {
            if get_s(motive, "status").unwrap_or("active") == "active" {
                if let Some(reason) = get_s(motive, "reason") {
                    wants.push((format!("motivation:{key}"), reason.to_string()));
                }
            }
        }
    }
    for item in arr(context.pointer("/drives/curiosity").unwrap_or(&Json::Null)) {
        let target = get_s(item, "target").unwrap_or("");
        let band = get_s(item, "band").unwrap_or("");
        if target.starts_with("book:") && ["present", "strong"].contains(&band) {
            if let Some(label) = get_s(item, "label") {
                wants.push((target.to_string(), label.to_string()));
            }
        }
    }
    wants.extend(romantic_wants(request, &context));
    // Golem's boredom reading also counts as a want (Simulacra 4b79214).
    if let Some(band) = context.pointer("/drives/boredom/band").and_then(|v| v.as_str()) {
        if ["present", "strong"].contains(&band) {
            let level = num(context.pointer("/drives/boredom/level"));
            wants.push((
                "drive:boredom".to_string(),
                format!("Ease the restlessness at {level:.0} out of 100 — read, write, draw, play, or explore"),
            ));
        }
    }
    if wants.is_empty() {
        return;
    }

    let event = request["event"].clone();
    let world = request.get("world").cloned().unwrap_or(Json::Object(Map::new()));
    let mut cue_parts = vec![message_text(&event)];
    for obs in arr(world.get("observations").unwrap_or(&Json::Null)) {
        if let Some(o) = obs.as_str() {
            cue_parts.push(o.to_string());
        }
    }
    let cues = content_terms(&cue_parts.join(" "));
    let focus = request.pointer("/attention/current/id").and_then(|v| v.as_str()).map(String::from);
    let available: BTreeSet<String> = arr(context.get("possibilities").unwrap_or(&Json::Null))
        .iter()
        .filter(|item| item.get("available").and_then(|v| v.as_bool()).unwrap_or(false))
        .filter_map(|item| get_s(item, "id").map(String::from))
        .collect();
    let contacts: Vec<String> = arr(context.get("contacts").unwrap_or(&Json::Null))
        .iter()
        .filter(|item| item.get("available").and_then(|v| v.as_bool()).unwrap_or(false))
        .filter_map(|item| get_s(item, "id").map(String::from))
        .collect();
    let busy: BTreeSet<String> = outstanding
        .iter()
        .filter_map(|item| get_s(item, "tool").map(String::from))
        .collect();
    let mut books: BTreeMap<String, Json> = BTreeMap::new();
    for book in arr(request.pointer("/reading_shelf/books").unwrap_or(&Json::Null)) {
        if !book.get("finished").and_then(|v| v.as_bool()).unwrap_or(false) {
            if let Some(id) = get_s(book, "id") {
                books.insert(format!("book:{id}"), book.clone());
            }
        }
    }

    let mut options: Vec<(f64, Json)> = Vec::new();
    for (want, label) in &wants {
        let terms = content_terms(label);
        let is_focus = focus.as_deref() == Some(want.as_str());
        let relevance = 4.0 * is_focus as u8 as f64 + terms.intersection(&cues).count() as f64;
        let mut candidates: Vec<(f64, Json)> = Vec::new();
        for tool in arr(world.get("tools").unwrap_or(&Json::Null)) {
            let id = get_s(tool, "id").unwrap_or("");
            let branch = get_s(tool, "branch").unwrap_or("");
            let description = get_s(tool, "description").unwrap_or("");
            let tool_terms = content_terms(&format!("{branch} {description}"));
            let overlap = terms.intersection(&tool_terms).count();
            if !busy.contains(id) && overlap > 0 {
                candidates.push((
                    3.0 + overlap as f64,
                    json!({"branch": branch, "tool": id, "step": description}),
                ));
            }
        }
        if available.contains("read") {
            if let Some(book) = books.get(want) {
                candidates.push((
                    3.0,
                    json!({
                        "branch": "read",
                        "book": get_s(book, "id").unwrap_or(""),
                        "step": format!("Read from {}.", get_s(book, "title").unwrap_or("")),
                    }),
                ));
            }
        }
        for contact in &contacts {
            // A want aimed at a specific person always offers that channel.
            if want.starts_with("contact:") && want.split(':').nth(1) == Some(contact.as_str()) {
                candidates.push((
                    4.0,
                    json!({"branch": "contact", "recipient": contact, "step": label.chars().take(240).collect::<String>()}),
                ));
            } else if terms.iter().any(|t| CONTACT_TERMS.contains(&t.as_str()))
                && cue_occurs(&contact.to_lowercase(), &label.to_lowercase())
            {
                candidates.push((
                    3.0,
                    json!({
                        "branch": "contact",
                        "recipient": contact,
                        "step": format!("You could reach out to {contact} through an available channel."),
                    }),
                ));
            }
        }
        for (branch, words) in BRANCH_TERMS {
            let overlap = words.iter().filter(|w| cues.contains(**w)).count();
            if available.contains(*branch) && terms.iter().any(|t| words.contains(&t.as_str())) {
                candidates.push((
                    1.0 + overlap as f64,
                    json!({"branch": branch, "step": format!("Take a small step through {branch}.")}),
                ));
            }
        }
        if let Some((rank, option)) = candidates.into_iter().max_by(|a, b| a.0.total_cmp(&b.0)) {
            let mut option = option.as_object().cloned().unwrap_or_default();
            option.insert("want".to_string(), json!(want));
            option.insert("what_you_want".to_string(), json!(label.chars().take(240).collect::<String>()));
            options.push((relevance + rank, Json::Object(option)));
        }
    }

    if options.is_empty() {
        return;
    }
    options.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut opportunities = Vec::new();
    for (index, (_, option)) in options.into_iter().take(2).enumerate() {
        let mut option = option.as_object().cloned().unwrap_or_default();
        let topic = assessment_topic(&Json::Object(option.clone()));
        if let Ok(topic) = topic {
            if let Some(prior) = contextual_forecast(config, &topic, &dimensions(&Json::Object(option.clone()))) {
                option.insert("from_similar_experiences".to_string(), prior);
            }
        }
        let mut entry = Map::new();
        entry.insert("id".to_string(), json!(format!("opportunity:{}", index + 1)));
        entry.append(&mut option);
        opportunities.push(Json::Object(entry));
    }
    if let Some(bc) = request.get("behavior_context").and_then(|b| b.as_object()).cloned() {
        let mut bc = bc;
        bc.insert("opportunities".to_string(), Json::Array(opportunities));
        request.as_object_mut().unwrap().insert("behavior_context".to_string(), Json::Object(bc));
    }
}

fn topic_of(option: &Json) -> Result<String> {
    let where_ = get_s(option, "recipient")
        .or_else(|| get_s(option, "tool"))
        .or_else(|| get_s(option, "book"))
        .unwrap_or("");
    topic_key(&format!(
        "initiative:{}:{}:{where_}",
        get_s(option, "want").unwrap_or(""),
        get_s(option, "branch").unwrap_or("")
    ))
    .map_err(|e| LoopError::invalid(e.to_string()))
}

pub fn dimensions(option: &Json) -> Json {
    let mut context = Map::new();
    for key in ["want", "tool", "book", "recipient"] {
        if let Some(v) = option.get(key) {
            context.insert(key.to_string(), v.clone());
        }
    }
    json!({"situation": get_s(option, "branch").unwrap_or(""), "context": Json::Object(context)})
}

pub fn assessment_topic(option: &Json) -> Result<String> {
    topic_of(option)
}

/// Validate a chosen opportunity against the prepared list and build the
/// pursuit record stored on behavior_resolution.initiative.
pub fn selected(request: &Json, choice: Option<&Json>, decision: &Json) -> Result<Option<Json>> {
    let Some(choice) = choice else { return Ok(None) };
    if choice.get("opportunity").is_none() && choice.get("expectation").is_none() {
        return Ok(None);
    }
    if get_s(choice, "choice") != Some("select") || !choice.get("opportunity").map(|v| v.is_string()).unwrap_or(false) {
        return Err(LoopError::invalid("Link an expectation to an opportunity you are choosing to pursue"));
    }
    let opportunity_id = get_s(choice, "opportunity").unwrap_or("");
    let opportunities = arr(request.pointer("/behavior_context/opportunities").unwrap_or(&Json::Null));
    let option = opportunities.iter().find(|item| get_s(item, "id") == Some(opportunity_id));
    let selected_tool = choice
        .get("tool_call")
        .filter(|t| t.is_object())
        .and_then(|t| get_s(t, "id"))
        .map(String::from);
    let matches = option.map(|option| {
        get_s(option, "branch") == get_s(choice, "branch")
            && get_s(option, "recipient") == get_s(choice, "recipient")
            && get_s(option, "tool").map(String::from) == selected_tool
    });
    let Some(option) = option.filter(|_| matches.unwrap_or(false)) else {
        return Err(LoopError::invalid("Use a prepared opportunity that matches the selected action"));
    };
    // Hard gate: an intimate approach is never pursued into a scene that
    // carries threat, or toward a recipient who has already refused or
    // withdrawn a similar approach. The recipient's answer is final.
    if get_s(option, "want").unwrap_or("").ends_with(":intimate") {
        let threat = request.pointer("/event/stimulus/threat_level").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if threat >= 60.0 {
            return Err(LoopError::invalid(
                "An intimate step cannot be pursued while threat is present; consent under pressure is not consent",
            ));
        }
        let prior_choice = get_s(request.pointer("/behavior_context/previous_judgment").unwrap_or(&Json::Null), "choice");
        if matches!(prior_choice, Some("refuse") | Some("withdraw")) {
            return Err(LoopError::invalid(
                "That person already declined or withdrew a similar approach; respect it unless circumstances genuinely change",
            ));
        }
    }
    if let Some(book) = get_s(option, "book") {
        let activity = decision
            .get("activity")
            .filter(|a| a.is_object())
            .or_else(|| request.get("activity").filter(|a| a.is_object()))
            .cloned()
            .unwrap_or(Json::Object(Map::new()));
        let data_book = activity.pointer("/data/book").and_then(|v| v.as_str());
        if data_book != Some(book) {
            return Err(LoopError::invalid("Start or continue the book named by the selected opportunity"));
        }
    }
    let mut record = Map::new();
    for key in ["want", "what_you_want", "branch", "step", "tool", "book", "recipient"] {
        if let Some(v) = option.get(key) {
            record.insert(key.to_string(), v.clone());
        }
    }
    if let Some(prediction) = choice.get("expectation") {
        let valid_keys: BTreeSet<&str> = ["benefit", "cost", "wait_cost"].into_iter().collect();
        let keys: BTreeSet<&str> = prediction
            .as_object()
            .map(|o| o.keys().map(|k| k.as_str()).collect())
            .unwrap_or_default();
        if !prediction.is_object() || keys.difference(&valid_keys).next().is_some() {
            return Err(LoopError::invalid("Give expected benefit and cost and optionally the cost of waiting"));
        }
        let mut expected = scores(prediction).map_err(|e| LoopError::invalid(e.to_string()))?;
        if let Some(value) = prediction.get("wait_cost") {
            let ok = value.as_i64().map(|v| (0..=100).contains(&v)).unwrap_or(false);
            if !ok {
                return Err(LoopError::invalid("Expected cost of waiting must be an integer from 0 to 100"));
            }
            expected.insert("wait_cost".to_string(), value.clone());
        }
        record.insert("expected".to_string(), Json::Object(expected));
    }
    Ok(Some(Json::Object(record)))
}

/// Resolve a pursuit's observed outcome for the current event, if any.
/// Returns the record with `what_happened` plus whether the outcome is confirmed.
pub fn result(db: &Connection, event: &Json, activity: Option<&Json>) -> Result<Option<(Json, bool)>> {
    if let Some(world) = event.get("world_result") {
        if let Some(initiative) = world.get("initiative") {
            let status = get_s(world, "status").unwrap_or("");
            let mut record = initiative.as_object().cloned().unwrap_or_default();
            let happened = world
                .get("result")
                .filter(|r| r.is_string())
                .cloned()
                .unwrap_or_else(|| json!(status));
            record.insert("what_happened".to_string(), happened);
            return Ok(Some((Json::Object(record), READY_RESULTS.contains(&status))));
        }
    }
    if let Some(delivery_id) = get_s(event, "related_delivery_id") {
        let row = db
            .query_row(
                "SELECT json_extract(e.request, '$.behavior_resolution.initiative') FROM behavior_delivery AS d JOIN events AS e ON d.event_id=e.id WHERE d.id=?",
                params![delivery_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?;
        if let Some(Some(raw)) = row {
            let initiative: Json = serde_json::from_str(&raw)?;
            let response = get_s(event, "interpersonal_response").unwrap_or("");
            let happened = match response {
                "accepted" => "They accepted.",
                "declined" => "They declined.",
                "deferred" => "They put it off.",
                "withdrawn" => "The request was withdrawn.",
                _ => "A reply arrived.",
            };
            let mut record = initiative.as_object().cloned().unwrap_or_default();
            record.insert("what_happened".to_string(), json!(happened));
            return Ok(Some((Json::Object(record), true)));
        }
    }
    if let Some(due) = get_s(event, "activity_due") {
        if let Some(activity) = activity {
            if get_s(activity, "id") == Some(due) {
                if let Some(start_event_id) = get_s(activity, "start_event_id") {
                    let row = db
                        .query_row(
                            "SELECT json_extract(request, '$.behavior_resolution.initiative') FROM events WHERE id=?",
                            params![start_event_id],
                            |r| r.get::<_, Option<String>>(0),
                        )
                        .optional()?;
                    if let Some(Some(raw)) = row {
                        let initiative: Json = serde_json::from_str(&raw)?;
                        let mut record = initiative.as_object().cloned().unwrap_or_default();
                        record.insert("what_happened".to_string(), json!("The planned time for the activity has ended."));
                        return Ok(Some((Json::Object(record), false)));
                    }
                }
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base_request() -> Json {
        json!({
            "tick": {"next_history": {"activity": "awake"}, "psychosomatic_snapshot": {
                "autonomic_state": {"activity": "awake"},
                "affective_state": {"emotions": {}},
            }},
            "event": {"id": "e1", "kind": "idle", "text": "A quiet afternoon."},
            "at": "2026-12-22T12:00:00Z",
            "behavior_context": {
                "possibilities": [
                    {"id": "read", "available": true},
                    {"id": "write", "available": true},
                    {"id": "contact", "available": true}
                ],
                "contacts": [{"id": "mira", "available": true}],
                "drives": {"boredom": {"level": 0, "band": "quiet"}, "curiosity": []}
            },
            "world": {"tools": [], "observations": []}
        })
    }

    #[test]
    fn goal_want_offers_matching_branch() {
        let config = json!({});
        let mut request = base_request();
        request.as_object_mut().unwrap().insert(
            "current_goals".to_string(),
            json!({"g1": {"status": "active", "objective": "Write a poem about the sea"}}),
        );
        prepare(&config, &mut request, &[]);
        let opportunities = request.pointer("/behavior_context/opportunities").and_then(|o| o.as_array()).cloned().unwrap_or_default();
        assert_eq!(opportunities.len(), 1);
        assert_eq!(opportunities[0]["want"], json!("goal:g1"));
        assert_eq!(opportunities[0]["branch"], json!("write"));
        assert_eq!(opportunities[0]["id"], json!("opportunity:1"));
    }

    #[test]
    fn boredom_alone_creates_actionable_opportunities_without_goals() {
        let config = json!({});
        let mut request = base_request();
        request.pointer_mut("/behavior_context/drives/boredom").map(|b| {
            *b = json!({"level": 55, "band": "strong"});
        });
        prepare(&config, &mut request, &[]);
        let opportunities = request.pointer("/behavior_context/opportunities").and_then(|o| o.as_array()).cloned().unwrap_or_default();
        assert!(!opportunities.is_empty(), "boredom at strong band must produce an opportunity");
        assert_eq!(opportunities[0]["want"], json!("drive:boredom"));
        assert!(opportunities[0].get("branch").is_some());
    }

    #[test]
    fn low_boredom_creates_no_opportunities_without_goals() {
        let config = json!({});
        let mut request = base_request();
        request.pointer_mut("/behavior_context/drives/boredom").map(|b| {
            *b = json!({"level": 10, "band": "faint"});
        });
        prepare(&config, &mut request, &[]);
        assert!(request.pointer("/behavior_context/opportunities").is_none());
    }

    #[test]
    fn boredom_opportunity_prefers_world_tool_matching_scene() {
        let config = json!({});
        let mut request = base_request();
        request.pointer_mut("/behavior_context/drives/boredom").map(|b| {
            *b = json!({"level": 55, "band": "strong"});
        });
        request.as_object_mut().unwrap().insert(
            "world".to_string(),
            json!({"tools": [{"id": "pen", "branch": "write", "description": "Write a note with the pen"}], "observations": []}),
        );
        prepare(&config, &mut request, &[]);
        let opportunities = request.pointer("/behavior_context/opportunities").and_then(|o| o.as_array()).cloned().unwrap_or_default();
        assert_eq!(opportunities[0]["tool"], json!("pen"));
        assert_eq!(opportunities[0]["branch"], json!("write"));
    }

    #[test]
    fn selected_rejects_mismatched_opportunity() {
        let config = json!({});
        let mut request = base_request();
        request.as_object_mut().unwrap().insert(
            "current_goals".to_string(),
            json!({"g1": {"status": "active", "objective": "Write a poem about the sea"}}),
        );
        prepare(&config, &mut request, &[]);
        let choice = json!({"choice": "select", "branch": "read", "opportunity": "opportunity:1"});
        let err = selected(&request, Some(&choice), &json!({})).unwrap_err();
        assert!(err.to_string().contains("prepared opportunity"));
        let good = json!({"choice": "select", "branch": "write", "opportunity": "opportunity:1"});
        let record = selected(&request, Some(&good), &json!({})).unwrap().unwrap();
        assert_eq!(record["want"], json!("goal:g1"));
        assert_eq!(record["branch"], json!("write"));
    }

    #[test]
    fn expectation_wait_cost_must_be_integer_0_to_100() {
        let config = json!({});
        let mut request = base_request();
        request.as_object_mut().unwrap().insert(
            "current_goals".to_string(),
            json!({"g1": {"status": "active", "objective": "Write a poem about the sea"}}),
        );
        prepare(&config, &mut request, &[]);
        let bad = json!({"choice": "select", "branch": "write", "opportunity": "opportunity:1",
            "expectation": {"benefit": 50, "cost": 20, "wait_cost": 140}});
        let err = selected(&request, Some(&bad), &json!({})).unwrap_err();
        assert!(err.to_string().contains("cost of waiting"));
        let good = json!({"choice": "select", "branch": "write", "opportunity": "opportunity:1",
            "expectation": {"benefit": 50, "cost": 20, "wait_cost": 30}});
        let record = selected(&request, Some(&good), &json!({})).unwrap().unwrap();
        assert_eq!(record["expected"]["wait_cost"], json!(30));
    }

    #[test]
    fn intimate_step_blocked_by_threat_and_prior_refusal() {
        let config = json!({});
        let mut request = base_request();
        request.pointer_mut("/tick/psychosomatic_snapshot/affective_state/emotions").map(|e| {
            *e = json!({"longing": 60});
        });
        request.pointer_mut("/behavior_context").map(|bc| {
            bc.as_object_mut().unwrap().insert("relational_context".to_string(), json!({"mira": {"attraction_emotional": 50}}));
        });
        prepare(&config, &mut request, &[]);
        let opportunities = request.pointer("/behavior_context/opportunities").and_then(|o| o.as_array()).cloned().unwrap_or_default();
        let intimate = opportunities.iter().find(|o| get_s(o, "want").map(|w| w.ends_with(":intimate")).unwrap_or(false));
        assert!(intimate.is_some(), "longing plus attraction offers an intimate step");
        let id = get_s(intimate.unwrap(), "id").unwrap_or("").to_string();

        // Threat present: the approach is blocked outright.
        let mut threatened = request.clone();
        threatened.pointer_mut("/event").map(|e| {
            e.as_object_mut().unwrap().insert("stimulus".to_string(), json!({"threat_level": 70}));
        });
        let choice = json!({"choice": "select", "branch": "contact", "recipient": "mira", "opportunity": id});
        let err = selected(&threatened, Some(&choice), &json!({})).unwrap_err();
        assert!(err.to_string().contains("threat is present"));

        // A prior refusal or withdrawal is respected.
        let mut refused = request.clone();
        refused.pointer_mut("/behavior_context").map(|bc| {
            bc.as_object_mut().unwrap().insert("previous_judgment".to_string(), json!({"choice": "refuse"}));
        });
        let err = selected(&refused, Some(&choice), &json!({})).unwrap_err();
        assert!(err.to_string().contains("already declined"));

        // Without threat or prior refusal the step is offered.
        assert!(selected(&request, Some(&choice), &json!({})).unwrap().is_some());
    }
}
