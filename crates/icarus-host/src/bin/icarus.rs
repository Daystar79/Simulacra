//! `icarus` — SLM host binary for the Simulacra loop (B3: health + single wake).
//!
//! The scheduled daemon is the named follow-up; this lands the bridge.

use icarus_host::loop_host::LoopHost;
use icarus_host::IcarusConfig;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::ExitCode;

fn usage() -> String {
    "usage: icarus <command> [args]\n\
     \n\
     commands:\n\
     \x20 health                          probe the configured SLM endpoint\n\
     \x20 wake --characters-dir DIR --character-id ID [--event FILE | --text TEXT]\n\
     \x20     run one wake_character heartbeat against the character runtime\n\
     \n\
     configuration comes from ICARUS_* environment variables (see IcarusConfig::from_env)"
        .to_string()
}

fn parse_args(args: &[String]) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if let Some(name) = a.strip_prefix("--") {
            if i + 1 >= args.len() {
                return Err(format!("flag --{name} requires a value"));
            }
            out.push((name.to_string(), args[i + 1].clone()));
            i += 2;
        } else {
            return Err(format!("unexpected argument {a:?}"));
        }
    }
    Ok(out)
}

fn get_flag<'a>(args: &'a [(String, String)], name: &str) -> Option<&'a str> {
    args.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = argv.first() else {
        eprint!("{}", usage());
        return ExitCode::from(2);
    };
    let rest = &argv[1..];
    let config = IcarusConfig::from_env();

    match cmd.as_str() {
        "health" => {
            let host = match LoopHost::new(config, None, None) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            };
            let healthy = host.health(Some(5.0));
            println!(
                "{}",
                json!({"healthy": healthy, "base_url": host.config().slm_base_url, "model": host.config().slm_model})
            );
            if healthy { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        "wake" => {
            let args = match parse_args(rest) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("{e}\n{}", usage());
                    return ExitCode::from(2);
                }
            };
            let (Some(dir), Some(cid)) = (get_flag(&args, "characters-dir"), get_flag(&args, "character-id")) else {
                eprintln!("wake requires --characters-dir and --character-id\n{}", usage());
                return ExitCode::from(2);
            };
            let event: Option<Value> = if let Some(path) = get_flag(&args, "event") {
                let text = match std::fs::read_to_string(path) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("cannot read event file {path}: {e}");
                        return ExitCode::FAILURE;
                    }
                };
                match serde_json::from_str(&text) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        eprintln!("event file {path} is not valid JSON: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            } else if let Some(text) = get_flag(&args, "text") {
                Some(json!({"id": format!("chat:{}", chrono::Utc::now().timestamp()), "kind": "incoming", "stimulus": {"text": text}}))
            } else {
                None
            };
            let db = match simulacra_loop::db::character_database(&PathBuf::from(dir), cid) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            };
            let host = match LoopHost::new(config, Some(cid.to_string()), None) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            };
            match host.wake(&db, event) {
                Ok(result) => {
                    let stats = host.stats_json();
                    let out = json!({"result": result, "stats": stats});
                    println!("{}", serde_json::to_string_pretty(&out).unwrap());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("[{}] wake failed: {e}", chrono::Utc::now().to_rfc3339());
                    ExitCode::FAILURE
                }
            }
        }
        other => {
            eprintln!("unknown command {other:?}\n{}", usage());
            ExitCode::from(2)
        }
    }
}
