//! C2: Rust's FileLock is the same OS advisory flock Python takes, so the
//! two runtimes exclude each other on one profile, and a killed holder
//! releases immediately (no stale window).

use simulacra_loop::db::FileLock;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Instant;

fn tmpdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("simulacra-c2-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A Python helper holding fcntl.flock(LOCK_EX) on the lock path.
fn python_holder(lock: &std::path::Path, hold_ms: u64) -> std::process::Child {
    let script = format!(
        "import fcntl,time,sys\n\
         f=open(sys.argv[1],'a+b')\n\
         fcntl.flock(f,fcntl.LOCK_EX)\n\
         print('held',flush=True)\n\
         time.sleep({hold_ms}/1000.0)\n"
    );
    Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(lock)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

#[test]
fn python_held_flock_blocks_rust_until_release() {
    let dir = tmpdir("blocked");
    let lock = dir.join("runtime.sqlite3.wake.lock");
    let mut child = python_holder(&lock, 1500);
    // wait until the helper actually holds the lock
    use std::io::Read;
    let mut out = String::new();
    if let Some(mut so) = child.stdout.take() {
        let mut buf = [0u8; 64];
        let _ = so.read(&mut buf);
        out = String::from_utf8_lossy(&buf).to_string();
    }
    assert!(out.contains("held"));

    let started = Instant::now();
    let _guard = FileLock::acquire(&lock).unwrap();
    let waited = started.elapsed();
    assert!(waited.as_millis() >= 1000, "Rust blocked on Python's flock for {waited:?}");
    child.wait().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn killed_holder_releases_immediately() {
    let dir = tmpdir("killed");
    let lock = dir.join("runtime.sqlite3.wake.lock");
    let mut child = python_holder(&lock, 60_000);
    // wait until held, then kill the holder
    use std::io::Read;
    if let Some(mut so) = child.stdout.take() {
        let mut buf = [0u8; 64];
        let _ = so.read(&mut buf);
    }
    child.kill().unwrap();
    child.wait().unwrap();

    let started = Instant::now();
    let _guard = FileLock::acquire(&lock).unwrap();
    assert!(started.elapsed().as_secs() < 5, "no stale window after a killed holder: {:?}", started.elapsed());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rust_held_flock_blocks_python() {
    let dir = tmpdir("reverse");
    let lock = dir.join("runtime.sqlite3.wake.lock");
    let _guard = FileLock::acquire(&lock).unwrap();
    // Python tries a non-blocking flock; it must fail while Rust holds it.
    let out = Command::new("python3")
        .arg("-c")
        .arg("import fcntl,sys\nf=open(sys.argv[1],'a+b')\ntry:\n    fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)\n    print('acquired')\nexcept OSError:\n    print('blocked')\n")
        .arg(&lock)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(text.contains("blocked"), "Python must be blocked by Rust's flock: {text}");
    drop(_guard);
    let _ = std::fs::remove_dir_all(&dir);
}
