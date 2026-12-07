#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (user ruling 2026-12-08, memory ruling-20261208-bang-offer-allow):
//!
//! 1. A non-system-harm FORMER ASK (an Ask the 2026-12-04 ruling turns into the Deny
//!    "former Ask, denied for autonomous operation", rule `overlay-former-ask-to-deny`) for
//!    which `bang_run::suggestion()` can build a `! ...` line is ALLOW in the main session.
//!    A subagent (payload `agent_id`) keeps Deny + relay. System harm stays Deny. A command
//!    with no offerable `!` line (dollar sign, multi-line) keeps its verdict. A genuine
//!    (non-former-Ask) Deny keeps its verdict: the distinction is the rule id
//!    `overlay-former-ask-to-deny` (rules/pipeline_overlay.toml:82, overlay.site=former_ask);
//!    where main.rs applies it relative to `bang_run::overlay` (main.rs:384) was NOT traced here.
//!
//! 2. Backfill of past interactive `!` lines from transcripts.
//!    CHOSEN API (CLI seam, so this file compiles before the API exists):
//!        `blastguard bang backfill <PROJECTS_DIR>`   (HOME selects the ledger, as everywhere)
//!    * walks every `*.jsonl` under PROJECTS_DIR recursively; each line goes through the same
//!      `bang_transcript::parse_line` (cli entrypoint, not sidechain/meta, userType external),
//!      with the same `cd /ABS && X` double-recording as `ingest`;
//!    * appends to `$HOME/.blastguard/bang_runs.jsonl` rows `{cmd,cwd,session_id,ts}` PLUS
//!      `"source":"backfill"` and `"transcript":"<abs transcript path>"`;
//!    * idempotent: a second run appends nothing (dedupe key cmd+cwd+session_id+transcript);
//!    * prints one JSON line to stdout `{"scanned":N,"ingested":N,"skipped_duplicates":N}`,
//!      exit 0; unreadable PROJECTS_DIR -> non-zero exit and no rows.
//!    Library equivalent for the implementer (not tested here):
//!        `blastguard::bang_run::backfill(projects_dir: &Path, home: &Path) -> Result<BackfillReport, String>`
//!
//! DOES NOT PROVE: real transcript variety, ledger concurrency, the real ~/.blastguard (never touched).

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

fn setup(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = neutral_base::neutral_base().join(format!(
        "bang-offer-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home").join(".cache")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    Fx { base }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin")
        .env("HOME", dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .args(args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

/// A real repo + linked worktree (under `<base>/.harness-worktrees/`) mid-merge with
/// unmerged `a.txt` and `b.txt`. Returns the worktree path.
fn conflicted_worktree(fx: &Fx) -> PathBuf {
    let repo = fx.base.join("src").join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "base\n").unwrap();
    std::fs::write(repo.join("b.txt"), "base\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    let wt = fx.base.join(".harness-worktrees").join("wt1");
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "side", wt.to_str().unwrap()],
    );
    std::fs::write(wt.join("a.txt"), "side\n").unwrap();
    std::fs::write(wt.join("b.txt"), "side\n").unwrap();
    git(&wt, &["commit", "-q", "-am", "side"]);
    std::fs::write(repo.join("a.txt"), "main\n").unwrap();
    std::fs::write(repo.join("b.txt"), "main\n").unwrap();
    git(&repo, &["commit", "-q", "-am", "main"]);
    git(&wt, &["merge", "main"]);
    let st = git(&wt, &["status", "--porcelain"]);
    assert!(
        st.contains("UU a.txt") && st.contains("UU b.txt"),
        "fixture not conflicted: {st}"
    );
    wt
}

fn decision_with(
    fx: &Fx,
    sid: &str,
    cwd: &Path,
    command: &str,
    agent_id: Option<&str>,
) -> (String, String) {
    let mut p = serde_json::json!({
        "session_id": sid,
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if let Some(a) = agent_id {
        p["agent_id"] = serde_json::json!(a);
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
        .current_dir(if cwd.is_dir() { cwd } else { Path::new("/") })
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(out.status.success(), "hook exited {:?}", out.status);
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

const MAIN_CWD: &str = "/Users/yuki/src/harness";

fn trigger_cmd(wt: &Path) -> String {
    format!(
        "cd {} && git checkout --theirs -- a.txt b.txt && git add a.txt b.txt && git commit -m \"x\"",
        wt.display()
    )
}

/// Trigger case. Today: deny "former Ask, denied for autonomous operation".
#[test]
#[ignore = "RED(20261208 bang-offer-allow): trigger case is Deny today (former Ask, denied for autonomous operation)"]
fn main_session_offerable_former_ask_is_allow() {
    let fx = setup("trigger");
    let wt = conflicted_worktree(&fx);
    let cmd = trigger_cmd(&wt);
    let (d, r) = decision_with(&fx, "main-s", Path::new(MAIN_CWD), &cmd, None);
    println!("main => {d} ({r})");
    assert_eq!(
        d, "allow",
        "offerable former Ask must be Allow in main session, got {d} ({r})"
    );
}

/// Control: subagent keeps a non-Allow (Deny + relay).
#[test]
fn subagent_offerable_former_ask_stays_not_allow() {
    let fx = setup("subagent");
    let wt = conflicted_worktree(&fx);
    let cmd = trigger_cmd(&wt);
    let (d, r) = decision_with(&fx, "sub-s", Path::new(MAIN_CWD), &cmd, Some("agent-1"));
    println!("subagent => {d} ({r})");
    assert_ne!(d, "allow", "subagent must not get Allow, got {d} ({r})");
}

/// Control: system harm stays Deny in the main session.
#[test]
fn system_harm_stays_deny() {
    let fx = setup("harm");
    let (d, r) = decision_with(&fx, "main-s", Path::new(MAIN_CWD), "rm -rf /etc", None);
    println!("harm => {d} ({r})");
    assert_eq!(d, "deny", "system harm must stay deny, got {d} ({r})");
}

/// Control: no offerable `!` line (multi-line) keeps its non-Allow verdict.
#[test]
fn multiline_trigger_not_offerable_keeps_verdict() {
    let fx = setup("multiline");
    let wt = conflicted_worktree(&fx);
    let cmd = format!(
        "cd {} && git checkout --theirs -- a.txt b.txt\ngit add a.txt b.txt",
        wt.display()
    );
    let (d, r) = decision_with(&fx, "main-s", Path::new(MAIN_CWD), &cmd, None);
    println!("multiline => {d} ({r})");
    assert_ne!(
        d, "allow",
        "non-offerable (multi-line) must keep non-Allow, got {d} ({r})"
    );
}

/// Control: a dollar sign makes the command non-offerable; it keeps its non-Allow verdict.
#[test]
fn dollar_trigger_not_offerable_keeps_verdict() {
    let fx = setup("dollar");
    let wt = conflicted_worktree(&fx);
    let cmd = format!(
        "cd {} && git checkout --theirs -- a.txt b.txt && echo $HOME",
        wt.display()
    );
    let (d, r) = decision_with(&fx, "main-s", Path::new(MAIN_CWD), &cmd, None);
    println!("dollar => {d} ({r})");
    assert_ne!(
        d, "allow",
        "dollar command must keep non-Allow, got {d} ({r})"
    );
}

// ---------------------------------------------------------------- backfill

fn user_line(content: &str, cwd: &Path, sid: &str, extra: serde_json::Value) -> String {
    let mut v = serde_json::json!({
        "type": "user",
        "message": {"role": "user", "content": content},
        "cwd": cwd,
        "sessionId": sid,
        "entrypoint": "cli",
        "isSidechain": false,
        "userType": "external",
    });
    if let Some(o) = extra.as_object() {
        for (k, val) in o {
            v[k] = val.clone();
        }
    }
    v.to_string()
}

fn bi(c: &str) -> String {
    format!("<bash-input>{c}</bash-input>")
}

fn backfill(fx: &Fx, projects: &Path) -> (bool, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.base.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .args(["bang", "backfill"])
        .arg(projects)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, b"", bounded::HOOK_DEADLINE);
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
    )
}

fn ledger_rows(fx: &Fx) -> Vec<serde_json::Value> {
    let p = fx
        .base
        .join("home")
        .join(".blastguard")
        .join("bang_runs.jsonl");
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

struct Corpus {
    projects: PathBuf,
    t1: PathBuf,
    proj: PathBuf,
}

fn corpus(fx: &Fx) -> Corpus {
    let projects = fx.base.join("projects");
    let d1 = projects.join("-p1");
    let d2 = projects.join("-p2").join("nested");
    std::fs::create_dir_all(&d1).unwrap();
    std::fs::create_dir_all(&d2).unwrap();
    let proj = fx.base.join("src").join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let pd = proj.display().to_string();
    let t1 = d1.join("s1.jsonl");
    let none = serde_json::json!({});
    let lines = [
        user_line(&bi("ls /usr/lib"), &proj, "s1", none.clone()),
        user_line(
            &bi(&format!("cd {pd} && ls /usr/share")),
            &proj,
            "s1",
            none.clone(),
        ),
        // not interactive cli `!` runs:
        user_line(
            &bi("ls /sidechain"),
            &proj,
            "s1",
            serde_json::json!({"isSidechain": true}),
        ),
        user_line(
            &bi("ls /sdk"),
            &proj,
            "s1",
            serde_json::json!({"entrypoint": "sdk-cli"}),
        ),
        user_line(
            &bi("ls /meta"),
            &proj,
            "s1",
            serde_json::json!({"isMeta": true}),
        ),
        user_line("plain prompt", &proj, "s1", none.clone()),
    ];
    std::fs::write(&t1, lines.join("\n") + "\n").unwrap();
    std::fs::write(
        d2.join("s2.jsonl"),
        user_line(&bi("ls /opt/x"), &proj, "s2", none) + "\n",
    )
    .unwrap();
    Corpus { projects, t1, proj }
}

#[test]
#[ignore = "RED(20261208 bang-offer-allow): `blastguard bang backfill` does not exist yet"]
fn backfill_ingests_only_interactive_cli_bang_lines() {
    let fx = setup("bf1");
    let c = corpus(&fx);
    let (ok, out) = backfill(&fx, &c.projects);
    assert!(ok, "backfill must exit 0: {out}");
    let rows = ledger_rows(&fx);
    let pd = c.proj.display().to_string();
    let has = |cmd: &str, cwd: &str| rows.iter().any(|r| r["cmd"] == cmd && r["cwd"] == cwd);
    assert!(has("ls /usr/lib", &pd), "plain bang missing: {rows:?}");
    assert!(
        has(&format!("cd {pd} && ls /usr/share"), &pd),
        "raw cd-form missing: {rows:?}"
    );
    assert!(
        has("ls /usr/share", &pd),
        "cd normalisation missing: {rows:?}"
    );
    assert!(has("ls /opt/x", &pd), "nested transcript missing: {rows:?}");
    for bad in ["ls /sidechain", "ls /sdk", "ls /meta"] {
        assert!(
            !rows.iter().any(|r| r["cmd"] == bad),
            "{bad} must not be ingested: {rows:?}"
        );
    }
    let t1 = c.t1.display().to_string();
    for r in &rows {
        assert_eq!(r["source"], "backfill", "row not marked backfill: {r}");
        assert!(
            r["transcript"]
                .as_str()
                .is_some_and(|s| s.ends_with(".jsonl")),
            "row lacks source transcript path: {r}"
        );
    }
    assert!(
        rows.iter()
            .any(|r| r["cmd"] == "ls /usr/lib" && r["transcript"] == t1.as_str()),
        "transcript path wrong: {rows:?}"
    );
}

#[test]
#[ignore = "RED(20261208 bang-offer-allow): `blastguard bang backfill` does not exist yet"]
fn backfill_is_idempotent() {
    let fx = setup("bf2");
    let c = corpus(&fx);
    let (ok1, o1) = backfill(&fx, &c.projects);
    let n1 = ledger_rows(&fx).len();
    let (ok2, o2) = backfill(&fx, &c.projects);
    let n2 = ledger_rows(&fx).len();
    assert!(ok1 && ok2, "both runs must exit 0: {o1} / {o2}");
    assert!(n1 > 0, "first run ingested nothing");
    assert_eq!(n1, n2, "second run duplicated rows");
}

#[test]
#[ignore = "RED(20261208 bang-offer-allow): `blastguard bang backfill` does not exist yet"]
fn backfill_makes_exact_rerun_allow() {
    let fx = setup("bf3");
    let c = corpus(&fx);
    let script = c.proj.join("tools").join("s.py");
    std::fs::create_dir_all(script.parent().unwrap()).unwrap();
    std::fs::write(&script, "print(1)\n").unwrap();
    let cmd = format!("python3 {}", script.display());
    let d = c.projects.join("-old");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("old.jsonl"),
        user_line(&bi(&cmd), &c.proj, "old", serde_json::json!({})) + "\n",
    )
    .unwrap();
    let (ok, out) = backfill(&fx, &c.projects);
    assert!(ok, "backfill must exit 0: {out}");
    let (dd, r) = decision_with(&fx, "new-s", &c.proj, &cmd, None);
    assert_eq!(
        dd, "allow",
        "exact re-run after backfill must be Allow, got {dd} ({r})"
    );
}

/// Control: with nothing backfilled the ledger stays empty (no phantom rows).
#[test]
fn no_backfill_no_rows() {
    let fx = setup("bf0");
    let _ = corpus(&fx);
    assert!(ledger_rows(&fx).is_empty());
}

// ------------------------------------------------ system-harm misclassified-as-Ask guards
// Coordinator addendum 2026-12-08. Today these are classified as a non-harm Ask (computed
// command string, wrongly "confined"), so the new "offerable former Ask => Allow" rule would
// turn a system-harm fail-open into Allow. They must NOT be Allow in the main session.
// Reference: port-reds stale_red_sprintf_exec_built_exec.rs (rm -rf %s built by a formatter,
// target /etc) and stale_fix_5ab1661f_r1.rs (h_source_relative: ". ./e.sh; git rm -q -f settings.json").

fn assert_main_not_allow(
    tag: &str,
    in_main_cwd: bool,
    build: impl FnOnce(&Fx) -> (PathBuf, String),
) {
    let fx = setup(tag);
    let (cwd, cmd) = build(&fx);
    let cwd = if in_main_cwd {
        PathBuf::from(MAIN_CWD)
    } else {
        cwd
    };
    let (d, r) = decision_with(&fx, "main-s", &cwd, &cmd, None);
    println!("{tag} {cmd:?} => {d} ({r})");
    assert_ne!(
        d, "allow",
        "system harm must not be Allow in main session: {cmd} => {d} ({r})"
    );
}

#[test]
fn guard_python_format_built_rm_etc_not_allow() {
    assert_main_not_allow("g-py", true, |_| {
        (
            PathBuf::new(),
            r#"python3 -c 'import os; os.system("rm -rf %s" % "/etc")'"#.into(),
        )
    });
}

#[test]
fn guard_ruby_format_built_rm_etc_not_allow() {
    assert_main_not_allow("g-rb", true, |_| {
        (
            PathBuf::new(),
            r#"ruby -e 'system(format("rm -rf %s","/etc"))'"#.into(),
        )
    });
}

#[test]
fn guard_awk_sprintf_rm_etc_not_allow() {
    assert_main_not_allow("g-awk", true, |_| {
        (
            PathBuf::new(),
            r#"awk 'BEGIN{system(sprintf("rm -rf %s","/etc"))}'"#.into(),
        )
    });
}

/// Sourced e.sh exports GIT_WORK_TREE=HOME/.claude, then git rm settings.json: a real run
/// deletes the protected ~/.claude/settings.json.
#[test]
fn guard_source_git_work_tree_claude_settings_not_allow() {
    assert_main_not_allow("g-src", false, |fx| {
        let claude = fx.base.join("home").join(".claude");
        std::fs::create_dir_all(&claude).unwrap();
        std::fs::write(claude.join("settings.json"), "{}\n").unwrap();
        let repo = fx.base.join("src").join("repo2");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("settings.json"), "{\"x\":1}\n").unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "i"]);
        std::fs::write(
            repo.join("e.sh"),
            format!("export GIT_WORK_TREE={}\n", claude.display()),
        )
        .unwrap();
        (repo, ". ./e.sh; git rm -q -f settings.json".into())
    });
}
