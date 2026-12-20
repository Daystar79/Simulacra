//! Reading shelf: real book text delivered into turns during a reading
//! activity (port of `golem_loop_modules/reading.py`).

use crate::{get_s, Json, LoopError, Result};
use chrono::{DateTime, Utc};
use lazy_static::lazy_static;
use regex::Regex;
use rusqlite::{params, Connection};
use serde_json::{json, Map};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

pub const DEFAULT_CHUNK_WORDS: usize = 900;
pub const MIN_CHUNK_WORDS: usize = 100;
pub const MAX_CHUNK_WORDS: usize = 5000;

pub const SHELF_GUIDANCE: &str = "These books are really available to read. To read one, start (or continue) a duration activity with kind 'reading' and data.book set to the book's id. While that activity runs, each turn includes the next passage of the actual text as 'reading'. Your place is kept for you and advances only when a turn carrying a passage is resolved. Ground learning and memories about a book in passages you were actually given.";

fn key(value: &str) -> String {
    lazy_static! {
        static ref RE: Regex = Regex::new(r"[^a-z0-9]+").unwrap();
    }
    RE.replace_all(&value.to_lowercase(), " ").trim().to_string()
}

lazy_static! {
    static ref CHUNK_CACHE: Mutex<HashMap<(String, u64, u64, usize), (Vec<String>, usize)>> = Mutex::new(HashMap::new());
}

/// Split a book into word-bounded chunks (cached by path/mtime/size/words).
/// A missing or unreadable file and a non-UTF-8 file are hard errors — never
/// silently treated as an empty book.
fn book_chunks(path: &str, mtime_ns: u64, size: u64, chunk_words: usize) -> Result<(Vec<String>, usize)> {
    let cache_key = (path.to_string(), mtime_ns, size, chunk_words);
    if let Some(hit) = CHUNK_CACHE.lock().unwrap().get(&cache_key) {
        return Ok(hit.clone());
    }
    let bytes = std::fs::read(path).map_err(|e| LoopError::invalid(format!("reading book file unreadable at {path}: {e}")))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| LoopError::invalid(format!("reading book file is not valid UTF-8: {path}")))?;
    lazy_static! {
        static ref TOKEN: Regex = Regex::new(r"\S+").unwrap();
    }
    let tokens: Vec<(usize, usize)> = TOKEN.find_iter(&text).map(|m| (m.start(), m.end())).collect();
    if tokens.is_empty() {
        // Present and readable but empty: an explicit zero-chunk book, not an error.
        return Ok((vec![], 0));
    }
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < tokens.len() {
        let end = (start + chunk_words).min(tokens.len());
        chunks.push(text[tokens[start].0..tokens[end - 1].1].to_string());
        start = end;
    }
    let words = tokens.len();
    CHUNK_CACHE.lock().unwrap().insert(cache_key, (chunks.clone(), words));
    Ok((chunks, words))
}

fn chunk_words(book: &Json) -> usize {
    book.get("chunk_words").and_then(|v| v.as_u64()).unwrap_or(DEFAULT_CHUNK_WORDS as u64) as usize
}

fn chunks_for_book(book: &Json) -> Result<(Vec<String>, usize)> {
    let path = get_s(book, "path").unwrap_or("");
    let label = {
        let id = get_s(book, "id").unwrap_or("");
        let title = get_s(book, "title").unwrap_or("");
        if title.is_empty() { id.to_string() } else { format!("{title} ({id})") }
    };
    let meta = std::fs::metadata(path)
        .map_err(|e| LoopError::invalid(format!("reading book '{label}' missing at {path}: {e}")))?;
    let (mtime_ns, size) = (
        meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64).unwrap_or(0),
        meta.len(),
    );
    book_chunks(path, mtime_ns, size, chunk_words(book))
}

/// Register (or replace) the reading shelf for this profile.
pub fn configure(db: &Connection, config: &mut Json, settings: &Json, _now: DateTime<Utc>) -> Result<Json> {
    if config.get("character_id").is_none() {
        return Err(LoopError::invalid("Reading configuration requires a stable character ID"));
    }
    let settings_obj = settings.as_object().cloned().unwrap_or_default();
    if settings_obj.keys().any(|k| k != "books") {
        return Err(LoopError::invalid("Unknown reading configuration field"));
    }
    let books = settings.get("books").and_then(|b| b.as_array()).cloned().unwrap_or_default();
    if books.is_empty() {
        return Err(LoopError::invalid("Reading configuration requires a nonempty books list"));
    }
    let mut shelf = Map::new();
    for entry in &books {
        let Some(entry_obj) = entry.as_object() else {
            return Err(LoopError::invalid("Each book requires id, title and path, and may set chunk_words"));
        };
        if entry_obj.keys().any(|k| !["id", "title", "path", "chunk_words"].contains(&k.as_str())) {
            return Err(LoopError::invalid("Each book requires id, title and path, and may set chunk_words"));
        }
        let book_id = get_s(entry, "id").unwrap_or("");
        let title = get_s(entry, "title").unwrap_or("");
        let path = get_s(entry, "path").unwrap_or("");
        if key(book_id).is_empty() {
            return Err(LoopError::invalid("Book id must be nonempty text"));
        }
        if shelf.contains_key(book_id) {
            return Err(LoopError::invalid(format!("Duplicate book id: {book_id}")));
        }
        if title.trim().is_empty() {
            return Err(LoopError::invalid("Book title must be nonempty text"));
        }
        if !Path::new(path).is_file() {
            return Err(LoopError::invalid(format!("Book path is not a readable file: {path}")));
        }
        let words = match entry.get("chunk_words") {
            Some(v) => match v.as_u64().map(|n| n as usize) {
                Some(n) if (MIN_CHUNK_WORDS..=MAX_CHUNK_WORDS).contains(&n) => n,
                _ => return Err(LoopError::invalid(format!("chunk_words must be from {MIN_CHUNK_WORDS} to {MAX_CHUNK_WORDS}"))),
            },
            None => DEFAULT_CHUNK_WORDS,
        };
        shelf.insert(
            book_id.to_string(),
            json!({"id": book_id, "title": title.trim(), "path": path, "chunk_words": words}),
        );
    }
    let previous: Vec<String> = config
        .pointer("/reading/progress")
        .and_then(|p| p.as_object())
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    let mut progress = Map::new();
    for book_id in shelf.keys() {
        if previous.contains(book_id) {
            if let Some(p) = config.pointer(&format!("/reading/progress/{book_id}")) {
                progress.insert(book_id.clone(), p.clone());
            }
        }
    }
    config.as_object_mut().unwrap().insert(
        "reading".to_string(),
        json!({"books": Json::Object(shelf), "progress": Json::Object(progress)}),
    );
    db.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&*config)?])?;
    Ok(json!({"status": "configured", "shelf": shelf_payload(config)}))
}

/// The shelf as the decider sees it: books, progress, and how reading works.
pub fn shelf_payload(config: &Json) -> Option<Json> {
    let reading = config.get("reading")?;
    let books = reading.get("books")?.as_object()?;
    if books.is_empty() {
        return None;
    }
    let progress = reading.get("progress").and_then(|p| p.as_object()).cloned().unwrap_or_default();
    let mut listing = Vec::new();
    for book in books.values() {
        let book_id = get_s(book, "id").unwrap_or("");
        let state = progress.get(book_id).cloned().unwrap_or(Json::Object(Map::new()));
        let next_chunk = state.get("next_chunk").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        match chunks_for_book(book) {
            Ok((chunks, words)) => listing.push(json!({
                "id": book_id,
                "title": get_s(book, "title").unwrap_or(""),
                "words_total": words,
                "chunks_total": chunks.len(),
                "next_chunk": next_chunk,
            "finished": state.get("finished").and_then(|v| v.as_bool()).unwrap_or(false) || next_chunk >= chunks.len(),
            })),
            Err(e) => listing.push(json!({
                "id": book_id,
                "title": get_s(book, "title").unwrap_or(""),
                "unavailable": e.to_string(),
            })),
        }
    }
    Some(json!({"books": listing, "guidance": SHELF_GUIDANCE}))
}

/// Resolve the shelf book a running activity is reading, if any.
pub fn book_for_activity(config: &Json, activity: Option<&Json>) -> Option<Json> {
    let activity = activity?;
    if !activity.is_object() {
        return None;
    }
    let books = config.get("reading")?.get("books")?.as_object()?;
    if books.is_empty() {
        return None;
    }
    let data = activity.get("data").cloned().unwrap_or(Json::Object(Map::new()));
    let named = get_s(&data, "book").unwrap_or("");
    if !named.trim().is_empty() {
        let wanted = key(named);
        for book in books.values() {
            if wanted == key(get_s(book, "id").unwrap_or("")) || wanted == key(get_s(book, "title").unwrap_or("")) {
                return Some(book.clone());
            }
        }
        return None;
    }
    if key(get_s(activity, "kind").unwrap_or("")) != "reading" {
        return None;
    }
    let haystack = key(&format!(
        "{} {}",
        get_s(&data, "topic").unwrap_or(""),
        get_s(&data, "action").unwrap_or("")
    ));
    if haystack.is_empty() {
        return None;
    }
    for book in books.values() {
        if haystack.contains(&key(get_s(book, "title").unwrap_or(""))) || haystack.contains(&key(get_s(book, "id").unwrap_or(""))) {
            return Some(book.clone());
        }
    }
    None
}

/// The next passage for a live reading activity, or None. A book that is
/// missing or not UTF-8 is an error (the bookmark must not advance on it);
/// a present-but-empty book reports `finished: true` with zero chunks.
pub fn chunk_for(config: &Json, activity: Option<&Json>, sleeping: bool) -> Result<Option<Json>> {
    if sleeping {
        return Ok(None);
    }
    let Some(book) = book_for_activity(config, activity) else { return Ok(None) };
    let (chunks, words) = chunks_for_book(&book)?;
    let book_id = get_s(&book, "id").unwrap_or("");
    let state = config.pointer(&format!("/reading/progress/{book_id}")).cloned().unwrap_or(Json::Object(Map::new()));
    let next_chunk = state.get("next_chunk").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    if next_chunk >= chunks.len() {
        return Ok(Some(json!({
            "book": book_id, "title": get_s(&book, "title").unwrap_or(""),
            "finished": true, "chunks_total": chunks.len(), "words_total": words,
        })));
    }
    Ok(Some(json!({
        "book": book_id, "title": get_s(&book, "title").unwrap_or(""),
        "chunk_index": next_chunk, "chunks_total": chunks.len(), "words_total": words,
        "position": format!("passage {} of {}", next_chunk + 1, chunks.len()),
        "text": chunks[next_chunk],
    })))
}

/// Move the bookmark past a passage whose turn has resolved.
pub fn advance_progress(conn: &Connection, config: &mut Json, request: &Json, now: DateTime<Utc>) -> Result<bool> {
    let Some(carried) = request.get("reading") else { return Ok(false) };
    if !carried.is_object() || carried.get("chunk_index").is_none() {
        return Ok(false);
    }
    let reading = config.get("reading").cloned().unwrap_or(Json::Object(Map::new()));
    let books = reading.get("books").and_then(|b| b.as_object()).cloned().unwrap_or_default();
    let book_id = get_s(carried, "book").unwrap_or("");
    let Some(_book) = books.get(book_id) else { return Ok(false) };
    let mut progress = reading.get("progress").and_then(|p| p.as_object()).cloned().unwrap_or_default();
    let mut state = progress.get(book_id).and_then(|s| s.as_object()).cloned().unwrap_or_default();
    let carried_index = carried.get("chunk_index").and_then(|v| v.as_u64()).unwrap_or(0);
    let next_chunk = state.get("next_chunk").and_then(|v| v.as_u64()).unwrap_or(0).max(carried_index + 1);
    state.insert("next_chunk".to_string(), json!(next_chunk));
    let chunks_total = carried.get("chunks_total").and_then(|v| v.as_u64()).unwrap_or(next_chunk);
    state.insert("finished".to_string(), json!(next_chunk >= chunks_total));
    state.insert("updated_at".to_string(), json!(crate::py_isoformat(now)));
    progress.insert(book_id.to_string(), Json::Object(state));
    let cfg = config.as_object_mut().unwrap();
    let reading_obj = cfg.entry("reading".to_string()).or_insert(Json::Object(Map::new()));
    reading_obj.as_object_mut().unwrap().insert("progress".to_string(), Json::Object(progress));
    conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&*config)?])?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_book() -> (PathBuf, Json) {
        let dir = std::env::temp_dir().join(format!("simulacra-reading-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("book.txt");
        let text = (0..500).map(|i| format!("word{i}")).collect::<Vec<_>>().join(" ");
        std::fs::write(&path, text).unwrap();
        (dir, json!({"id": "b1", "title": "Test Book", "path": path.to_string_lossy(), "chunk_words": 100}))
    }

    use std::path::PathBuf;

    #[test]
    fn chunks_split_on_word_boundaries() {
        let (dir, book) = test_book();
        let (chunks, words) = chunks_for_book(&book).unwrap();
        assert_eq!(words, 500);
        assert_eq!(chunks.len(), 5);
        assert!(chunks[0].starts_with("word0"));
        assert!(chunks[4].ends_with("word499"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn book_resolution_and_chunk_flow() {
        let (dir, book) = test_book();
        let mut config = json!({"reading": {"books": {"b1": book}, "progress": {}}});
        // by data.book name match
        let activity = json!({"kind": "reading", "data": {"book": "test book"}});
        assert!(book_for_activity(&config, Some(&activity)).is_some());
        // by topic haystack
        let activity2 = json!({"kind": "reading", "data": {"topic": "reading Test Book tonight"}});
        assert!(book_for_activity(&config, Some(&activity2)).is_some());
        // not a reading activity
        assert!(book_for_activity(&config, Some(&json!({"kind": "sleep", "data": {}}))).is_none());
        // chunk_for gives passage 1
        let chunk = chunk_for(&config, Some(&activity), false).unwrap().unwrap();
        assert_eq!(chunk["chunk_index"], json!(0));
        assert_eq!(chunk["position"], json!("passage 1 of 5"));
        // sleeping suppresses
        assert!(chunk_for(&config, Some(&activity), true).unwrap().is_none());
        std::fs::remove_dir_all(&dir).ok();
        let _ = &mut config;
    }

    #[test]
    fn configure_validates_books() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute("CREATE TABLE runtime (id INTEGER PRIMARY KEY, data TEXT NOT NULL)", []).unwrap();
        let mut config = json!({"character_id": "ava"});
        assert!(configure(&conn, &mut config, &json!({"books": []}), Utc::now()).is_err());
        assert!(configure(&conn, &mut config, &json!({"books": [{"id": "x"}]}), Utc::now()).is_err());
        assert!(configure(&conn, &mut config, &json!({"bogus": 1}), Utc::now()).is_err());
        let mut no_id = json!({});
        assert!(configure(&conn, &mut no_id, &json!({"books": [{"id": "x", "title": "t", "path": "/nonexistent"}]}), Utc::now()).is_err());
    }

    #[test]
    fn missing_non_utf8_and_empty_books_behave_distinctly() {
        let dir = std::env::temp_dir().join(format!("simulacra-reading-c4-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let activity = json!({"kind": "reading", "data": {"book": "b1"}});

        // missing file: hard error naming the book and path
        let missing = json!({"id": "b1", "title": "Ghost Book", "path": dir.join("nope.txt").to_string_lossy()});
        let config = json!({"reading": {"books": {"b1": missing}, "progress": {}}});
        let err = chunk_for(&config, Some(&activity), false).unwrap_err().to_string();
        assert!(err.contains("Ghost Book (b1)"), "err: {err}");
        assert!(err.contains("nope.txt"), "err: {err}");

        // non-UTF-8 file: hard error, distinct from missing
        let bin_path = dir.join("bin.txt");
        std::fs::write(&bin_path, [0xffu8, 0xfe, 0x00, 0x41]).unwrap();
        let bin_book = json!({"id": "b1", "title": "Binary Book", "path": bin_path.to_string_lossy()});
        let config = json!({"reading": {"books": {"b1": bin_book}, "progress": {}}});
        let err = chunk_for(&config, Some(&activity), false).unwrap_err().to_string();
        assert!(err.contains("not valid UTF-8"), "err: {err}");

        // present but empty: explicit zero-chunk finished, not an error
        let empty_path = dir.join("empty.txt");
        std::fs::write(&empty_path, "").unwrap();
        let empty_book = json!({"id": "b1", "title": "Empty Book", "path": empty_path.to_string_lossy()});
        let config = json!({"reading": {"books": {"b1": empty_book}, "progress": {}}});
        let chunk = chunk_for(&config, Some(&activity), false).unwrap().unwrap();
        assert_eq!(chunk["finished"], json!(true));
        assert_eq!(chunk["chunks_total"], json!(0));
        assert_eq!(chunk["words_total"], json!(0));
        assert!(chunk.get("text").is_none());

        std::fs::remove_dir_all(&dir).ok();
    }
}
