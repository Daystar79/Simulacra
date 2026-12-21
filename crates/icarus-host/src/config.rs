//! Configuration for the Icarus SLM + Simulacra persistent host.
//!
//! Port of `icarus/config.py`.

use std::env;
use std::path::PathBuf;

/// Default Simulacra checkout location: `$SIMULACRA_PATH` if set, otherwise
/// `<repo root>/Simulacra` relative to this crate's manifest
/// (`crates/icarus-host` -> workspace root -> `Simulacra`).
pub fn default_simulacra_path() -> PathBuf {
    if let Ok(env_path) = env::var("SIMULACRA_PATH") {
        if !env_path.is_empty() {
            return PathBuf::from(env_path).expanduser().resolve();
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../Simulacra")
        .resolve()
}

fn env_str(key: &str, default: &str) -> String {
    env::var(key).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_string())
}

fn env_bool_on(key: &str) -> bool {
    env::var(key).map(|v| v == "1").unwrap_or(false)
}

fn env_bool_default_true(key: &str) -> bool {
    env::var(key).map(|v| v != "0").unwrap_or(true)
}

fn env_float(key: &str, default: f64) -> f64 {
    env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn env_int(key: &str, default: i64) -> i64 {
    env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Runtime configuration for the Icarus host. All fields read their defaults
/// from `ICARUS_*` / `SIMULACRA_PATH` environment variables, mirroring
/// `icarus/config.py`.
#[derive(Debug, Clone)]
pub struct IcarusConfig {
    pub simulacra_path: PathBuf,
    pub slm_base_url: String,
    pub slm_model: String,
    pub slm_api_key: String,
    pub temperature: f64,
    pub frequency_penalty: f64,
    pub presence_penalty: f64,
    pub dry_multiplier: f64,
    pub dry_allowed_length: i64,
    pub max_tokens: i64,
    pub timeout_seconds: f64,
    pub compact_request: bool,
    pub split_cache: bool,
    pub use_grammar: bool,
    pub check_repetition: bool,
    pub grammar_path: PathBuf,
    pub max_retries: i64,
    /// B9b: compaction trigger in bytes — where quality bends, not where the
    /// 64K ceiling ends.
    pub stream_compaction_trigger_bytes: usize,
}

impl Default for IcarusConfig {
    fn default() -> Self {
        Self::from_env()
    }
}

impl IcarusConfig {
    /// Builds a config from environment variables with the same defaults as
    /// the Python `IcarusConfig` dataclass.
    pub fn from_env() -> Self {
        // B1: only the explicitly configured key is used. An ambient provider
        // key (XAI_API_KEY) is never picked up, so it can never be sent as a
        // Bearer token to an arbitrary ICARUS_SLM_BASE_URL.
        let api_key = env::var("ICARUS_SLM_API_KEY")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_default();
        IcarusConfig {
            simulacra_path: default_simulacra_path(),
            slm_base_url: env_str("ICARUS_SLM_BASE_URL", "http://127.0.0.1:8080/v1"),
            slm_model: env_str("ICARUS_SLM_MODEL", "icarus-ministral-3b"),
            slm_api_key: api_key,
            temperature: env_float("ICARUS_TEMPERATURE", 0.7),
            frequency_penalty: env_float("ICARUS_FREQUENCY_PENALTY", 0.4),
            presence_penalty: env_float("ICARUS_PRESENCE_PENALTY", 0.4),
            dry_multiplier: env_float("ICARUS_DRY_MULTIPLIER", 0.5),
            dry_allowed_length: env_int("ICARUS_DRY_ALLOWED_LENGTH", 6),
            max_tokens: env_int("ICARUS_MAX_TOKENS", 1536),
            timeout_seconds: env_float("ICARUS_TIMEOUT_SECONDS", 120.0),
            compact_request: env_bool_default_true("ICARUS_COMPACT_REQUEST"),
            split_cache: env_bool_default_true("ICARUS_SPLIT_CACHE"), // B8: split-cache is the default host path
            use_grammar: env_bool_default_true("ICARUS_USE_GRAMMAR"),
            check_repetition: env_bool_on("ICARUS_CHECK_REPETITION"),
            grammar_path: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("gbnf/golem_decision.gbnf"),
            max_retries: env_int("ICARUS_MAX_RETRIES", 2),
            stream_compaction_trigger_bytes: env_int("ICARUS_STREAM_COMPACTION_TRIGGER_BYTES", 48 * 1024) as usize,
        }
    }

    /// Loads the GBNF grammar text if `use_grammar` is enabled and the file exists.
    pub fn grammar_text(&self) -> Option<String> {
        if self.use_grammar && self.grammar_path.is_file() {
            std::fs::read_to_string(&self.grammar_path).ok()
        } else {
            None
        }
    }
}

/// Minimal `~` expansion for paths coming from the environment.
trait ExpandUser {
    fn expanduser(self) -> PathBuf;
}

impl ExpandUser for PathBuf {
    fn expanduser(self) -> PathBuf {
        if let Some(s) = self.to_str() {
            if let Some(rest) = s.strip_prefix("~/") {
                if let Ok(home) = env::var("HOME") {
                    return PathBuf::from(home).join(rest);
                }
            }
        }
        self
    }
}

/// Resolves a path relative to the current working directory.
trait Resolve {
    fn resolve(self) -> PathBuf;
}

impl Resolve for PathBuf {
    fn resolve(self) -> PathBuf {
        if self.is_absolute() {
            self
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(&self))
                .unwrap_or(self)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Single test (not two) so the env mutations cannot race with each other
    // under cargo's parallel test harness.
    #[test]
    fn defaults_then_env_overrides() {
        for key in [
            "ICARUS_SLM_BASE_URL",
            "ICARUS_SLM_MODEL",
            "ICARUS_SLM_API_KEY",
            "XAI_API_KEY",
            "ICARUS_TEMPERATURE",
            "ICARUS_FREQUENCY_PENALTY",
            "ICARUS_PRESENCE_PENALTY",
            "ICARUS_DRY_MULTIPLIER",
            "ICARUS_DRY_ALLOWED_LENGTH",
            "ICARUS_MAX_TOKENS",
            "ICARUS_TIMEOUT_SECONDS",
            "ICARUS_COMPACT_REQUEST",
            "ICARUS_SPLIT_CACHE",
            "ICARUS_USE_GRAMMAR",
            "ICARUS_CHECK_REPETITION",
            "ICARUS_MAX_RETRIES",
            "ICARUS_STREAM_COMPACTION_TRIGGER_BYTES",
        ] {
            env::remove_var(key);
        }
        let cfg = IcarusConfig::from_env();
        assert_eq!(cfg.slm_base_url, "http://127.0.0.1:8080/v1");
        assert_eq!(cfg.slm_model, "icarus-ministral-3b");
        assert!(cfg.slm_api_key.is_empty());
        assert!((cfg.temperature - 0.7).abs() < 1e-9);
        assert!((cfg.frequency_penalty - 0.4).abs() < 1e-9);
        assert!((cfg.presence_penalty - 0.4).abs() < 1e-9);
        assert!((cfg.dry_multiplier - 0.5).abs() < 1e-9);
        assert_eq!(cfg.dry_allowed_length, 6);
        assert_eq!(cfg.max_tokens, 1536);
        assert!((cfg.timeout_seconds - 120.0).abs() < 1e-9);
        assert!(cfg.compact_request);
        assert!(cfg.split_cache, "B8: split-cache is the default host path");
        assert!(cfg.use_grammar, "Step 3: grammar is on by default");
        assert!(!cfg.check_repetition);
        assert_eq!(cfg.max_retries, 2);
        assert_eq!(cfg.stream_compaction_trigger_bytes, 48 * 1024);
        assert!(cfg.grammar_path.ends_with("gbnf/golem_decision.gbnf"));

        env::set_var("ICARUS_SLM_BASE_URL", "http://localhost:9999/v1");
        env::set_var("ICARUS_TEMPERATURE", "0.1");
        env::set_var("ICARUS_USE_GRAMMAR", "0");
        env::set_var("ICARUS_MAX_RETRIES", "5");
        let cfg = IcarusConfig::from_env();
        env::remove_var("ICARUS_SLM_BASE_URL");
        env::remove_var("ICARUS_TEMPERATURE");
        env::remove_var("ICARUS_USE_GRAMMAR");
        env::remove_var("ICARUS_MAX_RETRIES");
        assert_eq!(cfg.slm_base_url, "http://localhost:9999/v1");
        assert!((cfg.temperature - 0.1).abs() < 1e-9);
        assert!(!cfg.use_grammar);
        assert_eq!(cfg.max_retries, 5);

        // B1: an ambient XAI_API_KEY is never picked up, even with a local base
        // URL; only an explicit ICARUS_SLM_API_KEY is used. Fake values only.
        env::set_var("XAI_API_KEY", "sk-fake-ambient-xai-key");
        env::set_var("ICARUS_SLM_BASE_URL", "http://127.0.0.1:8080/v1");
        let cfg = IcarusConfig::from_env();
        assert!(cfg.slm_api_key.is_empty(), "ambient XAI_API_KEY must not leak into the config");
        env::set_var("ICARUS_SLM_API_KEY", "sk-fake-explicit-key");
        let cfg = IcarusConfig::from_env();
        assert_eq!(cfg.slm_api_key, "sk-fake-explicit-key", "explicit key still works");
        env::remove_var("XAI_API_KEY");
        env::remove_var("ICARUS_SLM_API_KEY");
        env::remove_var("ICARUS_SLM_BASE_URL");
    }

    #[test]
    fn grammar_text_loads_when_enabled() {
        let mut cfg = IcarusConfig::from_env();
        cfg.use_grammar = true;
        let text = cfg.grammar_text().expect("grammar file should load");
        assert!(text.contains("root           ::="));
    }

    #[test]
    fn grammar_text_none_when_disabled() {
        let mut cfg = IcarusConfig::from_env();
        cfg.use_grammar = false;
        assert!(cfg.grammar_text().is_none());
    }
}
