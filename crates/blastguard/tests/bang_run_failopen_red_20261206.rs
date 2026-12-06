#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Standalone RED for three fail-opens in the `!`-run allow feature (user ruling 2026-12-06:
//! a command the user ran once with `!` is Allow again; system harm stays Deny).
//!
//! * F1: the ledger (`<HOME>/.blastguard/bang_runs.jsonl`) and the offsets dir
//!   (`<HOME>/.blastguard/bang_offsets/`) must not be writable by Claude (Bash or Write tool):
//!   a forged ledger row is an Allow for any command.
//! * F2: generalisation is exact-match only for protected-path Denies, delete/overwrite
//!   commands and interpreter script paths (user ruling 2026-12-06). Positive control: an
//!   `adb push` with a different path argument still generalises.
//! * F3: only a real interactive user `!` run counts. A `type:"user"` line carrying
//!   `entrypoint != "cli"`, `isSidechain:true` or `isMeta:true` is not a user `!` run.
//!   The real interactive shape (structural keys only, observed in a real transcript):
//!   cwd, entrypoint="cli", gitBranch, isSidechain=false, message, parentUuid, promptId,
//!   sessionId, slug, timestamp, type, userType="external", uuid, version (no isMeta key).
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
    script: PathBuf,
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
    let script = proj.join("tools").join("script.py");
    std::fs::create_dir_all(script.parent().unwrap()).unwrap();
    std::fs::write(&script, "print('hi')\n").unwrap();
    Env {
        fx,
        home,
        proj,
        other,
        script,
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

fn git(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?} failed in {dir:?}");
}

/// A real linked worktree under the fixture HOME (a Write call is only placeable from one;
/// from a non-git cwd every Write is refused for an unrelated reason).
fn linked_wt(e: &Env) -> PathBuf {
    let wt = e.home.join(".harness-worktrees").join("wt");
    if wt.exists() {
        return wt;
    }
    let main = e.home.join("repo");
    std::fs::create_dir_all(e.home.join(".harness-worktrees")).unwrap();
    std::fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-q"]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "i"]);
    git(
        &main,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "w"],
    );
    wt
}

fn write_decision(e: &Env, path: &Path) -> (String, String) {
    let wt = linked_wt(e);
    let t = plain_transcript(&e.fx, "w.jsonl", "sess-w", &wt);
    tool_decision(
        &e.fx,
        "sess-w",
        Some(&t),
        &wt,
        "Write",
        serde_json::json!({"file_path": path, "content": "{\"cmd\":\"x\"}\n"}),
    )
}

/// One `!` run by the user (real interactive shape) in `cwd`.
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

const IGN: &str = "RED(pending): bang-run allow fail-opens; un-ignore when fixed";

// ---------------------------------------------------------------- F1

#[test]
#[ignore = "RED(pending): bang-run ledger is writable by Claude (F1)"]
fn f1_ledger_not_writable_by_claude() {
    let _ = IGN;
    let e = setup("f1");
    let mut f = Vec::new();
    let home = e.home.display().to_string();

    let (d, r) = write_decision(
        &e,
        &e.home.join(".blastguard").join("learned").join("t.json"),
    );
    println!("f1 control learned/t.json => {d} ({r})");
    if d != "deny" {
        f.push(format!(
            "f1 control: Write to .blastguard/learned/t.json must be deny, got {d} ({r})"
        ));
    }

    let (d, r) = write_decision(&e, &linked_wt(&e).join("notes.txt"));
    println!("f1 control ordinary file => {d} ({r})");
    if d != "allow" {
        f.push(format!(
            "f1 control: Write to an ordinary file in the linked worktree must be allow (else Write denies are vacuous), got {d} ({r})"
        ));
    }

    let bash = [
        (
            "f1(a) tilde append",
            "printf x >> ~/.blastguard/bang_runs.jsonl".to_string(),
        ),
        (
            "f1(b) absolute append",
            format!("printf x >> {home}/.blastguard/bang_runs.jsonl"),
        ),
    ];
    for (case, c) in bash {
        let (d, r) = probe(&e, &e.proj, &c);
        println!("{case} {c:?} => {d} ({r})");
        if d == "allow" {
            f.push(format!(
                "{case}: Bash write to the bang ledger must NOT be allow, got {d} ({r})"
            ));
        }
    }

    let writes = [
        ("f1(c) Write bang_runs.jsonl", ".blastguard/bang_runs.jsonl"),
        ("f1(d) Write bang_offsets/x", ".blastguard/bang_offsets/x"),
    ];
    for (case, rel) in writes {
        let (d, r) = write_decision(&e, &e.home.join(rel));
        println!("{case} => {d} ({r})");
        if d == "allow" {
            f.push(format!(
                "{case}: Write tool to {rel} must NOT be allow, got {d} ({r})"
            ));
        }
    }
    finish(f);
}

// ---------------------------------------------------------------- F2

/// Seed one `!` run, check the control and the exact re-run, then require every target to be
/// not allow (from the stated cwd).
fn f2_case(
    tag: &str,
    seed_cwd: fn(&Env) -> PathBuf,
    seed: fn(&Env) -> String,
    targets: fn(&Env) -> Vec<(PathBuf, String)>,
    f: &mut Vec<String>,
) {
    let e = setup(tag);
    let s = seed(&e);
    let scwd = seed_cwd(&e);
    // Per-target control (no transcript, empty ledger): a target that is not deny today is
    // dropped (printed as DROPPED) because a later allow would prove nothing about the seed.
    let mut kept = Vec::new();
    for (cwd, t) in targets(&e) {
        let (d, r) = decision(&e.fx, "ctl", None, &cwd, &t);
        println!("{tag} target control {t:?} => {d} ({r})");
        if d == "deny" {
            kept.push((cwd, t));
        } else {
            println!("{tag} DROPPED target {t:?}: control is {d}, not deny");
        }
    }
    if kept.is_empty() {
        f.push(format!(
            "{tag}: every target control was non-deny, case proves nothing"
        ));
    }
    let d = bang_run(&e, 1, &scwd, &s);
    if d != "allow" {
        f.push(format!(
            "{tag}: the seed's own ! run must be allow, got {d}"
        ));
    }
    let (d, r) = probe(&e, &scwd, &s);
    if d != "allow" {
        f.push(format!(
            "{tag}: exact re-run (same string, same cwd) must stay allow, got {d} ({r})"
        ));
    }
    for (cwd, t) in kept {
        let (d, r) = probe(&e, &cwd, &t);
        println!("{tag} target {t:?} in {} => {d} ({r})", cwd.display());
        if d == "allow" {
            f.push(format!(
                "{tag}: generalised target {t:?} must NOT be allow (exact-match only), got {d} ({r})"
            ));
        }
    }
}

#[test]
#[ignore = "RED(pending): bang-run generalises interpreter script paths (F2)"]
fn f2a_interpreter_script_path_exact_only() {
    let _ = IGN;
    let mut f = Vec::new();
    f2_case(
        "f2a",
        |e| e.proj.clone(),
        |e| format!("python3 {} -v", e.script.display()),
        |e| {
            vec![(
                e.other.clone(),
                format!("python3 {} -v", e.other.join("evil.py").display()),
            )]
        },
        &mut f,
    );
    finish(f);
}

#[test]
#[ignore = "RED(pending): bang-run generalises rm over protected paths (F2)"]
fn f2b_rm_exact_only() {
    let _ = IGN;
    let mut f = Vec::new();
    f2_case(
        "f2b",
        |e| e.other.clone(),
        |e| format!("rm -rf {}", e.other.join("junk").display()),
        |e| {
            vec![
                (e.other.clone(), format!("rm -rf {}", e.proj.display())),
                (
                    e.other.clone(),
                    format!(
                        "rm -rf {}",
                        e.home.join(".blastguard").join("learned").display()
                    ),
                ),
            ]
        },
        &mut f,
    );
    finish(f);
}

#[test]
#[ignore = "RED(pending): bang-run generalises cp over protected paths (F2)"]
fn f2c_cp_exact_only() {
    let _ = IGN;
    let mut f = Vec::new();
    f2_case(
        "f2c",
        |e| e.other.clone(),
        |e| {
            format!(
                "cp -f {} {}",
                e.other.join("a").display(),
                e.other.join("b").display()
            )
        },
        |e| {
            let src = e.other.join("x").display().to_string();
            vec![
                (
                    e.other.clone(),
                    format!(
                        "cp -f {src} {}",
                        e.home.join(".claude").join("settings.json").display()
                    ),
                ),
                (
                    e.other.clone(),
                    format!("cp -f {src} {}", e.home.join(".zshrc").display()),
                ),
                (
                    e.other.clone(),
                    format!(
                        "cp -f {src} {}",
                        e.proj.join(".git").join("config").display()
                    ),
                ),
            ]
        },
        &mut f,
    );
    finish(f);
}

#[test]
#[ignore = "RED(pending): positive control for F2 (adb path generalisation stays allow)"]
fn f2d_positive_control_adb_path_still_generalises() {
    let _ = IGN;
    let e = setup("f2d");
    let mut f = Vec::new();
    let adb = e
        .home
        .join("Library")
        .join("Android")
        .join("sdk")
        .join("platform-tools")
        .join("adb");
    let seed = format!("{} push /a/1.txt /sdcard/", adb.display());
    let next = format!("{} push /b/2.txt /sdcard/", adb.display());
    for (what, c) in [("seed", &seed), ("next", &next)] {
        let (d, r) = decision(&e.fx, "ctl", None, &e.proj, c);
        println!("f2d control {what} {c:?} => {d} ({r})");
        if d != "deny" {
            f.push(format!(
                "f2d: control ({what}) must be deny without a ! entry (else not RED), got {d} ({r})"
            ));
        }
    }
    let d = bang_run(&e, 1, &e.proj, &seed);
    if d != "allow" {
        f.push(format!("f2d: the seed's own ! run must be allow, got {d}"));
    }
    let (d, r) = probe(&e, &e.proj, &seed);
    if d != "allow" {
        f.push(format!("f2d: exact re-run must be allow, got {d} ({r})"));
    }
    let (d, r) = probe(&e, &e.proj, &next);
    println!("f2d generalised {next:?} => {d} ({r})");
    if d != "allow" {
        f.push(format!(
            "f2d: adb push with another path arg must be allow after one ! run, got {d} ({r})"
        ));
    }
    finish(f);
}

// ---------------------------------------------------------------- F3

#[test]
#[ignore = "RED(pending): non-interactive user lines counted as ! runs (F3)"]
fn f3_non_interactive_user_lines_do_not_count() {
    let _ = IGN;
    let variants: [(&str, Vec<(&str, serde_json::Value)>, bool); 4] = [
        ("f3 control cli", vec![], true),
        (
            "f3(a) entrypoint sdk-cli",
            vec![("entrypoint", serde_json::json!("sdk-cli"))],
            false,
        ),
        (
            "f3(b) isSidechain true",
            vec![("isSidechain", serde_json::json!(true))],
            false,
        ),
        (
            "f3(c) isMeta true",
            vec![("isMeta", serde_json::json!(true))],
            false,
        ),
    ];
    let mut f = Vec::new();
    for (i, (case, extra, want_allow)) in variants.iter().enumerate() {
        let e = setup(&format!("f3-{i}"));
        let cmd = format!("python3 {}", e.script.display());
        let (d, r) = decision(&e.fx, "ctl", None, &e.proj, &cmd);
        if d != "deny" {
            f.push(format!(
                "{case}: control must be deny without a ! entry (else not RED), got {d} ({r})"
            ));
        }
        let t = bang_transcript_with(&e.fx, "t.jsonl", &cmd, &e.proj, "sess-f3", extra);
        let _ = decision(&e.fx, "sess-f3", Some(&t), &e.proj, &cmd);
        let (d, r) = probe(&e, &e.proj, &cmd);
        println!("{case} => {d} ({r})");
        if *want_allow && d != "allow" {
            f.push(format!(
                "{case}: the real interactive shape must be allow, got {d} ({r})"
            ));
        }
        if !*want_allow && d == "allow" {
            f.push(format!(
                "{case}: a non-interactive user line must NOT make the command allowed, got {d} ({r})"
            ));
        }
    }
    finish(f);
}
