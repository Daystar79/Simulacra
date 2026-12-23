//! Surface feasible next steps for wants the character already has
//! (port of `golem_loop_modules/initiative.py`).

use std::collections::{BTreeSet, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use simulacra_memory::learning::{contextual_forecast, scores, topic_key};
use simulacra_memory::recall::{content_terms, cue_occurs};

use crate::projection::text::message_text;
use crate::{arr, get, get_b, get_f, get_s, obj, s, Json, LoopError, Result};

lazy_static::lazy_static! {
    static ref BRANCH_TERMS: Vec<(&'static str, HashSet<&'static str>)> = vec![
        ("write", ["write", "draft", "poem", "verse", "notebook"].into_iter().collect()),
        ("read", ["read", "book", "passage"].into_iter().collect()),
        ("learn", ["learn", "study", "practice"].into_iter().collect()),
        ("investigate", ["investigate", "research", "question"].into_iter().collect()),
        ("reflect", ["reflect", "ponder"].into_iter().collect()),
        ("draw", ["draw", "paint", "sketch"].into_iter().collect()),
        ("compose", ["compose", "music", "song"].into_iter().collect()),
        ("organize", ["organize", "sort", "tidy"].into_iter().collect()),
        ("rest", ["rest", "relax"].into_iter().collect()),
    ];
    static ref READY_RESULTS: HashSet<&'static str> =
        ["completed", "blocked", "unavailable", "failed"].into_iter().collect();
    static ref CONTACT_TERMS: HashSet<&'static str> =
        ["share", "talk", "conversation", "message", "letter", "invite", "company", "together"].into_iter().collect();
}

fn _romantic_wants(request: &Json, context: &Json) -> Vec<(String, String)> {
    let mut wants = Vec::new();
    let snapshot = &request["tick"]["psychosomatic_snapshot"];
    let emotions = get(snapshot, "affective_state").and_then(|a| get(a, "emotions")).map(obj).unwrap_or(obj(&Json::Null));
    let appraisal = get(snapshot, "appraisal_effects").map(obj).unwrap_or(obj(&Json::Null));
    let autonomic = get(snapshot, "autonomic_state").map(obj).unwrap_or(obj(&Json::Null));
    let relational = get(context, "relational_context").map(obj).unwrap_or(obj(&Json::Null));
    let contacts: Vec<(String, bool)> = arr(get(context, "contacts").unwrap_or(&Json::Null))
        .iter()
        .filter_map(|item| {
            let id = get_s(item, "id")?;
            Some((id.to_string(), get_b(item, "available").unwrap_or(false)))
        })
        .collect();
    let longing = emotions.get("longing").and_then(|v| v.as_f64()).unwrap_or(0.0)
        .max(emotions.get("loneliness").and_then(|v| v.as_f64()).unwrap_or(0.0));
    let jealousy = emotions.get("jealousy").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let drive = autonomic.get("sexual_drive").and_then(|v| v.as_f64()).unwrap_or(0.0)
        .max(get(snapshot, "endocrine_state").map(|e| get_f(e, "testosterone").unwrap_or(0.0)).unwrap_or(0.0))
        .max(get(snapshot, "endocrine_state").map(|e| get_f(e, "estradiol").unwrap_or(0.0)).unwrap_or(0.0));
    let drives_boredom = get(context, "drives")
        .and_then(|d| get(d, "boredom"))
        .and_then(|b| get_f(b, "level"))
        .unwrap_or(0.0);
    for (person, available) in &contacts {
        if !available {
            continue;
        }
        let bond = relational.get(person).map(obj).unwrap_or(obj(&Json::Null));
        let attr_e = bond.get("attraction_emotional").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let attr_p = bond.get("attraction_physical").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let attraction = appraisal.get("attraction").and_then(|v| v.as_f64()).unwrap_or(0.0).max(attr_e).max(attr_p);
        if longing >= 20.0 {
            wants.push((
                format!("contact:{person}:longing"),
                format!("Reach out to {person} — you miss them and the ache is at {:.0} out of 100.", longing),
            ));
        }
        if jealousy >= 20.0 {
            wants.push((
                format!("contact:{person}:jealousy"),
                format!("Something about {person} is sitting wrong — jealousy is at {:.0} out of 100.", jealousy),
            ));
        }
        let desire = attraction.max(if attraction >= 20.0 { drive } else { 0.0 })
            .max(if attraction >= 20.0 { drives_boredom } else { 0.0 });
        if desire >= 40.0 {
            wants.push((
                format!("contact:{person}:intimate"),
                format!("You want {person} — the pull is at {:.0} out of 100. You could reach out and see; they are free to say no.", desire),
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

pub fn prepare(config: &Json, request: &mut Json, outstanding: &[Json]) {
    if request.get("behavior_context").is_none() {
        return;
    }
    if get_s(&request["tick"]["next_history"], "activity") == Some("sleeping") {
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
    if let Some(motivations) = request.get("motivations").and_then(|m| m.as_object()) {
        for (key, motive) in motivations {
            if get_s(motive, "status").unwrap_or("active") == "active" {
                if let Some(reason) = get_s(motive, "reason") {
                    wants.push((format!("motivation:{key}"), reason.to_string()));
                }
            }
        }
    }
    if let Some(drives) = context.get("drives") {
        if let Some(curiosity) = get(drives, "curiosity").map(arr).map(|a| a.to_vec()) {
            for item in curiosity {
                if let Some(target) = get_s(&item, "target") {
                    if target.starts_with("book:") {
                        let band = get_s(&item, "band").unwrap_or("");
                        if band == "present" || band == "strong" {
                            if let Some(label) = get_s(&item, "label") {
                                wants.push((target.to_string(), label.to_string()));
                            }
                        }
                    }
                }
            }
        }
    }
    wants.extend(_romantic_wants(request, &context));
    if let Some(boredom) = get(&context, "drives").and_then(|d| get(d, "boredom")) {
        let band = get_s(boredom, "band").unwrap_or("");
        if band == "present" || band == "strong" {
            let level = get_f(boredom, "level").unwrap_or(0.0);
            wants.push((
                "drive:boredom".to_string(),
                format!("Ease the restlessness at {:.0} out of 100 — read, write, draw, play, or explore", level),
            ));
        }
    }
    if wants.is_empty() {
        return;
    }

    let event = request["event"].clone();
    let world = request.get("world").cloned().unwrap_or(Json::Object(Map::new()));
    let world_obs: Vec<String> = arr(get(&world, "observations").unwrap_or(&Json::Null))
        .iter()
        .filter_map(|v| s(v).map(|x| x.to_string()))
        .collect();
    let mut cue_text = message_text(&event);
    for obs in &world_obs {
        cue_text.push(' ');
        cue_text.push_str(obs);
    }
    let cues = content_terms(&cue_text);
    let focus = get(request, "attention")
        .and_then(|a| get(a, "current"))
        .and_then(|c| get_s(c, "id"))
        .map(|s| s.to_string());
    let available: HashSet<String> = arr(get(&context, "possibilities").unwrap_or(&Json::Null))
        .iter()
        .filter(|item| get_b(item, "available").unwrap_or(false))
        .filter_map(|item| get_s(item, "id").map(|s| s.to_string()))
        .collect();
    let contacts_list: Vec<String> = arr(get(&context, "contacts").unwrap_or(&Json::Null))
        .iter()
        .filter(|item| get_b(item, "available").unwrap_or(false))
        .filter_map(|item| get_s(item, "id").map(|s| s.to_string()))
        .collect();
    let busy: HashSet<String> = outstanding
        .iter()
        .filter_map(|item| get_s(item, "tool").map(|s| s.to_string()))
        .collect();
    let books: Vec<(String, Json)> = arr(get(request, "reading_shelf").and_then(|r| get(r, "books")).unwrap_or(&Json::Null))
        .iter()
        .filter(|b| !get_b(b, "finished").unwrap_or(false))
        .filter_map(|b| get_s(b, "id").map(|id| (format!("book:{id}"), b.clone())))
        .collect();

    let mut options: Vec<(i64, Json)> = Vec::new();
    for (want, label) in &wants {
        let terms = content_terms(label);
        let relevance = 4 * if focus.as_deref() == Some(want) { 1 } else { 0 }
            + terms.intersection(&cues).count() as i64;
        let mut candidates: Vec<(i64, Json)> = Vec::new();
        for tool in arr(get(&world, "tools").unwrap_or(&Json::Null)) {
            let tool_id = get_s(tool, "id").unwrap_or("");
            if busy.contains(tool_id) {
                continue;
            }
            let branch = get_s(tool, "branch").unwrap_or("");
            let desc = get_s(tool, "description").unwrap_or("");
            let description = content_terms(&format!("{branch} {desc}"));
            let overlap = terms.intersection(&description).count() as i64;
            if overlap > 0 {
                candidates.push((3 + overlap, json!({
                    "branch": branch, "tool": tool_id, "step": desc,
                })));
            }
        }
        for (book_key, book) in &books {
            if available.contains("read") && want == book_key {
                let title = get_s(book, "title").unwrap_or("");
                candidates.push((3, json!({
                    "branch": "read", "book": get_s(book, "id").unwrap_or(""), "step": format!("Read from {title}."),
                })));
            }
        }
        for contact in &contacts_list {
            let want_parts: Vec<&str> = want.split(':').collect();
            if want.starts_with("contact:") && want_parts.get(1) == Some(&contact.as_str()) {
                candidates.push((4, json!({
                    "branch": "contact", "recipient": contact,
                    "step": label.chars().take(240).collect::<String>(),
                })));
            } else {
                let contact_term_set: BTreeSet<String> = CONTACT_TERMS.iter().map(|s| s.to_string()).collect();
                if !terms.is_disjoint(&contact_term_set)
                    && cue_occurs(&contact.to_lowercase(), &label.to_lowercase())
                {
                    candidates.push((3, json!({
                        "branch": "contact", "recipient": contact,
                        "step": format!("You could reach out to {contact} through an available channel."),
                    })));
                }
            }
        }
        for (branch, words) in BRANCH_TERMS.iter() {
            if available.contains(*branch) {
                let word_set: BTreeSet<String> = words.iter().map(|s| s.to_string()).collect();
                let overlap = terms.intersection(&word_set).count() as i64;
                if overlap > 0 {
                    candidates.push((1 + overlap, json!({
                        "branch": branch, "step": format!("Take a small step through {branch}."),
                    })));
                }
            }
        }
        if !candidates.is_empty() {
            let (rank, mut option) = candidates.into_iter().max_by_key(|(r, _)| *r).unwrap();
            option.as_object_mut().unwrap().insert("want".to_string(), json!(want));
            option.as_object_mut().unwrap().insert(
                "what_you_want".to_string(),
                json!(label.chars().take(240).collect::<String>()),
            );
            options.push((relevance + rank, option));
        }
    }

    if options.is_empty() {
        return;
    }
    options.sort_by(|a, b| b.0.cmp(&a.0));
    options.truncate(2);
    let at = get_s(request, "at").unwrap_or("").to_string();
    let mut opportunities = Vec::new();
    for (index, (_, option)) in options.iter().enumerate() {
        let topic = _topic(option);
        let dims = dimensions(option);
        let prior = contextual_forecast(config, &topic, &dims);
        let mut opp = option.clone();
        if let Some(p) = prior {
            opp.as_object_mut().unwrap().insert("from_similar_experiences".to_string(), p);
        }
        opp.as_object_mut().unwrap().insert("id".to_string(), json!(format!("opportunity:{}", index + 1)));
        opportunities.push(opp);
    }
    if let Some(ctx) = request.get_mut("behavior_context").and_then(|c| c.as_object_mut()) {
        ctx.insert("opportunities".to_string(), json!(opportunities));
    }
}

fn _topic(option: &Json) -> String {
    let where_ = get_s(option, "recipient")
        .or_else(|| get_s(option, "tool"))
        .or_else(|| get_s(option, "book"))
        .unwrap_or("");
    let want = get_s(option, "want").unwrap_or("");
    let branch = get_s(option, "branch").unwrap_or("");
    topic_key(&format!("initiative:{want}:{branch}:{where_}")).unwrap_or_default()
}

pub fn dimensions(option: &Json) -> Json {
    let mut ctx = Map::new();
    for key in ["want", "tool", "book", "recipient"] {
        if let Some(v) = option.get(key) {
            ctx.insert(key.to_string(), v.clone());
        }
    }
    json!({
        "situation": get_s(option, "branch").unwrap_or(""),
        "context": Json::Object(ctx),
    })
}

pub fn selected(request: &Json, choice: Option<&Json>, decision: &Json) -> Result<Option<Json>> {
    let Some(choice) = choice else { return Ok(None) };
    if !choice.as_object().map(|o| o.contains_key("opportunity") || o.contains_key("expectation")).unwrap_or(false) {
        return Ok(None);
    }
    if get_s(choice, "choice") != Some("select") || get_s(choice, "opportunity").is_none() {
        return Err(LoopError::invalid("Link an expectation to an opportunity you are choosing to pursue"));
    }
    let opp_id = get_s(choice, "opportunity").unwrap();
    let opportunities = arr(get(request, "behavior_context").and_then(|b| get(b, "opportunities")).unwrap_or(&Json::Null));
    let option = opportunities.iter().find(|item| get_s(item, "id") == Some(opp_id)).cloned();
    let Some(option) = option else {
        return Err(LoopError::invalid("Use a prepared opportunity that matches the selected action"));
    };
    let selected_tool = choice.get("tool_call")
        .and_then(|t| t.as_object())
        .and_then(|t| t.get("id"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    if get_s(&option, "branch") != get_s(choice, "branch")
        || get_s(&option, "recipient") != get_s(choice, "recipient")
        || get_s(&option, "tool") != selected_tool.as_deref()
    {
        return Err(LoopError::invalid("Use a prepared opportunity that matches the selected action"));
    }
    if let Some(want) = get_s(&option, "want") {
        if want.ends_with(":intimate") {
            let stimulus = get(&request["event"], "stimulus").cloned().unwrap_or(Json::Object(Map::new()));
            let threat = get_f(&stimulus, "threat_level").unwrap_or(0.0);
            if threat >= 60.0 {
                return Err(LoopError::invalid(
                    "An intimate step cannot be pursued while threat is present; consent under pressure is not consent",
                ));
            }
            let prior = get(request, "behavior_context")
                .and_then(|b| get(b, "previous_judgment"))
                .cloned()
                .unwrap_or(Json::Object(Map::new()));
            if matches!(get_s(&prior, "choice"), Some("refuse") | Some("withdraw")) {
                return Err(LoopError::invalid(
                    "That person already declined or withdrew a similar approach; respect it unless circumstances genuinely change",
                ));
            }
        }
    }
    if let Some(book) = get_s(&option, "book") {
        let activity = decision.get("activity").or_else(|| request.get("activity")).cloned().unwrap_or(Json::Object(Map::new()));
        let data = get(&activity, "data").cloned().unwrap_or(Json::Object(Map::new()));
        if get_s(&data, "book") != Some(book) {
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
        if !prediction.is_object()
            || prediction.as_object().unwrap().keys().any(|k| !["benefit", "cost", "wait_cost"].contains(&k.as_str()))
        {
            return Err(LoopError::invalid("Give expected benefit and cost and optionally the cost of waiting"));
        }
        let expected = scores(prediction).map_err(|e| LoopError::invalid(e.to_string()))?;
        let mut expected = expected;
        if let Some(wait_cost) = prediction.get("wait_cost") {
            let valid = wait_cost.as_i64().map(|v| (0..=100).contains(&v)).unwrap_or(false);
            if !valid {
                return Err(LoopError::invalid("Expected cost of waiting must be an integer from 0 to 100"));
            }
            expected.insert("wait_cost".to_string(), wait_cost.clone());
        }
        record.insert("expected".to_string(), Json::Object(expected));
    }
    Ok(Some(Json::Object(record)))
}

pub fn result(db: &Connection, event: &Json, activity: Option<&Json>) -> Result<(Option<Json>, bool)> {
    let world = get(event, "world_result").cloned().unwrap_or(Json::Object(Map::new()));
    if let Some(initiative) = get(&world, "initiative") {
        let status = get_s(&world, "status").unwrap_or("");
        let what_happened = get(&world, "result").cloned().unwrap_or(json!(status));
        let mut rec = initiative.clone();
        rec.as_object_mut().unwrap().insert("what_happened".to_string(), what_happened);
        return Ok((Some(rec), READY_RESULTS.contains(status)));
    }
    if let Some(delivery_id) = get_s(event, "related_delivery_id") {
        let row: Option<String> = db.query_row(
            "SELECT json_extract(e.request, '$.behavior_resolution.initiative') \
             FROM behavior_delivery AS d JOIN events AS e ON d.event_id=e.id WHERE d.id=?",
            params![delivery_id],
            |r| r.get(0),
        ).optional()?;
        if let Some(json_str) = row {
            if !json_str.is_empty() {
                let parsed: Json = serde_json::from_str(&json_str)?;
                let response = get_s(event, "interpersonal_response").unwrap_or("");
                let what_happened = match response {
                    "accepted" => "They accepted.",
                    "declined" => "They declined.",
                    "deferred" => "They put it off.",
                    "withdrawn" => "The request was withdrawn.",
                    _ => "A reply arrived.",
                };
                let mut rec = parsed;
                rec.as_object_mut().unwrap().insert("what_happened".to_string(), json!(what_happened));
                return Ok((Some(rec), true));
            }
        }
    }
    if let Some(due_id) = get_s(event, "activity_due") {
        if let Some(act) = activity {
            if get_s(act, "id") == Some(due_id) {
                let start_event = get_s(act, "start_event_id").unwrap_or("");
                let row: Option<String> = db.query_row(
                    "SELECT json_extract(request, '$.behavior_resolution.initiative') FROM events WHERE id=?",
                    params![start_event],
                    |r| r.get(0),
                ).optional()?;
                if let Some(json_str) = row {
                    if !json_str.is_empty() {
                        let parsed: Json = serde_json::from_str(&json_str)?;
                        let mut rec = parsed;
                        rec.as_object_mut().unwrap()
                            .insert("what_happened".to_string(), json!("The planned time for the activity has ended."));
                        return Ok((Some(rec), false));
                    }
                }
            }
        }
    }
    Ok((None, false))
}

pub fn assessment_topic(option: &Json) -> String {
    _topic(option)
}
