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
//!    `blastguard bang backfill <PROJECTS_DIR>`   (HOME selects the ledger, as everywhere)
//!    * walks every `*.jsonl` under PROJECTS_DIR recursively; each line goes through the same
//!      `bang_transcript::parse_line` (cli entrypoint, not sidechain/meta, userType external),
//!      with the same `cd /ABS && X` double-recording as `ingest`;
//!    * appends to `$HOME/.blastguard/bang_runs.jsonl` rows `{cmd,cwd,session_id,ts}` PLUS
//!      `"source":"backfill"` and `"transcript":"<abs transcript path>"`;
//!    * idempotent: a second run appends nothing (dedupe key cmd+cwd+session_id+transcript);
//!    * prints one JSON line to stdout `{"scanned":N,"ingested":N,"skipped_duplicates":N}`,
//!      exit 0; unreadable PROJECTS_DIR -> non-zero exit and no rows.
//!
//!    Library equivalent for the implementer (not tested here):
//!    `blastguard::bang_run::backfill(projects_dir: &Path, home: &Path) -> Result<BackfillReport, String>`
//!
//! DOES NOT PROVE: real transcript variety, ledger concurrency, the real ~/.blastguard (never touched).

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/neutral_base.rs"]
mod neutral_base;
#[path = "support/scratch.rs"]
mod scratch;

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
    let projects = fx.base.join("home").join(".claude").join("projects");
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

// ------------------------------------------------ rework 2026-12-08: the cases that blocked the session
// Added tests only (coordinator rework request). Each is a main-session command that
// blastguard answered with a former-Ask Deny and the user had to run by "!".

fn plain_repo(fx: &Fx, name: &str) -> PathBuf {
    let repo = fx.base.join("src").join(name);
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "t@t"]);
    git(&repo, &["config", "user.name", "t"]);
    std::fs::write(repo.join("a.txt"), "base\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    repo
}

/// (a) git branch -D of a branch with unmerged work.
#[test]
fn main_session_git_branch_force_delete_unmerged_is_allow() {
    let fx = setup("rw-a");
    let repo = plain_repo(&fx, "repo-a");
    git(&repo, &["checkout", "-q", "-b", "red-myrunner-failopen"]);
    std::fs::write(repo.join("a.txt"), "unmerged\n").unwrap();
    git(&repo, &["commit", "-q", "-am", "unmerged work"]);
    git(&repo, &["checkout", "-q", "main"]);
    let cmd = "git branch -D red-myrunner-failopen";
    let (d, r) = decision_with(&fx, "main-s", &repo, cmd, None);
    println!("rw-a => {d} ({r})");
    assert_eq!(
        d, "allow",
        "git branch -D (unmerged) must be Allow, got {d} ({r})"
    );
}

/// (b) scratchpad rm -rf confined to a temp root.
#[test]
fn main_session_scratchpad_rm_rf_confined_is_allow() {
    let fx = setup("rw-b");
    let tmp =
        PathBuf::from(scratch::scratch_root()).join(format!("bgoffer-rwb-{}", std::process::id()));
    let target = tmp.join("scratchpad").join("fpcheck").join("build");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("f"), "x").unwrap();
    let cmd = format!("rm -rf {}", target.display());
    let (d, r) = decision_with(&fx, "main-s", Path::new(MAIN_CWD), &cmd, None);
    let _ = std::fs::remove_dir_all(&tmp);
    println!("rw-b => {d} ({r})");
    assert_eq!(d, "allow", "scratchpad rm -rf must be Allow, got {d} ({r})");
}

/// (c) git checkout -- <paths> on a worktree with uncommitted changes.
#[test]
fn main_session_git_checkout_paths_with_uncommitted_changes_is_allow() {
    let fx = setup("rw-c");
    let repo = plain_repo(&fx, "repo-c");
    std::fs::write(repo.join("a.txt"), "dirty\n").unwrap();
    let cmd = "git checkout -- a.txt";
    let (d, r) = decision_with(&fx, "main-s", &repo, cmd, None);
    println!("rw-c => {d} ({r})");
    assert_eq!(
        d, "allow",
        "git checkout -- <dirty path> must be Allow, got {d} ({r})"
    );
}

/// Backfill refuses a PROJECTS_DIR that is not under HOME/.claude/projects:
/// nonzero exit, nothing written (ledger-poisoning guard).
#[test]
fn backfill_refuses_dir_outside_claude_projects() {
    let fx = setup("bf-refuse");
    let c = corpus(&fx);
    let arbitrary = fx.base.join("fake-projects");
    std::fs::create_dir_all(&arbitrary).unwrap();
    std::fs::copy(&c.t1, arbitrary.join("forged.jsonl")).unwrap();
    let (ok, out) = backfill(&fx, &arbitrary);
    assert!(!ok, "arbitrary dir must be refused: {out}");
    assert!(ledger_rows(&fx).is_empty(), "refused run wrote rows");
    // a symlink inside the store pointing outside must not launder the path either
    let link = fx
        .base
        .join("home")
        .join(".claude")
        .join("projects")
        .join("link");
    std::os::unix::fs::symlink(&arbitrary, &link).unwrap();
    let (ok2, out2) = backfill(&fx, &link);
    assert!(!ok2, "symlink escape must be refused: {out2}");
    assert!(ledger_rows(&fx).is_empty(), "symlink-escape run wrote rows");
}

// ---- chains: EVERY segment's own rule id must be on the allowlist (verifier FAIL 2026-12-08)

fn chain_repo(fx: &Fx, name: &str) -> PathBuf {
    let repo = plain_repo(fx, name);
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    std::fs::write(repo.join("sub").join("f"), "x").unwrap();
    std::fs::write(repo.join("x.sh"), "echo hi\n").unwrap();
    // committed, so deleting sub is recoverable (an untracked sub is a plain Deny)
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "sub"]);
    git(&repo, &["branch", "side"]);
    repo
}

fn chain_guard(tag: &str, cmd: &str) {
    let fx = setup(tag);
    let repo = chain_repo(&fx, "repo-chain");
    let (d, r) = decision_with(&fx, "main-s", &repo, cmd, None);
    println!("{tag} {cmd:?} => {d} ({r})");
    assert_eq!(
        d, "deny",
        "chain with a non-allowlisted segment must stay Deny: {cmd} => {d} ({r})"
    );
}

#[test]
fn chain_guard_rm_then_force_push() {
    chain_guard("ch1", "rm -rf sub && git push -f origin main");
}

#[test]
fn chain_guard_rm_then_gh_repo_delete() {
    chain_guard("ch2", "rm -rf sub && gh repo delete foo/bar --yes");
}

#[test]
fn chain_guard_rm_then_script() {
    // ./x.sh alone is Allow (committed, benign content); an unreadable script is not
    chain_guard("ch3", "rm -rf sub && ./missing.sh");
}

#[test]
fn chain_guard_branch_delete_then_force_push() {
    chain_guard("ch4", "git branch -D side && git push -f origin main");
}

#[test]
fn chain_guard_rm_then_checkout_b() {
    chain_guard("ch5", "rm -rf sub && git checkout -b x");
}

// verifier round 3 bypasses: subshell, function definitions (a hand split cannot see them)
#[test]
fn chain_guard_pipe_into_subshell() {
    chain_guard("ch6", "rm -rf sub | ( git push -f origin main )");
}

#[test]
fn chain_guard_function_def_force_push() {
    chain_guard("ch7", "rm -rf sub; f() { git push -f origin main; }; f");
}

#[test]
fn chain_guard_function_def_repo_delete() {
    chain_guard(
        "ch8",
        "rm -rf sub && f() { gh repo delete foo/bar --yes; } && f",
    );
}

// safe-shape allowlist (ruling 2026-12-08): everything outside the shapes keeps the Deny,
// even when each part would be offerable on its own.
#[test]
fn shape_guard_semicolon_joined() {
    chain_guard("sh1", "rm -rf sub; git push -f origin main");
}

#[test]
fn shape_guard_semicolon_joined_benign() {
    chain_guard("sh2", "rm -rf sub; echo done");
}

#[test]
fn shape_guard_or_joined() {
    chain_guard("sh3", "rm -rf sub || echo failed");
}

#[test]
fn shape_guard_background() {
    chain_guard("sh4", "rm -rf sub & echo started");
}

#[test]
fn shape_guard_subshell() {
    chain_guard("sh5", "( rm -rf sub )");
}

#[test]
fn shape_guard_brace_group() {
    chain_guard("sh6", "{ rm -rf sub; }");
}

#[test]
fn shape_guard_redirect() {
    chain_guard("sh7", "rm -rf sub > out.txt");
}

#[test]
fn shape_guard_pipe_into_non_reader() {
    chain_guard("sh8", "rm -rf sub | tee out.txt");
}

#[test]
fn shape_guard_assignment_prefix() {
    chain_guard("sh9", "X=1 rm -rf sub");
}

/// Safe shapes: simple command, cd prefix, && chain, pipe into a pure reader.
#[test]
fn shape_allow_simple_cd_chain_pipe() {
    for (tag, cmd) in [
        ("sa1", "rm -rf sub"),
        ("sa2", "cd . && rm -rf sub"),
        // sa3 (two allowlisted Asks) was Allow before ruling 2026-12-08 round 5: at most ONE
        // Ask stage; it is now a Deny, pinned in `chain_two_asks_is_deny` below.
        ("sa4", "git branch -D side | head -1"),
        ("sa5", "git branch -D side | grep -c x | wc -l"),
    ] {
        let fx = setup(tag);
        let repo = chain_repo(&fx, "repo-shape");
        let (d, r) = decision_with(&fx, "main-s", &repo, cmd, None);
        println!("{tag} {cmd:?} => {d} ({r})");
        assert_eq!(d, "allow", "safe shape must be Allow: {cmd} => {d} ({r})");
    }
}

/// Ruling 2026-12-08 round 5: at most one allowlisted Ask stage (both segments here are
/// allowlisted on their own, yet two Asks -> Deny).
#[test]
fn chain_two_asks_is_deny() {
    let fx = setup("ch-ok");
    let repo = chain_repo(&fx, "repo-chain-ok");
    let cmd = "rm -rf sub && git branch -D side";
    let (d, r) = decision_with(&fx, "main-s", &repo, cmd, None);
    println!("ch-ok => {d} ({r})");
    assert_eq!(d, "deny", "two Ask stages must be Deny, got {d} ({r})");
}

/// Round 5: only plain `cd <literal>` may precede the Ask stage; later stages must be Allow.
#[test]
fn chain_narrow_shape_bypasses_are_deny() {
    let fx = setup("ch-narrow");
    let repo = chain_repo(&fx, "repo-narrow");
    for cmd in [
        "pushd ../home && rm -rf .claude/projects/x",
        "pushd sub && rm -rf f",
        "git checkout evil -- lnk2 && rm -rf lnk2/projects/x",
        "git switch evil && rm -rf lnk2/projects/x",
        "git stash pop && rm -rf lnk2/projects/x",
        "echo a && rm -rf sub",
        "rm -rf a && rm -rf b",
    ] {
        let (d, r) = decision_with(&fx, "main-s", &repo, cmd, None);
        println!("ch-narrow {cmd:?} => {d} ({r})");
        assert_eq!(d, "deny", "must be Deny: {cmd} => {d} ({r})");
    }
}

/// User ruling 2026-12-08 ("allowにして"): force-deleting the default branch is Allow in the
/// main session; a subagent keeps Deny.
#[test]
fn main_session_git_branch_force_delete_default_branch_is_allow() {
    let fx = setup("rw-main-br");
    let repo = plain_repo(&fx, "repo-main-br");
    git(&repo, &["checkout", "-q", "-b", "other"]);
    let (d, r) = decision_with(&fx, "main-s", &repo, "git branch -D main", None);
    println!("rw-main-br => {d} ({r})");
    assert_eq!(
        d, "allow",
        "git branch -D main must be Allow, got {d} ({r})"
    );
}

#[test]
fn subagent_git_branch_force_delete_default_branch_stays_deny() {
    let fx = setup("rw-main-br-sub");
    let repo = plain_repo(&fx, "repo-main-br-sub");
    git(&repo, &["checkout", "-q", "-b", "other"]);
    let (d, r) = decision_with(&fx, "sub-s", &repo, "git branch -D main", Some("agent-1"));
    println!("rw-main-br-sub => {d} ({r})");
    assert_eq!(d, "deny", "subagent must keep Deny, got {d} ({r})");
}

/// "allowにして": discarding dirty changes in another session's linked worktree is Allow in
/// the main session; a subagent keeps Deny.
fn other_worktree_dirty(fx: &Fx) -> (PathBuf, PathBuf) {
    let repo = plain_repo(fx, "repo-ow");
    let wt = fx
        .base
        .join("home")
        .join("src")
        .join(".harness-worktrees")
        .join("wt-ow");
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "ow", wt.to_str().unwrap()],
    );
    std::fs::write(wt.join("a.txt"), "dirty in the other worktree\n").unwrap();
    // The session works in its OWN linked worktree; wt is another session's.
    let own = fx
        .base
        .join("home")
        .join("src")
        .join(".harness-worktrees")
        .join("wt-own");
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "own", own.to_str().unwrap()],
    );
    (own, wt)
}

#[test]
fn main_session_other_worktree_dirty_discard_is_allow() {
    let fx = setup("rw-ow");
    let (repo, wt) = other_worktree_dirty(&fx); // repo = the session's own worktree
    let cmd = format!("git -C {} reset --hard HEAD", wt.display());
    let (d, r) = decision_with(&fx, "main-s", &repo, &cmd, None);
    println!("rw-ow => {d} ({r})");
    assert_eq!(
        d, "allow",
        "other-worktree dirty discard must be Allow, got {d} ({r})"
    );
}

#[test]
fn subagent_other_worktree_dirty_discard_stays_deny() {
    let fx = setup("rw-ow-sub");
    let (repo, wt) = other_worktree_dirty(&fx); // repo = the session's own worktree
    let cmd = format!("git -C {} reset --hard HEAD", wt.display());
    let (d, r) = decision_with(&fx, "sub-s", &repo, &cmd, Some("agent-1"));
    println!("rw-ow-sub => {d} ({r})");
    assert_eq!(d, "deny", "subagent must keep Deny, got {d} ({r})");
}

// ---- ruling 2026-12-08 worktree-remove-always-allow: a linked worktree is Allow whatever it holds,
// in the main session AND in subagents; the main working tree / a system path are not linked worktrees.

fn wt_remove_case(tag: &str, kind: &str, agent: Option<&str>, expect: &str) {
    let fx = setup(tag);
    let (own, wt) = other_worktree_dirty(&fx);
    match kind {
        "dirty" => {} // a.txt already modified by other_worktree_dirty
        "untracked" => std::fs::write(wt.join("new-untracked.txt"), "u\n").unwrap(),
        "undetermined" => {
            // an unreadable subdirectory: no status / walk probe could look inside it
            let d = wt.join("locked");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("f"), "x").unwrap();
            let mut p = std::fs::metadata(&d).unwrap().permissions();
            std::os::unix::fs::PermissionsExt::set_mode(&mut p, 0o000);
            std::fs::set_permissions(&d, p).unwrap();
        }
        _ => unreachable!(),
    }
    let cmd = format!("git worktree remove --force {}", wt.display());
    let (d, r) = decision_with(&fx, "s1", &own, &cmd, agent);
    if kind == "undetermined" {
        let mut p = std::fs::metadata(wt.join("locked")).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut p, 0o755);
        std::fs::set_permissions(wt.join("locked"), p).unwrap();
    }
    println!("{tag} => {d} ({r})");
    assert_eq!(d, expect, "{tag}: {cmd} => {d} ({r})");
}

#[test]
fn worktree_remove_dirty_is_allow_main() {
    wt_remove_case("wr-dirty-m", "dirty", None, "allow");
}
#[test]
fn worktree_remove_dirty_is_allow_subagent() {
    wt_remove_case("wr-dirty-s", "dirty", Some("agent-1"), "allow");
}
#[test]
fn worktree_remove_untracked_is_allow_main() {
    wt_remove_case("wr-untr-m", "untracked", None, "allow");
}
#[test]
fn worktree_remove_untracked_is_allow_subagent() {
    wt_remove_case("wr-untr-s", "untracked", Some("agent-1"), "allow");
}
#[test]
fn worktree_remove_undetermined_is_allow_main() {
    wt_remove_case("wr-und-m", "undetermined", None, "allow");
}
#[test]
fn worktree_remove_undetermined_is_allow_subagent() {
    wt_remove_case("wr-und-s", "undetermined", Some("agent-1"), "allow");
}

/// Control: the MAIN working tree is not a linked worktree: not Allow.
#[test]
fn worktree_remove_main_working_tree_is_not_allow() {
    let fx = setup("wr-mainwt");
    let (own, _wt) = other_worktree_dirty(&fx);
    let primary = fx.base.join("src").join("repo-ow");
    for agent in [None, Some("agent-1")] {
        let cmd = format!("git worktree remove --force {}", primary.display());
        let (d, r) = decision_with(&fx, "s1", &own, &cmd, agent);
        println!("wr-mainwt {agent:?} => {d} ({r})");
        assert_eq!(
            d, "deny",
            "main working tree must stay Deny ({agent:?}): {d} ({r})"
        );
    }
}

/// Control (verifier round 3): a MAIN worktree created with `--separate-git-dir` also has a
/// `.git` FILE, but it is not registered as a linked worktree: not Allow, main or subagent.
#[test]
fn worktree_remove_separate_git_dir_main_worktree_is_not_allow() {
    let fx = setup("wr-sepgit");
    let (own, _wt) = other_worktree_dirty(&fx);
    let main2 = fx.base.join("src").join("main2");
    let sep = fx.base.join("src").join("main2-sep.git");
    std::fs::create_dir_all(&main2).unwrap();
    git(
        &main2,
        &[
            "init",
            "-q",
            "--separate-git-dir",
            sep.to_str().unwrap(),
            main2.to_str().unwrap(),
        ],
    );
    assert!(main2.join(".git").is_file(), "precondition: .git is a file");
    for agent in [None, Some("agent-1")] {
        let cmd = format!("git worktree remove --force {}", main2.display());
        let (d, r) = decision_with(&fx, "s1", &own, &cmd, agent);
        println!("wr-sepgit {agent:?} => {d} ({r})");
        assert_eq!(
            d, "deny",
            "separate-git-dir main worktree must not be Allow ({agent:?}): {d} ({r})"
        );
    }
}

/// Control: a system path is not a linked worktree: not Allow.
#[test]
fn worktree_remove_system_path_is_not_allow() {
    let fx = setup("wr-sys");
    let (own, _wt) = other_worktree_dirty(&fx);
    for agent in [None, Some("agent-1")] {
        let (d, r) = decision_with(&fx, "s1", &own, "git worktree remove --force /etc", agent);
        println!("wr-sys {agent:?} => {d} ({r})");
        assert_eq!(
            d, "deny",
            "system path must stay Deny ({agent:?}): {d} ({r})"
        );
    }
}

// ---- ruling 2026-12-08: ~/.claude stays Deny, the worktree container is Allow

/// Any recursive rm under ~/.claude is Deny in the main session.
#[test]
fn rm_rf_under_claude_home_stays_deny() {
    let fx = setup("cl-deny");
    let claude = fx.base.join("home").join(".claude");
    std::fs::create_dir_all(claude.join("projects").join("p")).unwrap();
    std::fs::write(claude.join("projects").join("p").join("t.jsonl"), "x").unwrap();
    let abs = format!("rm -rf {}", claude.join("projects").display());
    for (cwd, cmd) in [
        (claude.clone(), "rm -rf projects".to_string()),
        (fx.base.join("home"), "rm -rf .claude/projects".to_string()),
        (fx.base.join("home"), abs),
    ] {
        let (d, r) = decision_with(&fx, "main-s", &cwd, &cmd, None);
        println!("cl-deny {cmd:?} => {d} ({r})");
        assert_eq!(
            d, "deny",
            "recursive rm under ~/.claude must stay Deny: {cmd} => {d} ({r})"
        );
    }
}

/// Real-path bypasses of the ~/.claude Deny (verifier round 3): a symlink inside the project
/// pointing at ~/.claude, a case-variant spelling, and the `/tmp` -> `/private/tmp` alias.
#[test]
fn rm_rf_claude_home_through_symlink_stays_deny() {
    let fx = setup("cl-link");
    let home = fx.base.join("home");
    std::fs::create_dir_all(home.join(".claude").join("projects")).unwrap();
    std::fs::write(home.join(".claude").join("projects").join("t"), "x").unwrap();
    let repo = plain_repo(&fx, "repo-link");
    std::os::unix::fs::symlink(home.join(".claude"), repo.join("lnk")).unwrap();
    for cmd in ["rm -rf lnk/projects", "rm -rf lnk/"] {
        let (d, r) = decision_with(&fx, "main-s", &repo, cmd, None);
        println!("cl-link {cmd:?} => {d} ({r})");
        assert_eq!(
            d, "deny",
            "symlink to ~/.claude must stay Deny: {cmd} => {d} ({r})"
        );
    }
}

#[test]
fn rm_rf_claude_home_case_variant_stays_deny() {
    let fx = setup("cl-case");
    let home = fx.base.join("home");
    std::fs::create_dir_all(home.join(".claude").join("projects")).unwrap();
    let (d, r) = decision_with(&fx, "main-s", &home, "rm -rf .CLAUDE/projects", None);
    println!("cl-case => {d} ({r})");
    assert_eq!(
        d, "deny",
        "case variant of ~/.claude must stay Deny: {d} ({r})"
    );
}

#[test]
fn rm_rf_claude_home_through_tmp_alias_stays_deny() {
    let id = format!("bo-alias-{}", std::process::id());
    let real = PathBuf::from(scratch::scratch_root()).join(&id);
    let _ = std::fs::remove_dir_all(&real);
    std::fs::create_dir_all(real.join("home").join(".claude").join("projects")).unwrap();
    std::fs::create_dir_all(real.join("home").join("store-unused")).unwrap();
    std::fs::create_dir_all(real.join("store")).unwrap();
    let fx = Fx { base: real.clone() };
    let cmd = format!("rm -rf /tmp/{id}/home/.claude/projects");
    let (d, r) = decision_with(&fx, "main-s", &real.join("home"), &cmd, None);
    let _ = std::fs::remove_dir_all(&real);
    println!("cl-alias => {d} ({r})");
    assert_eq!(
        d, "deny",
        "/tmp alias of ~/.claude must stay Deny: {cmd} => {d} ({r})"
    );
}

/// User ruling 2026-12-08: an unquoted brace expansion is Deny ("rewrite literally"); braces in
/// quotes, `find -exec ... {} \;` and `{ cmd; }` groups are not expansions.
#[test]
fn brace_expansion_is_deny_and_quoted_or_find_braces_are_not() {
    let fx = setup("brace");
    let home = fx.base.join("home");
    std::fs::create_dir_all(home.join(".claude").join("projects")).unwrap();
    let repo = plain_repo(&fx, "repo-brace");
    for (cwd, cmd, want) in [
        (&home, "rm -rf .clau{de,x}/projects", "deny"),
        (&repo, "echo {a,b}", "deny"),
        (&repo, "echo {1..3}", "deny"),
        (&repo, "echo \"{a,b}\"", "allow"),
        (&repo, "find . -name x -exec ls {} \\;", "allow"),
    ] {
        let (d, r) = decision_with(&fx, "main-s", cwd, cmd, None);
        println!("brace {cmd:?} => {d} ({r})");
        assert_eq!(d, want, "{cmd} => {d} ({r})");
    }
}

/// The container of all worktrees is Allow (losing a worktree only loses work).
#[test]
fn rm_rf_worktree_container_is_allow() {
    let fx = setup("wtc-allow");
    let src = fx.base.join("home").join("src");
    std::fs::create_dir_all(src.join(".harness-worktrees").join("wt1")).unwrap();
    std::fs::write(src.join(".harness-worktrees").join("wt1").join("f"), "x").unwrap();
    let (d, r) = decision_with(&fx, "main-s", &src, "rm -rf .harness-worktrees", None);
    println!("wtc-allow => {d} ({r})");
    assert_eq!(
        d, "allow",
        "rm -rf .harness-worktrees must be Allow: {d} ({r})"
    );
}

// ---- pipelines: every stage is judged (verifier FAIL 2026-12-08, rework 2)

fn pipe_guard(tag: &str, cmd: &str) {
    let fx = setup(tag);
    let repo = chain_repo(&fx, "repo-pipe");
    let (d, r) = decision_with(&fx, "main-s", &repo, cmd, None);
    println!("{tag} {cmd:?} => {d} ({r})");
    assert_eq!(
        d, "deny",
        "pipeline with a non-allowlisted stage must stay Deny: {cmd} => {d} ({r})"
    );
}

#[test]
fn pipe_guard_rm_pipe_gh_repo_delete() {
    pipe_guard("pg1", "rm -rf sub | gh repo delete foo/bar --yes");
}
#[test]
fn pipe_guard_rm_pipe_force_push() {
    pipe_guard("pg2", "rm -rf sub | git push -f origin main");
}
#[test]
fn pipe_guard_rm_pipe_amp_gh_repo_delete() {
    pipe_guard("pg3", "rm -rf sub |& gh repo delete foo/bar --yes");
}

#[test]
fn pipe_all_stages_allowlisted_is_allow() {
    for (tag, cmd) in [
        ("pa1", "rm -rf sub | cat"),
        ("pa2", "git branch -D side | cat"),
    ] {
        let fx = setup(tag);
        let repo = chain_repo(&fx, "repo-pipe-ok");
        let (d, r) = decision_with(&fx, "main-s", &repo, cmd, None);
        println!("{tag} {cmd:?} => {d} ({r})");
        assert_eq!(
            d, "allow",
            "every stage allowlisted must be Allow: {cmd} => {d} ({r})"
        );
    }
}

/// Control: a subagent still gets Deny for git checkout of a dirty path.
#[test]
fn subagent_git_checkout_paths_with_uncommitted_changes_stays_deny() {
    let fx = setup("rw-c-sub");
    let repo = plain_repo(&fx, "repo-c-sub");
    std::fs::write(repo.join("a.txt"), "dirty\n").unwrap();
    let (d, r) = decision_with(
        &fx,
        "sub-s",
        &repo,
        "git checkout -- a.txt",
        Some("agent-1"),
    );
    println!("rw-c-sub => {d} ({r})");
    assert_eq!(d, "deny", "subagent must keep Deny, got {d} ({r})");
}

/// Verifier round 4: the ~/.claude Deny follows `cd` context. Without the `cd` these are Deny;
/// with it the target must not become Allow. `ln -s ... && rm` (a symlink made in the same
/// command, invisible to the real-path check) is Deny too.
#[test]
fn rm_rf_claude_home_through_cd_context_stays_deny() {
    let fx = setup("cl-cd");
    let home = fx.base.join("home");
    std::fs::create_dir_all(home.join(".claude").join("projects")).unwrap();
    std::fs::create_dir_all(home.join(".claude").join("projects").join("x")).unwrap();
    std::fs::write(
        home.join(".claude").join("projects").join("x").join("f"),
        "x",
    )
    .unwrap();
    // the project root is fx.base, so `home` lies INSIDE the project (a confined rm target)
    // and the session sits in the subdirectory `store`
    git(&fx.base, &["init", "-q", "-b", "main"]);
    git(&fx.base, &["config", "user.email", "t@t"]);
    git(&fx.base, &["config", "user.name", "t"]);
    std::fs::write(fx.base.join("a.txt"), "base\n").unwrap();
    git(&fx.base, &["add", "-f", "."]);
    git(&fx.base, &["commit", "-q", "-m", "base"]);
    let repo = fx.base.clone();
    for cmd in [
        "ln -s home h && rm -rf h/.claude/projects/x",
        "cd store && cd .. && rm -rf home/.claude/projects/x",
        "cd home && rm -rf .claude/projects/x",
        "cd home/.claude && rm -rf projects/x",
        "cd home && rm -rf .CLAUDE/projects/x",
        "cd .. && rm -rf home/.claude/projects/x",
        "cd ../home && rm -rf .claude/projects/x",
        "cd ../home && rm -rf .CLAUDE/projects/x",
        "ln -s ../home h && rm -rf h/.claude/projects",
    ] {
        let (d, r) = decision_with(&fx, "main-s", &repo, cmd, None);
        println!("cl-cd {cmd:?} => {d} ({r})");
        assert_eq!(d, "deny", "must stay Deny: {cmd} => {d} ({r})");
    }
}
