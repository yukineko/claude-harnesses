#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R3 (fde-delegate-all): a delegated grant is accepted by the unchanged
//! consumers (`.githooks/check-push-grant.py`, `fde git-credential`). The only
//! permitted diff to the checker is docstring/comment text. Written by a test
//! author who did not write the implementation. Run with `--features test-grant-dir`.

mod pd_support;
use pd_support::*;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const BASE: &str = "c86cb9ac5";

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn checker() -> PathBuf {
    repo_root().join(".githooks").join("check-push-grant.py")
}

/// `fde push-grant --delegated` succeeds and returns the written grant json.
fn delegated_grant(fx: &Fx) -> serde_json::Value {
    let out = fx.delegated_ok();
    assert_eq!(
        code(&out),
        Some(0),
        "fixture grant must be issued: {}",
        show(&out)
    );
    let text = fs::read_to_string(fx.grant_path(&fx.sha, REF)).expect("grant file");
    serde_json::from_str(&text).unwrap()
}

fn run_checker(fx: &Fx, stdin_text: &str) -> (i32, String) {
    let out = Command::new("python3")
        .current_dir(&fx.repo.path)
        .arg("-I")
        .arg(checker())
        .arg("--grant-dir")
        .arg(fx.grants_dir())
        .args(["origin", URL, stdin_text])
        .output()
        .expect("spawn python3");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn push_line(fx: &Fx, sha: &str) -> String {
    format!("refs/heads/main {sha} refs/heads/main {}\n", fx.old_sha)
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn checker_accepts_a_matching_delegated_grant() {
    let fx = Fx::new();
    delegated_grant(&fx);
    let (c, err) = run_checker(&fx, &push_line(&fx, &fx.sha));
    assert_eq!(c, 0, "matching delegated grant must pass: {err}");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn checker_rejects_a_different_sha() {
    let fx = Fx::new();
    delegated_grant(&fx);
    let (c, _) = run_checker(&fx, &push_line(&fx, &fx.old_sha));
    assert_eq!(c, 1, "a grant for another sha must not cover this push");
}

fn rewrite_grant(fx: &Fx, f: impl FnOnce(&mut serde_json::Value)) {
    let p = fx.grant_path(&fx.sha, REF);
    let mut g: serde_json::Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
    f(&mut g);
    fs::write(&p, serde_json::to_vec(&g).unwrap()).unwrap();
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn checker_rejects_expired_and_wrong_ttl_delegated_grants() {
    let fx = Fx::new();
    let g = delegated_grant(&fx);
    let issued = g["issued_at"].as_i64().unwrap();
    rewrite_grant(&fx, |g| {
        g["issued_at"] = serde_json::json!(issued - 7200);
        g["expires_at"] = serde_json::json!(issued - 3600);
    });
    let (c, _) = run_checker(&fx, &push_line(&fx, &fx.sha));
    assert_eq!(c, 1, "expired delegated grant");

    rewrite_grant(&fx, |g| {
        g["issued_at"] = serde_json::json!(issued);
        g["expires_at"] = serde_json::json!(issued + 7200);
    });
    let (c, _) = run_checker(&fx, &push_line(&fx, &fx.sha));
    assert_eq!(c, 1, "TTL != 3600");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn credential_helper_passes_with_a_delegated_grant_and_quits_without() {
    let fx = Fx::new();
    let stub = fx.bin.path.join("downstream");
    fs::write(&stub, "#!/bin/sh\ncat >/dev/null\necho password=secret\n").unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    let stdin = "protocol=https\nhost=example.invalid\npath=org/repo.git\nusername=me\n\n";
    let run = |fx: &Fx| {
        let mut ch = fx
            .cmd(&fx.repo.path)
            .args(["git-credential", "--"])
            .arg(&stub)
            .arg("get")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        ch.stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        let o = ch.wait_with_output().unwrap();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        )
    };
    let (c, so) = run(&fx);
    assert_eq!((c, so.contains("quit=1")), (1, true), "no grant: quit=1");
    delegated_grant(&fx);
    let (c, so) = run(&fx);
    assert_eq!(
        c, 0,
        "delegated grant must open the credential helper: {so}"
    );
    assert!(
        so.contains("password=secret"),
        "credential passes through: {so}"
    );
}

/// Is `line` (without its diff marker) inside the docstring or a `#` comment?
fn doc_or_comment_lines(src: &str) -> Vec<bool> {
    let mut in_doc = false;
    let mut out = Vec::new();
    for l in src.lines() {
        let t = l.trim_start();
        let n = l.matches("\"\"\"").count();
        let is = in_doc || n > 0 || t.starts_with('#');
        if n % 2 == 1 {
            in_doc = !in_doc;
        }
        out.push(is);
    }
    out
}

#[test]
fn checker_diff_is_docstring_or_comment_only_and_names_delegated_grants() {
    let root = repo_root();
    let diff = Command::new("git")
        .current_dir(&root)
        .args(["diff", "-U0", BASE, "--", ".githooks/check-push-grant.py"])
        .output()
        .expect("git diff");
    assert!(diff.status.success(), "git diff failed");
    let new_src = fs::read_to_string(checker()).unwrap();
    let old_src = String::from_utf8_lossy(
        &Command::new("git")
            .current_dir(&root)
            .args(["show", &format!("{BASE}:.githooks/check-push-grant.py")])
            .output()
            .unwrap()
            .stdout,
    )
    .into_owned();
    let new_flags = doc_or_comment_lines(&new_src);
    let old_flags = doc_or_comment_lines(&old_src);
    // walk hunks: every added/removed line must be doc/comment on its own side
    let text = String::from_utf8_lossy(&diff.stdout).into_owned();
    let (mut o, mut n) = (0usize, 0usize);
    for l in text.lines() {
        if let Some(h) = l.strip_prefix("@@ ") {
            let parts: Vec<&str> = h.split_whitespace().collect();
            let start =
                |s: &str| -> usize { s[1..].split(',').next().unwrap().parse::<usize>().unwrap() };
            o = start(parts[0]);
            n = start(parts[1]);
        } else if l.starts_with("---") || l.starts_with("+++") {
        } else if l.starts_with('-') {
            assert!(old_flags[o - 1], "removed non-doc/comment line: {l}");
            o += 1;
        } else if l.starts_with('+') {
            assert!(new_flags[n - 1], "added non-doc/comment line: {l}");
            n += 1;
        }
    }
    assert!(
        new_src.contains("human- or delegated-issued grant"),
        "docstring must say `human- or delegated-issued grant`"
    );
    assert!(
        !new_src.contains("a human-issued grant"),
        "the old phrase `human-issued grant` must be replaced"
    );
}

#[test]
fn git_credential_rs_has_no_logic_diff() {
    let root = repo_root();
    let out = Command::new("git")
        .current_dir(&root)
        .args([
            "diff",
            "--stat",
            BASE,
            "--",
            "crates/fde/src/git_credential.rs",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        out.stdout.is_empty(),
        "git_credential.rs must be unchanged:\n{}",
        String::from_utf8_lossy(&out.stdout)
    );
}
