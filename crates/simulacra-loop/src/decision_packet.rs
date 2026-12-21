//! Split model-only reasoning before decoding a decision. Never parse a
//! JSON example inside a private block as the decision itself.
use lazy_static::lazy_static;
use regex::Regex;

lazy_static! {
    static ref TAG: Regex = Regex::new(r"(?i-u)\[/?think\]|</?think>").unwrap();
}

#[derive(Debug)]
pub struct Packet {
    pub body: String,
    pub think: Option<String>,
    pub misplaced: bool,
}

pub fn split_packet(raw: &str) -> Result<Packet, &'static str> {
    let raw = raw.trim();
    let mut body = String::with_capacity(raw.len());
    let mut notes = Vec::new();
    let mut tags = TAG.find_iter(raw);
    let mut cursor = 0;
    let mut misplaced = false;
    let mut quoted = false;
    let mut escaped = false;
    while let Some(open) = tags.next() {
        if open.as_str().contains('/') {
            return Err("Unexpected closing [THINK] tag");
        }
        let close = tags.next().ok_or(if open.start() == 0 {
            "Unclosed [THINK] block"
        } else {
            "Unclosed [THINK] block (expected only at the start of the turn)"
        })?;
        if !close.as_str().contains('/') || close.as_str().as_bytes()[0] != open.as_str().as_bytes()[0] {
            return Err("Nested or mismatched [THINK] tags");
        }
        misplaced |= open.start() != 0;
        notes.push(raw[open.end()..close.start()].trim());
        let part = &raw[cursor..open.start()];
        body.push_str(part);
        // Outside strings a removed block must not fuse two numbers or tokens.
        for c in part.chars() {
            if escaped {
                escaped = false;
            } else if c == '"' {
                quoted = !quoted;
            } else if quoted && c == '\\' {
                escaped = true;
            }
        }
        if escaped {
            return Err("[THINK] interrupts a JSON escape");
        }
        if !quoted {
            body.push(' ');
        }
        cursor = close.end();
    }
    body.push_str(&raw[cursor..]);
    Ok(Packet {
        body: body.trim().to_owned(),
        think: (!notes.is_empty()).then(|| notes.join("\n")),
        misplaced,
    })
}
