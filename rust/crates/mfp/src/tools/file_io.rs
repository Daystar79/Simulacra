//! Sandboxed file I/O tool. All paths are confined to a configured root
//! directory; attempts to escape (via `..`, absolute paths, or symlinks) are
//! rejected with [`MfpErrorCode::SandboxViolation`].
//!
//! [`LocalFileIo`] is the reference implementation (real filesystem, std::fs)
//! that doubles as the test/dev mock.

use std::fs;
use std::path::{Component, Path, PathBuf};

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::protocol::{ActionSpec, MfpError};
use crate::tools::{ensure_object, req_str, MfpTool};

pub const DEFAULT_MAX_BYTES: u64 = 1024 * 1024; // 1 MiB

/// Configuration for the sandbox.
#[derive(Debug, Clone)]
pub struct FileIoConfig {
    /// Root directory every operation is confined to. Must exist.
    pub root: PathBuf,
    /// Maximum size of a single file that may be written.
    pub max_bytes: u64,
}

impl FileIoConfig {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }

    pub fn with_max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes;
        self
    }
}

/// Domain interface for sandboxed file operations. Paths are relative to the
/// configured root.
#[async_trait]
pub trait FileIo: Send + Sync {
    async fn read_file(&self, path: &str) -> Result<String, MfpError>;
    async fn write_file(&self, path: &str, contents: &str) -> Result<(), MfpError>;
    async fn list_dir(&self, path: &str) -> Result<Vec<String>, MfpError>;
    async fn delete_file(&self, path: &str) -> Result<(), MfpError>;
}

/// Reference sandboxed implementation backed by the local filesystem.
pub struct LocalFileIo {
    root: PathBuf,
    max_bytes: u64,
}

impl LocalFileIo {
    /// Create a new sandbox. The root must exist and be a directory; it is
    /// canonicalized once so later confinement checks are exact.
    pub fn new(config: FileIoConfig) -> Result<Self, MfpError> {
        let root = fs::canonicalize(&config.root).map_err(|e| {
            MfpError::sandbox_violation(format!(
                "sandbox root '{}' is not accessible: {e}",
                config.root.display()
            ))
        })?;
        if !root.is_dir() {
            return Err(MfpError::sandbox_violation(format!(
                "sandbox root '{}' is not a directory",
                root.display()
            )));
        }
        // Refuse roots that visibly hold character profiles: an immediate child
        // directory containing a runtime database is a character room, not a
        // sandbox for one.
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.filter_map(|e| e.ok()) {
                let p = entry.path();
                if p.is_dir() && p.join("runtime.sqlite3").exists() {
                    return Err(MfpError::sandbox_violation(format!(
                        "sandbox root '{}' contains a character profile directory '{}'; use a dedicated sandbox root",
                        root.display(),
                        entry.file_name().to_string_lossy()
                    )));
                }
            }
        }
        Ok(Self {
            root,
            max_bytes: config.max_bytes,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve `rel` (a root-relative path) to an absolute path guaranteed to
    /// stay inside the sandbox root.
    fn resolve(&self, rel: &str) -> Result<PathBuf, MfpError> {
        if rel.trim().is_empty() {
            return Err(MfpError::invalid_payload("path must not be empty"));
        }
        let candidate = Path::new(rel);
        if candidate.is_absolute() {
            return Err(MfpError::sandbox_violation(format!(
                "absolute paths are not allowed: '{rel}'"
            )));
        }
        // Reject any ParentDir / RootDir / Prefix components outright.
        for comp in candidate.components() {
            match comp {
                Component::Normal(_) | Component::CurDir => {}
                _ => {
                    return Err(MfpError::sandbox_violation(format!(
                        "path escapes the sandbox root: '{rel}'"
                    )))
                }
            }
        }
        let joined = self.root.join(candidate);
        // Canonicalize the deepest existing ancestor, then re-attach the
        // remainder, so symlink escapes are caught too. Existence is checked
        // with symlink_metadata (does NOT follow symlinks): a dangling symlink
        // inside the root counts as existing, and canonicalize then fails on
        // it — failing closed instead of treating the link as a missing tail
        // and letting a write land wherever the link points.
        let mut existing = joined.clone();
        let mut tail: Vec<String> = Vec::new();
        loop {
            match fs::symlink_metadata(&existing) {
                Ok(_) => break,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    match existing.file_name().map(|s| s.to_string_lossy().into_owned()) {
                        Some(name) => {
                            tail.push(name);
                            existing = match existing.parent() {
                                Some(p) => p.to_path_buf(),
                                None => break,
                            };
                        }
                        None => break,
                    }
                }
                Err(e) => {
                    return Err(MfpError::sandbox_violation(format!(
                        "cannot resolve '{rel}': {e}"
                    )))
                }
            }
        }
        // A symlink (dangling or not) as the deepest existing component is
        // resolved by canonicalize; dangling links error out here = fail closed.
        let canonical_existing = fs::canonicalize(&existing).map_err(|e| {
            MfpError::sandbox_violation(format!("cannot resolve '{rel}' (dangling or escaping symlink?): {e}"))
        })?;
        if !canonical_existing.starts_with(&self.root) {
            return Err(MfpError::sandbox_violation(format!(
                "path escapes the sandbox root: '{rel}'"
            )));
        }
        let mut resolved = canonical_existing;
        for name in tail.into_iter().rev() {
            resolved = resolved.join(name);
        }
        if !resolved.starts_with(&self.root) {
            return Err(MfpError::sandbox_violation(format!(
                "path escapes the sandbox root: '{rel}'"
            )));
        }
        Ok(resolved)
    }
}

#[async_trait]
impl FileIo for LocalFileIo {
    async fn read_file(&self, path: &str) -> Result<String, MfpError> {
        let resolved = self.resolve(path)?;
        // Reads are capped too (the write cap does not protect reads).
        let meta = fs::metadata(&resolved).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => MfpError::not_found(format!("no such file: '{path}'")),
            _ => MfpError::tool_failure(format!("read '{path}' failed: {e}")),
        })?;
        if meta.len() > self.max_bytes {
            return Err(MfpError::sandbox_violation(format!(
                "read of '{path}' refused: {} bytes exceeds sandbox limit of {} bytes",
                meta.len(),
                self.max_bytes
            )));
        }
        fs::read_to_string(&resolved).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                MfpError::not_found(format!("no such file: '{path}'"))
            }
            _ => MfpError::tool_failure(format!("read '{path}' failed: {e}")),
        })
    }

    async fn write_file(&self, path: &str, contents: &str) -> Result<(), MfpError> {
        let resolved = self.resolve(path)?;
        let len = contents.len() as u64;
        if len > self.max_bytes {
            return Err(MfpError::sandbox_violation(format!(
                "write of {len} bytes exceeds sandbox limit of {} bytes",
                self.max_bytes
            )));
        }
        if let Some(parent) = resolved.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                MfpError::tool_failure(format!("cannot create parent dirs for '{path}': {e}"))
            })?;
        }
        fs::write(&resolved, contents).map_err(|e| {
            MfpError::tool_failure(format!("write '{path}' failed: {e}"))
        })
    }

    async fn list_dir(&self, path: &str) -> Result<Vec<String>, MfpError> {
        let resolved = self.resolve(path)?;
        let entries = fs::read_dir(&resolved).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                MfpError::not_found(format!("no such directory: '{path}'"))
            }
            _ => MfpError::tool_failure(format!("list '{path}' failed: {e}")),
        })?;
        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n != ".trash")
            .collect();
        names.sort_unstable();
        Ok(names)
    }

    async fn delete_file(&self, path: &str) -> Result<(), MfpError> {
        let resolved = self.resolve(path)?;
        if !resolved.is_file() {
            return Err(MfpError::not_found(format!("no such file: '{path}'")));
        }
        // Recoverable: move into <root>/.trash instead of unlinking, so a
        // mistaken delete can be restored and never destroys data permanently.
        let trash = self.root.join(".trash");
        fs::create_dir_all(&trash).map_err(|e| {
            MfpError::tool_failure(format!("cannot create trash dir: {e}"))
        })?;
        let dest = trash.join(format!("{}-{}", uuid::Uuid::new_v4(), resolved.file_name().unwrap_or_default().to_string_lossy()));
        fs::rename(&resolved, &dest).map_err(|e| {
            MfpError::tool_failure(format!("delete '{path}' failed: {e}"))
        })?;
        Ok(())
    }
}

#[async_trait]
impl MfpTool for LocalFileIo {
    fn name(&self) -> &str {
        "file_io"
    }

    fn description(&self) -> &str {
        "Sandboxed file I/O confined to a configured root directory."
    }

    fn actions(&self) -> Vec<ActionSpec> {
        vec![
            ActionSpec::new("read", "Read a UTF-8 file.").with_schema(json!({"required": ["path"]})),
            ActionSpec::new("write", "Write a UTF-8 file (size-limited).").side_effect()
                .with_schema(json!({"required": ["path", "contents"]})),
            ActionSpec::new("list", "List a directory.").with_schema(json!({"required": ["path"]})),
            ActionSpec::new("delete", "Delete a file (moved to .trash, recoverable).").side_effect().with_schema(json!({"required": ["path"]})),
        ]
    }

    async fn call(&self, action: &str, payload: &Value) -> Result<Value, MfpError> {
        ensure_object(payload)?;
        match action {
            "read" => {
                let path = req_str(payload, "path")?;
                let contents = self.read_file(path).await?;
                Ok(json!({"path": path, "contents": contents}))
            }
            "write" => {
                let path = req_str(payload, "path")?;
                let contents = req_str(payload, "contents")?;
                self.write_file(path, contents).await?;
                Ok(json!({"path": path, "bytes": contents.len()}))
            }
            "list" => {
                let path = req_str(payload, "path")?;
                let entries = self.list_dir(path).await?;
                Ok(json!({"path": path, "entries": entries}))
            }
            "delete" => {
                let path = req_str(payload, "path")?;
                self.delete_file(path).await?;
                Ok(json!({"path": path, "deleted": true}))
            }
            other => Err(MfpError::unknown_action(self.name(), other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::MfpErrorCode;
    use serde_json::json;

    /// Create a unique temp dir for a test; returns its config.
    fn temp_sandbox() -> (PathBuf, LocalFileIo) {
        let dir = std::env::temp_dir().join(format!(
            "mfp-fileio-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        let io = LocalFileIo::new(FileIoConfig::new(&dir)).unwrap();
        (dir, io)
    }

    #[tokio::test]
    async fn write_read_list_delete_roundtrip() {
        let (dir, io) = temp_sandbox();
        io.write_file("notes/a.txt", "hello").await.unwrap();
        io.write_file("notes/b.txt", "world").await.unwrap();
        assert_eq!(io.read_file("notes/a.txt").await.unwrap(), "hello");
        let entries = io.list_dir("notes").await.unwrap();
        assert_eq!(entries, vec!["a.txt", "b.txt"]);
        io.delete_file("notes/b.txt").await.unwrap();
        assert_eq!(io.list_dir("notes").await.unwrap(), vec!["a.txt"]);
        fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn nested_write_creates_parents() {
        let (dir, io) = temp_sandbox();
        io.write_file("deep/er/est.txt", "x").await.unwrap();
        assert_eq!(io.read_file("deep/er/est.txt").await.unwrap(), "x");
        fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn rejects_dotdot_escape() {
        let (dir, io) = temp_sandbox();
        // Plant a file outside the sandbox root.
        let outside = dir.parent().unwrap().join(format!("mfp-outside-{}.txt", uuid::Uuid::new_v4()));
        fs::write(&outside, "secret").unwrap();
        let rel = format!("../{}", outside.file_name().unwrap().to_string_lossy());
        let err = io.read_file(&rel).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::SandboxViolation);
        let err = io.write_file("../evil.txt", "no").await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::SandboxViolation);
        fs::remove_file(&outside).ok();
        fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn rejects_absolute_paths() {
        let (_dir, io) = temp_sandbox();
        let err = io.read_file("/etc/hostname").await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::SandboxViolation);
        let err = io.write_file("/tmp/evil.txt", "no").await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::SandboxViolation);
    }

    #[tokio::test]
    async fn rejects_symlink_escape() {
        let (dir, io) = temp_sandbox();
        let outside = std::env::temp_dir().join(format!("mfp-link-target-{}", uuid::Uuid::new_v4()));
        fs::write(&outside, "secret").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, dir.join("link.txt")).unwrap();
            let err = io.read_file("link.txt").await.unwrap_err();
            assert_eq!(err.code, MfpErrorCode::SandboxViolation);
        }
        fs::remove_file(&outside).ok();
        fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn enforces_max_bytes() {
        let dir = std::env::temp_dir().join(format!("mfp-fileio-max-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let io = LocalFileIo::new(FileIoConfig::new(&dir).with_max_bytes(4)).unwrap();
        io.write_file("ok.txt", "1234").await.unwrap();
        let err = io.write_file("big.txt", "12345").await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::SandboxViolation);
        fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn missing_file_is_not_found() {
        let (dir, io) = temp_sandbox();
        let err = io.read_file("nope.txt").await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::NotFound);
        let err = io.delete_file("nope.txt").await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::NotFound);
        let err = io.list_dir("no-dir").await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::NotFound);
        fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn dangling_symlink_write_escape_fails_closed() {
        let (dir, io) = temp_sandbox();
        let outside = std::env::temp_dir().join(format!("mfp-dangling-target-{}", uuid::Uuid::new_v4()));
        // dangling symlink inside the root pointing outside
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, dir.join("dangling.txt")).unwrap();
            let err = io.write_file("dangling.txt", "pwned").await.unwrap_err();
            assert_eq!(err.code, MfpErrorCode::SandboxViolation, "write through dangling symlink must fail closed: {err}");
            assert!(!outside.exists(), "nothing may land at the symlink target");
            let err = io.read_file("dangling.txt").await.unwrap_err();
            assert!(matches!(err.code, MfpErrorCode::SandboxViolation | MfpErrorCode::NotFound | MfpErrorCode::ToolFailure));
        }
        fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn symlink_chain_escape_fails_closed() {
        let (dir, io) = temp_sandbox();
        let outside_dir = std::env::temp_dir().join(format!("mfp-outside-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&outside_dir).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside_dir, dir.join("chain")).unwrap();
            let err = io.write_file("chain/evil.txt", "no").await.unwrap_err();
            assert_eq!(err.code, MfpErrorCode::SandboxViolation);
            assert!(!outside_dir.join("evil.txt").exists());
        }
        fs::remove_dir_all(&outside_dir).ok();
        fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn read_is_size_capped() {
        let dir = std::env::temp_dir().join(format!("mfp-fileio-readcap-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("big.txt"), "x".repeat(100)).unwrap();
        let io = LocalFileIo::new(FileIoConfig::new(&dir).with_max_bytes(10)).unwrap();
        let err = io.read_file("big.txt").await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::SandboxViolation);
        assert!(io.read_file("small.txt").await.is_err()); // not found, not cap
        fs::write(dir.join("small.txt"), "tiny").unwrap();
        assert_eq!(io.read_file("small.txt").await.unwrap(), "tiny");
        fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn delete_is_recoverable_via_trash() {
        let (dir, io) = temp_sandbox();
        io.write_file("keep.txt", "data").await.unwrap();
        io.delete_file("keep.txt").await.unwrap();
        assert!(io.read_file("keep.txt").await.is_err(), "gone from the listing path");
        let trash = fs::read_dir(dir.join(".trash")).unwrap().count();
        assert_eq!(trash, 1, "file moved to .trash, not unlinked");
        let listing = io.list_dir(".").await.unwrap();
        assert!(!listing.contains(&"keep.txt".to_string()));
        assert!(!listing.contains(&".trash".to_string()), "trash dir hidden from listings");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn root_containing_character_profile_is_refused() {
        let dir = std::env::temp_dir().join(format!("mfp-profile-root-{}", uuid::Uuid::new_v4()));
        let room = dir.join("ava");
        fs::create_dir_all(&room).unwrap();
        fs::write(room.join("runtime.sqlite3"), "db").unwrap();
        let err = LocalFileIo::new(FileIoConfig::new(&dir)).err().unwrap();
        assert_eq!(err.code, MfpErrorCode::SandboxViolation);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn new_rejects_missing_root_and_non_dir() {
        let missing = std::env::temp_dir().join(format!("mfp-nope-{}", uuid::Uuid::new_v4()));
        assert!(LocalFileIo::new(FileIoConfig::new(&missing)).is_err());
        let file = std::env::temp_dir().join(format!("mfp-file-{}", uuid::Uuid::new_v4()));
        fs::write(&file, "x").unwrap();
        assert!(LocalFileIo::new(FileIoConfig::new(&file)).is_err());
        fs::remove_file(&file).ok();
    }

    #[tokio::test]
    async fn mfp_tool_actions_end_to_end() {
        let (dir, io) = temp_sandbox();
        assert_eq!(io.name(), "file_io");
        let w = io
            .call("write", &json!({"path": "x.txt", "contents": "data"}))
            .await
            .unwrap();
        assert_eq!(w["bytes"], 4);
        let r = io.call("read", &json!({"path": "x.txt"})).await.unwrap();
        assert_eq!(r["contents"], "data");
        let l = io.call("list", &json!({"path": "."})).await.unwrap();
        assert_eq!(l["entries"], json!(["x.txt"]));
        let d = io.call("delete", &json!({"path": "x.txt"})).await.unwrap();
        assert_eq!(d["deleted"], true);
        let err = io.call("rm", &json!({"path": "x.txt"})).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::UnknownAction);
        let err = io.call("read", &json!({})).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::InvalidPayload);
        fs::remove_dir_all(&dir).ok();
    }
}
