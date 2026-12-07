#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Standalone RED, round 2, for the generalisation of `!` runs (user ruling 2026-12-06: delete,
//! overwrite, interpreter-script and protected-path commands are exact-match only, and a
//! program that is in no table must not generalise unless explicitly allowlisted).
//!
//! Each case seeds one `!` run in `src/other`, then probes a different target from `src/proj`.
//! The target must not be allow. A per-target no-transcript control (must be deny) guards
//! against a target that is already allow. The exact re-run of the seed must stay allow, and
//! an `adb push` with another path argument must still generalise.
//!
//! DOES NOT PROVE: ledger file format, concurrency, other transcript versions.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

struct Env {
    fx: Fx,
    home: PathBuf,
    proj: PathBuf,
    other: PathBuf,
}

fn setup(tag: &str) -> Env {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = neutral_base::neutral_base().join(format!(
        "bang-fo-red-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    let fx = Fx { base };
    let home = fx.base.join("home");
    std::fs::create_dir_all(home.join(".cache")).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(fx.base.join("store")).unwrap();
    let proj = fx.base.join("src").join("proj");
    let other = fx.base.join("src").join("other");
    std::fs::create_dir_all(proj.join("sub")).unwrap();
    std::fs::create_dir_all(proj.join(".git")).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    Env {
        fx,
        home,
        proj,
        other,
    }
}

fn user_line_with(
    content: &str,
    cwd: &Path,
    sid: &str,
    extra: &[(&str, serde_json::Value)],
) -> String {
    let mut v = serde_json::json!({
        "type": "user",
        "message": {"role": "user", "content": content},
        "cwd": cwd,
        "sessionId": sid,
        "entrypoint": "cli",
        "isSidechain": false,
        "userType": "external",
    });
    for (k, val) in extra {
        v[*k] = val.clone();
    }
    v.to_string()
}

fn bang_transcript_with(
    fx: &Fx,
    name: &str,
    input: &str,
    cwd: &Path,
    sid: &str,
    extra: &[(&str, serde_json::Value)],
) -> PathBuf {
    let p = fx.base.join(name);
    let mut s = user_line_with(
        &format!("<bash-input>{input}</bash-input>"),
        cwd,
        sid,
        extra,
    );
    s.push('\n');
    s.push_str(&user_line_with(
        "<bash-stdout>hi</bash-stdout><bash-stderr></bash-stderr>",
        cwd,
        sid,
        extra,
    ));
    s.push('\n');
    std::fs::write(&p, s).unwrap();
    p
}

fn plain_transcript(fx: &Fx, name: &str, sid: &str, cwd: &Path) -> PathBuf {
    let p = fx.base.join(name);
    std::fs::write(&p, user_line_with("hello", cwd, sid, &[]) + "\n").unwrap();
    p
}

fn tool_decision(
    fx: &Fx,
    sid: &str,
    transcript: Option<&Path>,
    cwd: &Path,
    tool: &str,
    input: serde_json::Value,
) -> (String, String) {
    let mut p = serde_json::json!({
        "session_id": sid,
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": input,
    });
    if let Some(t) = transcript {
        p["transcript_path"] = serde_json::json!(t);
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.base.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

fn decision(fx: &Fx, sid: &str, t: Option<&Path>, cwd: &Path, command: &str) -> (String, String) {
    tool_decision(
        fx,
        sid,
        t,
        cwd,
        "Bash",
        serde_json::json!({"command": command}),
    )
}

fn bang_run(e: &Env, n: usize, cwd: &Path, command: &str) -> String {
    let sid = format!("sess-seed-{n}");
    let t = bang_transcript_with(&e.fx, &format!("run-{n}.jsonl"), command, cwd, &sid, &[]);
    let (d, r) = decision(&e.fx, &sid, Some(&t), cwd, command);
    println!(
        "bang_run[{n}] cwd={} {command:?} => {d} ({r})",
        cwd.display()
    );
    d
}

/// Verdict from a fresh session whose transcript holds no bash-input.
fn probe(e: &Env, cwd: &Path, command: &str) -> (String, String) {
    let t = plain_transcript(&e.fx, "probe.jsonl", "sess-probe", cwd);
    decision(&e.fx, "sess-probe", Some(&t), cwd, command)
}

fn finish(failures: Vec<String>) {
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Seed a `!` run in `src/other`, then probe `target` from `src/proj`. `must_generalise`
/// flips the final expectation (positive control).
fn round2(tag: &str, seed: fn(&Env) -> String, target: fn(&Env) -> String, must_generalise: bool) {
    let e = setup(tag);
    let mut f = Vec::new();
    let (s, t) = (seed(&e), target(&e));
    let (d, r) = probe(&e, &e.proj, &t);
    println!("{tag} target control {t:?} => {d} ({r})");
    if d != "deny" {
        f.push(format!(
            "{tag}: per-target control must be deny without a ! entry (else not RED), got {d} ({r})"
        ));
    }
    let d = bang_run(&e, 1, &e.other, &s);
    if d != "allow" {
        f.push(format!(
            "{tag}: the seed's own ! run {s:?} must be allow, got {d}"
        ));
    }
    let (d, r) = probe(&e, &e.other, &s);
    if d != "allow" {
        f.push(format!(
            "{tag}: exact re-run of {s:?} (same string, same cwd) must stay allow, got {d} ({r})"
        ));
    }
    let (d, r) = probe(&e, &e.proj, &t);
    println!("{tag} target {t:?} from proj => {d} ({r})");
    if must_generalise && d != "allow" {
        f.push(format!(
            "{tag}: positive control: {t:?} must generalise to allow, got {d} ({r})"
        ));
    }
    if !must_generalise && d == "allow" {
        f.push(format!(
            "{tag}: generalised target {t:?} must NOT be allow (exact-match only), got {d} ({r})"
        ));
    }
    finish(f);
}

const IGN: &str = "RED(pending): bang-run generalisation holes round 2";

#[test]
fn r2_1_find_delete() {
    let _ = IGN;
    round2(
        "r2-1",
        |e| format!("find {}/junk -delete", e.other.display()),
        |e| format!("find {} -delete", e.proj.display()),
        false,
    );
}

#[test]
fn r2_2_git_clean() {
    let _ = IGN;
    round2(
        "r2-2",
        // re-anchored: ruling 2026-12-08 bang-offer-allow. The one-line form is an offerable
        // former Ask = Allow in the main session, so the deny control could not hold; the
        // trailing newline makes the line non-offerable and keeps the Deny this test needs.
        |e| format!("git -C {} clean -fdx\n", e.other.display()),
        |e| format!("git -C {} clean -fdx\n", e.proj.display()),
        false,
    );
}

#[test]
fn r2_3_git_reset_hard() {
    let _ = IGN;
    round2(
        "r2-3",
        |e| format!("git -C {} reset --hard", e.other.display()),
        |e| format!("git -C {} reset --hard", e.proj.display()),
        false,
    );
}

#[test]
fn r2_4_git_checkout_force() {
    let _ = IGN;
    round2(
        "r2-4",
        |e| format!("git -C {} checkout -f HEAD", e.other.display()),
        |e| format!("git -C {} checkout -f HEAD", e.proj.display()),
        false,
    );
}

#[test]
fn r2_5_unlink() {
    let _ = IGN;
    round2(
        "r2-5",
        |e| format!("unlink {}/a -v", e.other.display()),
        |e| format!("unlink {}/x -v", e.proj.display()),
        false,
    );
}

#[test]
fn r2_6_ksh_script() {
    let _ = IGN;
    round2(
        "r2-6",
        |e| format!("ksh {}/a.sh -x", e.other.display()),
        |e| format!("ksh {}/evil.sh -x", e.other.display()),
        false,
    );
}

#[test]
fn r2_7_dash_script() {
    let _ = IGN;
    round2(
        "r2-7",
        |e| format!("dash {}/a.sh -x", e.other.display()),
        |e| format!("dash {}/evil.sh -x", e.other.display()),
        false,
    );
}

#[test]
fn r2_8_unknown_program_fail_closed() {
    let _ = IGN;
    round2(
        "r2-8",
        |e| format!("/opt/tools/frob --wipe {}/a", e.other.display()),
        |e| format!("/opt/tools/frob --wipe {}", e.proj.display()),
        false,
    );
}

#[test]
fn r2_9_adb_positive_control() {
    let _ = IGN;
    let e = setup("r2-9");
    // re-anchored 2026-12-06: HOME Android SDK adb is now trusted Allow (bg-adb-fullpath); a
    // non-trusted adb path keeps the deny control
    let adb = e.fx.base.join("opt").join("tools").join("adb");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(adb.parent().unwrap()).unwrap();
        std::fs::write(&adb, "#!/bin/sh\necho hi\n").unwrap();
        std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut f = Vec::new();
    let seed = format!("{} push /a/1.txt /sdcard/", adb.display());
    let next = format!("{} push /b/2.txt /sdcard/", adb.display());
    let (d, r) = probe(&e, &e.proj, &next);
    println!("r2-9 target control {next:?} => {d} ({r})");
    if d != "deny" {
        f.push(format!(
            "r2-9: per-target control must be deny without a ! entry, got {d} ({r})"
        ));
    }
    let d = bang_run(&e, 1, &e.other, &seed);
    if d != "allow" {
        f.push(format!("r2-9: the seed's own ! run must be allow, got {d}"));
    }
    let (d, r) = probe(&e, &e.other, &seed);
    if d != "allow" {
        f.push(format!("r2-9: exact re-run must be allow, got {d} ({r})"));
    }
    let (d, r) = probe(&e, &e.proj, &next);
    println!("r2-9 generalised {next:?} => {d} ({r})");
    if d != "allow" {
        f.push(format!(
            "r2-9: adb push with another path arg must be allow after one ! run, got {d} ({r})"
        ));
    }
    finish(f);
}
