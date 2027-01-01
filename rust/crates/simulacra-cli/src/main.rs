//! SimulacraRust CLI — wires together the full Rust port of Simulacra/Golem
//! (host-agnostic) with MFP (Model Function Protocol) tool hooks.
//!
//! Every golem loop command (`init`, `prepare`, `resolve`, `status`,
//! `wake-status`, `context-notes`, ...) is delegated verbatim to
//! [`simulacra_loop::wake::cli::main`], which owns argv parsing for them.
//! Only the host-side helper commands (decision/somatic validators, mfp)
//! are parsed locally with clap.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Flags that consume a value in the delegated golem CLI; used only to locate
/// the first positional token (the command) in raw argv.
const VALUE_FLAGS: &[&str] = &[
    "--db",
    "--characters-dir",
    "--character-id",
    "--context-file",
    "--card",
    "--from-db",
    "--slug",
    "--log",
    "--import-history",
    "--history-at",
    "--idle-seconds",
    "--event",
    "--decision",
    "--limit",
    "--at",
];

/// Commands handled locally by this binary rather than by the golem loop CLI.
const LOCAL_COMMANDS: &[&str] = &["validate-decision", "validate-somatic", "mfp-tools", "mfp-call"];

#[derive(Parser)]
#[command(name = "simulacra-cli", about = "SimulacraRust — persistent virtual people runtime (Rust port)")]
struct Cli {
    #[arg(long, global = true)]
    db: Option<PathBuf>,
    #[arg(long, global = true)]
    characters_dir: Option<PathBuf>,
    #[arg(long, global = true)]
    character_id: Option<String>,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Validate a decision JSON against the Golem contract
    ValidateDecision {
        #[arg(long)]
        event_id: String,
        decision: PathBuf,
    },
    /// Validate a somatic map JSON
    ValidateSomatic {
        file: PathBuf,
    },
    /// List registered MFP tools and their schemas
    MfpTools,
    /// Dispatch an MFP tool call (JSON request on stdin or --request file)
    MfpCall {
        #[arg(long)]
        request: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if first_positional(&raw).is_some_and(|c| LOCAL_COMMANDS.contains(&c.as_str())) {
        return run_local(raw);
    }
    // Delegate the full golem loop CLI (init, prepare, resolve, status,
    // wake-status, context-notes, ...) to the library entry point verbatim.
    ExitCode::from(simulacra_loop::wake::cli::main(&raw) as u8)
}

/// First bare (non-flag) argument, skipping values of known value-taking flags.
fn first_positional(args: &[String]) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            return args.get(i + 1).cloned();
        }
        if a.starts_with("--") {
            let has_value = a.contains('=');
            let name = &a[..a.find('=').unwrap_or(a.len())];
            i += if has_value || !VALUE_FLAGS.contains(&name) { 1 } else { 2 };
            continue;
        }
        return Some(a.to_string());
    }
    None
}

fn run_local(raw: Vec<String>) -> ExitCode {
    let argv = std::iter::once("simulacra-cli".to_string()).chain(raw);
    let cli = match Cli::try_parse_from(argv) {
        Ok(c) => c,
        Err(e) => {
            let _ = e.print();
            return ExitCode::from(if e.use_stderr() { 2 } else { 0 });
        }
    };
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::from(1)
        }
    }
}

fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    use serde_json::Value;

    match cli.command {
        Commands::ValidateDecision { event_id, decision } => {
            let raw = std::fs::read_to_string(&decision)?;
            // Host-agnostic validation: shared packet parsing plus the core
            // resolve() contract. The event id must match, and private
            // reasoning (think blocks) is never printed, even here.
            let mut issues: Vec<String> = Vec::new();
            let decision_val = match simulacra_loop::decision_packet::parse_decision_packet(&raw) {
                Ok(parsed) => {
                    if parsed.decision.get("id").and_then(Value::as_str) != Some(event_id.as_str()) {
                        issues.push(format!("Decision id must match the pending event id {event_id}"));
                    }
                    issues.extend(
                        simulacra_core::validate_decision(&parsed.decision, &simulacra_core::DecisionContext::new())
                            .into_iter(),
                    );
                    issues.extend(parsed.repairs.iter().map(|r| r.to_string()));
                    parsed.decision
                }
                Err(e) => {
                    issues.push(e.to_string());
                    Value::Null
                }
            };
            let report = serde_json::json!({
                "valid": issues.is_empty(),
                "decision": decision_val,
                "issues": issues,
            });
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(if issues.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        Commands::ValidateSomatic { file } => {
            let raw = std::fs::read_to_string(&file)?;
            let value: Value = serde_json::from_str(&raw)?;
            let result = simulacra_core::somatic::somatic_map(&value, &[]);
            let report = match result {
                Ok(_) => serde_json::json!({ "valid": true, "issues": [] }),
                Err(e) => serde_json::json!({ "valid": false, "issues": [e] }),
            };
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(if report["valid"].as_bool().unwrap_or(false) { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        Commands::MfpTools => {
            let dispatcher = mfp::dispatcher::mock_dispatcher()?;
            let specs = dispatcher.registry().specs();
            println!("{}", serde_json::to_string_pretty(&specs)?);
            Ok(ExitCode::SUCCESS)
        }
        Commands::MfpCall { request } => {
            let raw = match request {
                Some(path) => std::fs::read_to_string(&path)?,
                None => {
                    let mut buf = String::new();
                    use std::io::Read;
                    std::io::stdin().read_to_string(&mut buf)?;
                    buf
                }
            };
            let dispatcher = mfp::dispatcher::mock_dispatcher()?;
            let rt = tokio::runtime::Runtime::new()?;
            let resp_json = rt.block_on(dispatcher.dispatch_json(&raw))?;
            println!("{resp_json}");
            let resp: mfp::protocol::MfpResponse = serde_json::from_str(&resp_json)?;
            Ok(if resp.ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
    }
}
