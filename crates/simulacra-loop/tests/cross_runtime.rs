//! C6: the Python-to-Rust-to-Python crossing gate.
//!
//! A synthetic profile is built and lived in by the Python runtime
//! (fixtures/c6_fixture.py, run with python3 against the Simulacra python repo),
//! then Rust opens the same database and runs several turns — including a
//! rejection that stays pending and an autonomous contact — and finally Python
//! verifies the ledger, notes, bookmark, delivery state, and memories on
//! return. No model, no network, no real character data.
//!
//! Skipped (with a printed note) when the python repo is not available; set
//! SIMULACRA_PYTHON_REPO to point at a checkout of the Simulacra python
//! sources (its scripts/ directory must be importable).

use rusqlite::Connection;
use serde_json::json;
use simulacra_loop::wake::{wake_character, ContextFile, WakeOptions};
use simulacra_loop::{py_isoformat, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

fn python_repo() -> Option<PathBuf> {
    let repo = std::env::var("SIMULACRA_PYTHON_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/mnt/Books/Source/Simulacra"));
    if repo.join("scripts/golem_loop.py").is_file() { Some(repo) } else { None }
}

fn run_python(repo: &Path, script: &Path, mode: &str, workdir: &Path) -> std::process::Output {
    let mut cmd = Command::new("python3");
    cmd.arg(script).arg(mode).arg(workdir)
        .env("PYTHONPATH", repo.join("scripts"))
        .env("PYTHONUNBUFFERED", "1");
    cmd.output().expect("spawn python3")
}

fn tmpdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("simulacra-c6-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn wake(db: &Path, workdir: &Path, event: Option<serde_json::Value>, decide: &mut dyn FnMut(&serde_json::Value) -> Result<serde_json::Value>) -> Result<serde_json::Value> {
    let manifest = workdir.join("host_context.json");
    let mut options = WakeOptions {
        event,
        max_events: 8,
        context_file: Some(ContextFile::Path(manifest)),
        ..Default::default()
    };
    wake_character(db, decide, &mut options)
}

#[test]
fn python_to_rust_to_python_crossing() {
    let Some(repo) = python_repo() else {
        if std::env::var("SIMULACRA_ALLOW_C6_SKIP").ok().as_deref() == Some("1") {
            eprintln!("WARN (allowed): SIMULACRA_PYTHON_REPO not found; C6 crossing test skipped");
            return;
        }
        panic!("SIMULACRA_PYTHON_REPO not found; C6 crossing test refuses to skip silently (set SIMULACRA_ALLOW_C6_SKIP=1 to override)");
    };
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/c6_fixture.py");
    let workdir = tmpdir("cross");

    // 1. Python builds and lives in a synthetic profile.
    let out = run_python(&repo, &script, "build", &workdir);
    assert!(out.status.success(), "python build failed:\n{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let last_line = stdout.lines().last().unwrap_or("");
    let info: serde_json::Value = serde_json::from_str(last_line).expect("build info json");
    let db = PathBuf::from(info["db"].as_str().unwrap());
    assert!(db.is_file());

    // 2. Rust runs turns on the same database.
    let cid = "c6test";
    let ev = |id: &str| json!({"id": id, "kind": "incoming", "character_id": cid,
        "at": py_isoformat(chrono::Utc::now()), "stimulus": {"text": format!("rust says {id}")}});
    let ok = |req: &serde_json::Value| -> Result<serde_json::Value> {
        Ok(json!({
            "id": req["event"]["id"], "character_id": cid, "reply": "Rust reply.",
            "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false},
        }))
    };

    // 2a. A real rejection through resolve(): invalid decision (missing body_check
    // when required / invalid appraisal) is rejected and the turn stays pending.
    let rej = wake(&db, &workdir, Some(ev("rust-reject")), &mut |req| {
        Ok(json!({
            "id": req["event"]["id"], "character_id": cid, "reply": "Should be rejected.",
            "body_check": {"ate": false, "slept": false, "sensation": "felt", "peaked": false},
        }))
    });
    assert!(rej.is_err(), "a rejected decision through resolve() must surface as an error");
    {
        let conn = Connection::open(&db).unwrap();
        let status: String = conn.query_row("SELECT status FROM events WHERE id='rust-reject'", [], |r| r.get(0)).unwrap();
        assert!(matches!(status.as_str(), "queued" | "pending"), "rejected event stays pending: {status}");
    }

    // 2b. A valid turn resolves.
    let res = wake(&db, &workdir, Some(ev("rust-ok")), &mut |req| ok(req)).unwrap();
    assert!(
        res["events"].as_array().map(|e| e.iter().any(|t| t["id"] == "rust-ok" && t["resolved"] == true)).unwrap_or(false),
        "rust-ok should resolve: {res}"
    );

    // 2c. Reading turns on Python's still-active reading activity advance the
    // mid-book bookmark (the request carries the next passage on resolve).
    wake(&db, &workdir, Some(ev("rust-read")), &mut |req| ok(req)).unwrap();
    wake(&db, &workdir, Some(ev("rust-read2")), &mut |req| ok(req)).unwrap();

    // 2d. Force the behavior timer due so Rust claims the in-flight contact.
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute("UPDATE runtime SET data=json_set(data, '$.behavior_due_at', 0) WHERE id=1", []).unwrap();
    }
    let contact = wake(&db, &workdir, None, &mut |req| {
        Ok(json!({
            "id": req["event"]["id"], "character_id": cid,
            "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false},
            "behavior": {"choice": "select", "branch": "contact", "recipient": "friend", "message": "Ping from Rust."},
            "need_deferral": [{"need": "sleep_debt", "reason": "deferring sleep for now"}],

        }))
    })
    .unwrap();
    assert!(
        contact["events"].as_array().map(|e| e.iter().any(|t| t.get("behavior_status").is_some())).unwrap_or(false),
        "autonomous contact turn ran: {contact}"
    );
    // Verify the contact delivery row contains our exact message text once (catches double-dispatch / dropped text)
    {
        let conn = Connection::open(&db).unwrap();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM behavior_delivery WHERE message = 'Ping from Rust.'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 1, "expected exactly 1 behavior_delivery row with 'Ping from Rust.', got {count}");
    }

    // 3. Python takes the profile back and verifies everything survived.
    let out = run_python(&repo, &script, "verify", &workdir);
    assert!(
        out.status.success(),
        "python verify failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("VERIFY OK"), "verify output: {stdout}");

    std::fs::remove_dir_all(&workdir).ok();
}
