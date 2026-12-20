//! SimulacraRust CLI — wires together the full Rust port of Simulacra/Golem
//! with the Icarus SLM host and MFP (Model Function Protocol) tool hooks.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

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
    /// Initialize a new character database from a card YAML
    Init {
        #[arg(long)]
        card: PathBuf,
        #[arg(long)]
        log: Option<PathBuf>,
        #[arg(long)]
        slug: Option<String>,
        #[arg(long, default_value = "900")]
        idle_seconds: u64,
    },
    /// Show pending events
    Pending,
    /// Show runtime status
    Status,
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
    let cli = Cli::parse();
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
        Commands::Init { card, log, slug, idle_seconds } => {
            let dir = cli.characters_dir.clone().unwrap_or_else(|| PathBuf::from("."));
            let cid = cli.character_id.clone().unwrap_or_else(|| "default".to_string());
            let result = simulacra_loop::wake::provision::initialize_profile(
                &dir, &cid, Some(&card), log.as_deref(), slug.as_deref(), idle_seconds, None, None, None,
            );
            match result {
                Ok(v) => println!("{}", serde_json::to_string_pretty(&v)?),
                Err(e) => { eprintln!("Init failed: {e}"); return Ok(ExitCode::from(1)); }
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Pending | Commands::Status => {
            let db = resolve_db(&cli)?;
            let cmd = if matches!(cli.command, Commands::Pending) { "pending" } else { "status" };
            let args = simulacra_loop::wake::cli::CliArgs {
                command: cmd.to_string(),
                ..Default::default()
            };
            let result = simulacra_loop::wake::cli::execute(&db, &args)?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            Ok(ExitCode::SUCCESS)
        }
        Commands::ValidateDecision { event_id, decision } => {
            let raw = std::fs::read_to_string(&decision)?;
            let opts = icarus_host::decision::ParseDecisionOptions::new();
            let (decision_val, think, issues) = icarus_host::decision::parse_decision(&raw, &event_id, &opts);
            let report = serde_json::json!({
                "valid": issues.is_empty(),
                "decision": decision_val,
                "think": think,
                "issues": issues,
            });
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(if issues.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        Commands::ValidateSomatic { file } => {
            let raw = std::fs::read_to_string(&file)?;
            let value: Value = serde_json::from_str(&raw)?;
            let issues = simulacra_core::somatic::somatic_map_lenient(&value, &[], &mut Vec::new());
            let _ = issues;
            // Use the strict validator for a simple valid/invalid report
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

fn resolve_db(cli: &Cli) -> anyhow::Result<PathBuf> {
    if let Some(db) = &cli.db {
        return Ok(db.clone());
    }
    if let (Some(dir), Some(cid)) = (&cli.characters_dir, &cli.character_id) {
        return Ok(dir.join(cid).join("runtime.sqlite3"));
    }
    anyhow::bail!("Provide --db <path> or --characters-dir <dir> --character-id <id>")
}
