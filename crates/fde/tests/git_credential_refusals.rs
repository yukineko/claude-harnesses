#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Process-level coverage of two `fde git-credential` refusals that had no
//! dedicated test: a downstream helper that exits non-zero, and a non-UTF-8
//! argv. Both must print `quit=1` on stdout and exit 1 (git then stops the
//! helper chain and does not prompt). Run: `cargo test -p fde --test git_credential_refusals`.
use std::ffi::OsStr;
#[cfg(feature = "test-grant-dir")]
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
#[cfg(feature = "test-grant-dir")]
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
#[cfg(feature = "test-grant-dir")]
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(feature = "test-grant-dir")]
use sha2::{Digest, Sha256};

#[cfg(feature = "test-grant-dir")]
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
#[cfg(feature = "test-grant-dir")]
const MAIN: &str = "refs/heads/main";
const STDIN: &str = "protocol=https\nhost=example.invalid\npath=org/repo.git\nusername=me\n\n";

fn run(home: &std::path::Path, args: &[&OsStr], stdin: &str) -> (i32, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fde"))
        .arg("git-credential")
        .args(args)
        .env("HOME", home)
        .env("FDE_TEST_GRANT_HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

// Needs the test-only grant-home seam: without it the helper reads the real
// account home. Run: `cargo test -p fde --features test-grant-dir --test git_credential_refusals`.
#[cfg(feature = "test-grant-dir")]
#[test]
fn downstream_helper_nonzero_exit_is_refused_with_quit() {
    let t = tempfile::tempdir().unwrap();
    let grants = t.path().join(".fde").join("push-grants");
    fs::create_dir_all(&grants).unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let refhash = hex(&Sha256::digest(MAIN.as_bytes()));
    let grant = serde_json::json!({
        "remote_url": "https://example.invalid/org/repo.git",
        "remote_ref": MAIN, "sha": SHA,
        "issued_at": now, "expires_at": now + 3600, "session_id": "sess-x"
    });
    fs::write(
        grants.join(format!("{SHA}-{refhash}.json")),
        grant.to_string(),
    )
    .unwrap();
    let stub = t.path().join("stub-helper");
    fs::write(
        &stub,
        "#!/bin/sh\ncat >/dev/null\necho password=secret\nexit 3\n",
    )
    .unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();

    let (code, stdout, stderr) = run(
        t.path(),
        &[OsStr::new("--"), stub.as_os_str(), OsStr::new("get")],
        STDIN,
    );
    assert_eq!(code, 1, "stderr: {stderr}");
    assert!(stdout.contains("quit=1"), "stdout: {stdout:?}");
    assert!(
        !stdout.contains("password=secret"),
        "the credential must not leak when the helper failed: {stdout:?}"
    );
    assert!(stderr.contains("exited with status 3"), "stderr: {stderr}");
}

#[test]
fn non_utf8_argv_is_refused_with_quit() {
    let t = tempfile::tempdir().unwrap();
    let bad = OsStr::from_bytes(b"/x/\xff\xfe");
    let (code, stdout, stderr) = run(t.path(), &[OsStr::new("--"), bad, OsStr::new("get")], STDIN);
    assert_eq!(code, 1, "stderr: {stderr}");
    assert!(stdout.contains("quit=1"), "stdout: {stdout:?}");
    assert!(stderr.contains("non-UTF-8"), "stderr: {stderr}");
}

#[cfg(feature = "test-grant-dir")]
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
