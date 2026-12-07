// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// The fixture helpers are shared with the 7768aeaf merge-proof-contract file;
// not every one is used here.
#![allow(dead_code)]
//! RED tests for user ruling 2026-12-06 (memory ruling-20261206-process-gates-
//! dont-stop): tdd / testscope / condukt must not stop work.
//!
//! (1) testscope: `tdd red|green` proof recording is never refused by the
//!     rerun ledger (`crates/condukt/src/testscope/rerun.rs` "rerun refused").
//! (2) `condukt worktree merge --run R --task T` accepts commits whose
//!     `Condukt-Task` trailer names another task of the SAME run R
//!     (`crates/condukt/src/worktree/merge_gate.rs` "merge-task-trailer-missing").
//! (3) GREEN taken on a tree other than the branch tip
//!     (`worktree/merge_proof.rs` item h): merge re-runs `tdd green` on the tip
//!     (a stub `tdd` on PATH records argv and returns a scripted exit) and
//!     refuses only if that fails or cannot run.
//! (4) testscope: `git merge|pull|rebase main` inside a task worktree is
//!     allowed (`crates/condukt/src/testscope.rs` MAIN_MERGE_REASON).
//!
//! Guards (pass today, must keep passing): other-run trailer refused; missing
//! trailer refused; failing tip re-green refused; plain non-tdd rerun on one
//! tree refused.
//!
//! DOES NOT PROVE: the exact argv of the re-green beyond `green` + the task id
//! + the tip worktree as cwd; behaviour of the real `tdd` on the tip.
//!
//! Written by an independent test author, not the implementer.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const RUN: &str = "run-7768aeaf";
const SESSION: &str = "sess-7768aeaf-contract";

fn tdd_bin_dir() -> PathBuf {
    let exe = std::env::current_exe().expect("current_exe");
    let profile_dir = exe
        .parent()
        .and_then(Path::parent)
        .expect("profile dir")
        .to_path_buf();
    let bin_path = profile_dir.join("tdd");
    if !bin_path.exists() {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
        let mut cmd = Command::new(&cargo);
        cmd.args(["build", "-p", "tdd", "--bin", "tdd"]);
        if profile_dir.file_name().and_then(|s| s.to_str()) == Some("release") {
            cmd.arg("--release");
        }
        assert!(cmd.status().expect("cargo build -p tdd").success());
    }
    assert!(bin_path.exists(), "no tdd at {}", bin_path.display());
    profile_dir
}

fn git_raw(dir: &Path, args: &[&str]) -> Output {
    harness_core::git_env::scrub(&mut Command::new("git"))
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = git_raw(dir, args);
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn condukt(dir: &Path, home: &Path, args: &[&str]) -> Output {
    common::prime_if_running(args, home, SESSION);
    let mut paths = vec![tdd_bin_dir()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_condukt")))
        .args(args)
        .current_dir(dir)
        .env("HOME", home)
        .env("CONDUKT_TESTSCOPE_LEDGER", common::testscope_ledger(home))
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env("CLAUDE_CODE_SESSION_ID", SESSION)
        .env("CONDUKT_DEFAULT_BRANCH", "main")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("CONDUKT_DISABLE")
        .stdin(Stdio::null())
        .output()
        .expect("condukt")
}

fn ok(out: &Output, what: &str) -> String {
    assert!(
        out.status.success(),
        "{what}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn show(what: &str, out: &Output) {
    eprintln!(
        "{what} exit={:?}\nstdout={}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

// ── fixture ─────────────────────────────────────────────────────────────────

struct Spec {
    /// `kind` of task `t1` in the run state (`None` = the key is omitted).
    kind: Option<&'static str>,
    /// Worktree topic; the branch is `<prefix>/<RUN>/<topic>` and its
    /// commits carry `Condukt-Task: <RUN>/<topic>`. tdd proofs use it as the
    /// task id.
    topic: &'static str,
    /// Edit `base.txt` on both main and the branch so a trial merge conflicts.
    conflict: bool,
    /// Record the worktree on task `t1` via `state set --status running`.
    set_running: bool,
}

const FIX: Spec = Spec {
    kind: Some("fix"),
    topic: "t1",
    conflict: false,
    set_running: true,
};

struct Fx {
    _tmp: tempfile::TempDir,
    repo: PathBuf,
    home: PathBuf,
    wt: PathBuf,
    branch: String,
    task: String,
}

impl Fx {
    fn trailer(&self) -> String {
        format!("Condukt-Task: {RUN}/{}", self.task)
    }

    fn commit(&self, paths: &[&str], msg: &str) {
        let mut add = vec!["add", "-f", "--"];
        add.extend_from_slice(paths);
        git(&self.wt, &add);
        git(
            &self.wt,
            &["commit", "-q", "-m", msg, "--trailer", &self.trailer()],
        );
    }

    fn main_sha(&self) -> String {
        git(&self.repo, &["rev-parse", "main"])
    }

    fn tip_tree(&self) -> String {
        git(
            &self.repo,
            &["rev-parse", &format!("{}^{{tree}}", self.branch)],
        )
    }
}

fn setup(spec: Spec) -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "t@t.t"]);
    git(&repo, &["config", "user.name", "t"]);
    std::fs::write(repo.join("base.txt"), "base\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);

    let mut task = serde_json::json!({
        "id": "t1", "title": "fix it", "reproduction_tests": "sh t.sh"
    });
    if let Some(k) = spec.kind {
        task["kind"] = serde_json::Value::String(k.to_string());
    }
    let dec = tmp.path().join("dec.json");
    std::fs::write(
        &dec,
        serde_json::json!({"goal": "g", "tasks": [task,
            {"id": "t2", "title": "sibling", "kind": "chore"}]})
        .to_string(),
    )
    .unwrap();
    ok(
        &condukt(
            &repo,
            &home,
            &[
                "state",
                "init",
                "--run",
                RUN,
                "--file",
                dec.to_str().unwrap(),
            ],
        ),
        "state init",
    );
    let wt = PathBuf::from(ok(
        &condukt(
            &repo,
            &home,
            &[
                "worktree", "create", "--run", RUN, "--topic", spec.topic, "--branch", spec.topic,
            ],
        ),
        "worktree create",
    ));
    if spec.set_running {
        ok(
            &condukt(
                &repo,
                &home,
                &[
                    "state",
                    "set",
                    "--run",
                    RUN,
                    "--task",
                    "t1",
                    "--status",
                    "running",
                    "--worktree",
                    wt.to_str().unwrap(),
                ],
            ),
            "state set running",
        );
    }
    let branch = git(&wt, &["branch", "--show-current"]);
    let f = Fx {
        _tmp: tmp,
        repo,
        home,
        wt,
        branch,
        task: spec.topic.to_string(),
    };
    std::fs::write(f.wt.join("impl.txt"), "impl\n").unwrap();
    let mut paths = vec!["impl.txt"];
    if spec.conflict {
        std::fs::write(f.wt.join("base.txt"), "branch version\n").unwrap();
        paths.push("base.txt");
    }
    f.commit(&paths, "implement");
    if spec.conflict {
        std::fs::write(f.repo.join("base.txt"), "main version\n").unwrap();
        git(&f.repo, &["add", "base.txt"]);
        git(&f.repo, &["commit", "-q", "-m", "main edit"]);
    }
    f
}

// ── real tdd proofs ─────────────────────────────────────────────────────────

/// A libtest-shaped script whose behaviour is chosen by the content of
/// `mode_file`. Every `test result:` line carries all three counts, so tdd
/// records `counts.determined: true` whenever one is printed.
fn script(mode_file: &str) -> String {
    format!(
        "mode=none; [ -f {mode_file} ] && mode=$(cat {mode_file})
case $mode in
  none) echo 'running 2 tests'; echo 'test m::a ... ok'; echo 'test m::b ... FAILED'; echo 'test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out'; exit 1;;
  good) echo 'running 2 tests'; echo 'test m::a ... ok'; echo 'test m::b ... ok'; echo 'test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out'; exit 0;;
  lost) echo 'running 1 test'; echo 'test m::a ... ok'; echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out'; exit 0;;
  nocompile) echo 'error: could not compile'; exit 1;;
  zero) echo 'running 0 tests'; echo 'test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out'; exit 0;;
esac
"
    )
}

fn tdd(f: &Fx, args: &[&str]) {
    let out = harness_core::git_env::scrub(&mut Command::new(tdd_bin_dir().join("tdd")))
        .args(args)
        .current_dir(&f.wt)
        .env("HOME", &f.home)
        .env("CLAUDE_CODE_SESSION_ID", SESSION)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::null())
        .output()
        .expect("tdd");
    assert!(
        out.status.success(),
        "tdd {args:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// One test command: `sh <script>` reading `<mode_file>`; RED is taken with
/// mode `red`, GREEN (when `Some`) with mode `green`.
struct Cmd {
    script: &'static str,
    mode_file: &'static str,
    red: &'static str,
    green: Option<&'static str>,
}

const T_SH: &str = "t.sh";
const MODE: &str = "mode.txt";

fn single(red: &'static str, green: &'static str) -> [Cmd; 1] {
    [Cmd {
        script: T_SH,
        mode_file: MODE,
        red,
        green: Some(green),
    }]
}

/// Commit every script + mode file (RED modes), `tdd red` each command, then
/// commit the GREEN modes and `tdd green` each command that has one. Every
/// file tdd runs on is committed before GREEN, so GREEN's tree is the tip's.
fn record(f: &Fx, cmds: &[Cmd]) {
    let mut paths = Vec::new();
    for c in cmds {
        std::fs::write(f.wt.join(c.script), script(c.mode_file)).unwrap();
        std::fs::write(f.wt.join(c.mode_file), c.red).unwrap();
        paths.push(c.script);
        paths.push(c.mode_file);
    }
    f.commit(&paths, "add tests");
    for c in cmds {
        tdd(
            f,
            &[
                "red",
                "--task",
                &f.task,
                "--cmd",
                &format!("sh {}", c.script),
            ],
        );
    }
    let mut green_paths = Vec::new();
    for c in cmds {
        if let Some(g) = c.green {
            std::fs::write(f.wt.join(c.mode_file), g).unwrap();
            green_paths.push(c.mode_file);
        }
    }
    if !green_paths.is_empty() {
        f.commit(&green_paths, "make it pass");
    }
    for c in cmds {
        if c.green.is_some() {
            tdd(
                f,
                &[
                    "green",
                    "--task",
                    &f.task,
                    "--cmd",
                    &format!("sh {}", c.script),
                ],
            );
        }
    }
}

fn proof_dir(f: &Fx) -> PathBuf {
    f.wt.join(".tdd")
}

/// Every proof file of `kind` for the fixture's task in the worktree.
fn slots(f: &Fx, kind: &str) -> Vec<PathBuf> {
    let prefix = format!("{}.", f.task);
    let suffix = format!(".{kind}.json");
    let mut v: Vec<PathBuf> = std::fs::read_dir(proof_dir(f))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy().to_string();
            n.starts_with(&prefix) && n.ends_with(&suffix)
        })
        .collect();
    v.sort();
    v
}

fn read_json(p: &Path) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap())
        .unwrap_or_else(|e| panic!("{} not JSON: {e}", p.display()))
}

/// Fixture precondition: every GREEN slot was taken on the tip's tree, has
/// determined counts, and records RED's failed set — so (h) holds and only
/// the item a test targets can refuse.
fn assert_isolated(f: &Fx, expect_greens: usize) {
    let greens = slots(f, "green");
    assert_eq!(
        greens.len(),
        expect_greens,
        "fixture: GREEN slots {greens:?}"
    );
    let tip = f.tip_tree();
    for g in &greens {
        let v = read_json(g);
        assert_eq!(
            v["tree_identity"]["tree"].as_str(),
            Some(tip.as_str()),
            "fixture precondition: GREEN {} was taken on the branch tip tree {tip}: {v}",
            g.display()
        );
        assert_eq!(
            v["counts"]["determined"].as_bool(),
            Some(true),
            "fixture precondition: GREEN {} has determined counts: {v}",
            g.display()
        );
        assert!(
            v["red_failed_tests"].is_array(),
            "fixture precondition: GREEN {} records red_failed_tests: {v}",
            g.display()
        );
    }
}

// ── merge / assertions ──────────────────────────────────────────────────────

fn merge_with(f: &Fx, extra: &[&str]) -> Output {
    let mut args = vec!["worktree", "merge", "--branch", f.branch.as_str()];
    args.extend_from_slice(extra);
    let out = condukt(&f.repo, &f.home, &args);
    show(&format!("merge {extra:?}"), &out);
    out
}

fn token(item: &str) -> String {
    format!("merge-proof-contract({item})")
}

fn assert_refused(f: &Fx, extra: &[&str], item: &str, why: &str) {
    let before = f.main_sha();
    let out = merge_with(f, extra);
    let after = f.main_sha();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        !out.status.success() && after == before && stderr.contains(&token(item)),
        "{why}: expected non-zero exit, main unchanged and stderr containing {:?}; \
         exit={:?} main {before} -> {after}; stdout={} stderr={stderr}",
        token(item),
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
    );
}

fn assert_task_merge_refused(f: &Fx, item: &str, why: &str) {
    let task = f.task.clone();
    assert_refused(f, &["--run", RUN, "--task", &task], item, why);
}

fn assert_merged(f: &Fx, extra: &[&str], why: &str) {
    let tip = git(&f.repo, &["rev-parse", &f.branch]);
    let out = merge_with(f, extra);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        out.status.success()
            && stdout.contains("merged '")
            && !stderr.contains("merge-proof-contract("),
        "{why}: expected a completed merge; exit={:?} stdout={stdout} stderr={stderr}",
        out.status.code()
    );
    assert!(
        git_raw(&f.repo, &["merge-base", "--is-ancestor", &tip, "main"])
            .status
            .success(),
        "{why}: main must contain the branch tip {tip}"
    );
}

fn assert_task_merge_succeeds(f: &Fx, why: &str) {
    let task = f.task.clone();
    assert_merged(f, &["--run", RUN, "--task", &task], why);
}

/// Every file under `dir` (recursive) whose name is `name`.
fn find_named(dir: &Path, name: &str, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd {
        let p = e.unwrap().path();
        if p.is_dir() {
            find_named(&p, name, out);
        } else if p.file_name().map(|n| n == name).unwrap_or(false) {
            out.push(p);
        }
    }
}

/// `<run dir>/<RUN>.json` under the sandboxed `$HOME/.condukt`.
fn run_state_file(f: &Fx) -> PathBuf {
    let mut found = Vec::new();
    find_named(&f.home.join(".condukt"), &format!("{RUN}.json"), &mut found);
    assert_eq!(found.len(), 1, "fixture: one run state file: {found:?}");
    found.remove(0)
}

/// `archive_dir` of proof_archive.rs: `<run dir>/<run>.tdd-proofs/<task>`,
/// proofs in its `.tdd/`.
fn archive_proof_dir(f: &Fx) -> PathBuf {
    run_state_file(f)
        .parent()
        .unwrap()
        .join(format!("{RUN}.tdd-proofs"))
        .join(&f.task)
        .join(".tdd")
}

fn merge_conflict_records(f: &Fx) -> Vec<PathBuf> {
    let mut found = Vec::new();
    find_named(
        &f.home.join(".overwatch"),
        "merge_conflicts.jsonl",
        &mut found,
    );
    found.retain(|p| {
        std::fs::read_to_string(p)
            .map(|t| !t.trim().is_empty())
            .unwrap_or(true)
    });
    found
}

// ── (2) same-run sibling trailer ────────────────────────────────────────────

const CHORE: Spec = Spec {
    kind: Some("chore"),
    topic: "t1",
    conflict: false,
    set_running: true,
};

/// A commit on the fixture branch carrying `trailer` (None = no trailer).
fn commit_trailer(f: &Fx, file: &str, trailer: Option<&str>) -> String {
    std::fs::write(f.wt.join(file), format!("{file}\n")).unwrap();
    git(&f.wt, &["add", "--", file]);
    match trailer {
        Some(t) => git(
            &f.wt,
            &[
                "commit",
                "-q",
                "-m",
                file,
                "--trailer",
                &format!("Condukt-Task: {t}"),
            ],
        ),
        None => git(&f.wt, &["commit", "-q", "-m", file]),
    };
    git(&f.wt, &["rev-parse", "HEAD"])
}

fn merge_t1(f: &Fx) -> (Output, String, String) {
    let before = f.main_sha();
    let out = merge_with(f, &["--run", RUN, "--task", "t1"]);
    (out, before, f.main_sha())
}

fn assert_trailer_refused(f: &Fx, sha: &str, why: &str) {
    let (out, before, after) = merge_t1(f);
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        !out.status.success() && before == after && stderr.contains("merge-task-trailer-missing"),
        "{why}: expected refusal merge-task-trailer-missing with main unchanged; exit={:?} \
         main {before} -> {after} stderr={stderr}",
        out.status.code()
    );
    assert!(
        stderr.contains(sha),
        "{why}: stderr must list {sha}: {stderr}"
    );
}

/// RED: a commit trailered with another task of the SAME run is accepted.
#[test]
fn same_run_sibling_task_trailer_is_accepted() {
    let f = setup(CHORE);
    commit_trailer(&f, "sib.txt", Some(&format!("{RUN}/t2")));
    assert_task_merge_succeeds(&f, "same-run sibling trailer");
}

/// Guard: a trailer naming a task of ANOTHER run is still refused.
#[test]
fn guard_other_run_trailer_is_refused() {
    let f = setup(CHORE);
    let sha = commit_trailer(&f, "x.txt", Some("run-other/t2"));
    assert_trailer_refused(&f, &sha, "other-run trailer");
}

/// Guard: a commit with no trailer is still refused.
#[test]
fn guard_missing_trailer_is_refused() {
    let f = setup(CHORE);
    let sha = commit_trailer(&f, "x.txt", None);
    assert_trailer_refused(&f, &sha, "missing trailer");
}

/// Guard: own-task trailers merge (the guard does not over-refuse).
#[test]
fn guard_own_trailer_merges() {
    let f = setup(CHORE);
    commit_trailer(&f, "own.txt", Some(&format!("{RUN}/t1")));
    assert_task_merge_succeeds(&f, "own trailer");
}

// ── (3) re-green on the tip ─────────────────────────────────────────────────

/// A directory holding a `tdd` stub: it appends `<cwd> <argv>` to `log` and
/// exits with `code`.
fn stub_tdd(dir: &Path, log: &Path, code: i32) {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join("tdd");
    std::fs::write(
        &p,
        format!(
            "#!/bin/sh\necho \"$PWD $*\" >> '{}'\nexit {code}\n",
            log.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn merge_with_stub(f: &Fx, stub_dir: &Path) -> (Output, String, String) {
    let mut paths = vec![stub_dir.to_path_buf(), tdd_bin_dir()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let before = f.main_sha();
    let out = harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_condukt")))
        .args([
            "worktree",
            "merge",
            "--branch",
            f.branch.as_str(),
            "--run",
            RUN,
            "--task",
            "t1",
        ])
        .current_dir(&f.repo)
        .env("HOME", &f.home)
        .env(
            "CONDUKT_TESTSCOPE_LEDGER",
            common::testscope_ledger(&f.home),
        )
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env("CLAUDE_CODE_SESSION_ID", SESSION)
        .env("CONDUKT_DEFAULT_BRANCH", "main")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("CONDUKT_DISABLE")
        .stdin(Stdio::null())
        .output()
        .expect("condukt");
    show("merge with stub tdd", &out);
    (out, before, f.main_sha())
}

/// Real proofs, then a later commit so GREEN's tree is not the tip's tree.
fn stale_green_fixture() -> Fx {
    let f = setup(FIX);
    record(&f, &single("none", "good"));
    assert_isolated(&f, 1);
    std::fs::write(f.wt.join("late.txt"), "changed after GREEN\n").unwrap();
    f.commit(&["late.txt"], "late change");
    f
}

/// RED: GREEN on a non-tip tree; merge re-runs `tdd green` on the tip, the
/// stub says it passes, so the merge completes.
#[test]
fn stale_green_is_regreened_on_tip_and_merges() {
    // Re-anchored 2026-12-06 (verifier finding: merge_proof.rs dropped item h
    // as soon as `tdd green` exited 0 without re-reading the proofs). The stub
    // now delegates to the real tdd, so a GREEN proof bound to the tip tree is
    // written in the real format/location; the merge may succeed only because
    // that proof matches the tip.
    let f = stale_green_fixture();
    let (out, before, after, calls) = stale_merge(&f, "ok", &|d, l| stub_tdd_real(d, l, ":"));
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        out.status.success() && before != after && !stderr.contains("merge-proof-contract("),
        "stale GREEN with a re-green proof bound to the tip must merge; exit={:?} stderr={stderr}",
        out.status.code()
    );
    assert!(
        calls
            .lines()
            .any(|l| l.contains("green") && l.contains(&f.task)),
        "merge must run `tdd green` for task {} on the tip; stub log: {calls:?}",
        f.task
    );
}

/// A `tdd` stub that logs `<cwd> <argv>` to `log`, then runs `body` (shell).
fn stub_tdd_body(dir: &Path, log: &Path, body: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join("tdd");
    std::fs::write(
        &p,
        format!(
            "#!/bin/sh\necho \"$PWD $*\" >> '{}'\n{body}\n",
            log.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A stub that delegates to the REAL `tdd` with the argv it was given (so the
/// proof it writes has the real format and location, bound to the tree the
/// cwd holds), then runs `post` (shell) and exits with tdd's status. Real
/// `tdd green` without `--cmd` falls back to the config default and fails in
/// this fixture, so a re-green that drops the slot's `--cmd` cannot pass.
fn stub_tdd_real(dir: &Path, log: &Path, post: &str) {
    let real = tdd_bin_dir().join("tdd");
    stub_tdd_body(
        dir,
        log,
        &format!("'{}' \"$@\"\nrc=$?\n{post}\nexit $rc", real.display()),
    );
}

/// Like `stub_tdd_real`, but supplies the slot's `--cmd sh t.sh` when the
/// caller omitted it. Used by the tests whose subject is NOT the cmd (dirty
/// worktree, undetermined counts): without this they would be refused today
/// merely because a cmd-less real `tdd green` fails, which proves nothing about
/// the property under test.
fn stub_tdd_real_lenient(dir: &Path, log: &Path, post: &str) {
    let real = tdd_bin_dir().join("tdd");
    let r = real.display();
    stub_tdd_body(
        dir,
        log,
        &format!(
            "case \"$*\" in\n*--cmd*) '{r}' \"$@\";;\n*) '{r}' \"$@\" --cmd 'sh t.sh';;\nesac\nrc=$?\n{post}\nexit $rc"
        ),
    );
}

/// Run the merge with a stub built by `mk`; returns (out, main before, main
/// after, stub log).
fn stale_merge(f: &Fx, name: &str, mk: &dyn Fn(&Path, &Path)) -> (Output, String, String, String) {
    let dir = f._tmp.path().join(format!("stub-{name}"));
    let log = f._tmp.path().join(format!("stub-{name}.log"));
    mk(&dir, &log);
    let (out, before, after) = merge_with_stub(f, &dir);
    let calls = std::fs::read_to_string(&log).unwrap_or_default();
    (out, before, after, calls)
}

fn assert_refused_unchanged(out: &Output, before: &str, after: &str, why: &str) {
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        !out.status.success() && before == after,
        "{why}: merge must be refused with main unchanged; exit={:?} main {before} -> {after} stderr={stderr}",
        out.status.code()
    );
}

/// A2a. The stub exits 0 but writes no proof: the stale GREEN is still stale,
/// so the merge must be refused (tdd's exit 0 is not evidence).
#[test]
fn regreen_exit0_without_proof_is_refused() {
    let f = stale_green_fixture();
    let (out, before, after, calls) =
        stale_merge(&f, "noproof", &|d, l| stub_tdd_body(d, l, "exit 0"));
    assert_refused_unchanged(&out, &before, &after, "exit 0 and no proof");
    assert!(
        calls.contains("green"),
        "re-green must have been attempted: {calls:?}"
    );
}

/// A2b. The stub exits 0 and only rewrites the existing (stale) GREEN proofs,
/// so they stay bound to a tree other than the tip: refused.
#[test]
fn regreen_exit0_with_proof_bound_to_other_tree_is_refused() {
    let f = stale_green_fixture();
    let post =
        "for p in .tdd/*.green.json; do cp \"$p\" \"$p.tmp\" && mv \"$p.tmp\" \"$p\"; done\nexit 0";
    let (out, before, after, _calls) =
        stale_merge(&f, "othertree", &|d, l| stub_tdd_body(d, l, post));
    assert_refused_unchanged(&out, &before, &after, "proof bound to a different tree");
}

/// A3a. The task worktree has an untracked file. Re-green must not be
/// attempted or the merge must be refused; either way the merge must not pass.
#[test]
fn regreen_in_dirty_worktree_untracked_is_not_merged() {
    let f = stale_green_fixture();
    std::fs::write(f.wt.join("dirty-untracked.txt"), "uncommitted\n").unwrap();
    let (out, before, after, _calls) =
        stale_merge(&f, "dirty-u", &|d, l| stub_tdd_real_lenient(d, l, ":"));
    assert_refused_unchanged(&out, &before, &after, "untracked file in the task worktree");
}

/// A3b. The task worktree has an uncommitted change to a tracked file.
#[test]
fn regreen_in_dirty_worktree_tracked_is_not_merged() {
    let f = stale_green_fixture();
    std::fs::write(f.wt.join("impl.txt"), "impl edited, uncommitted\n").unwrap();
    let (out, before, after, _calls) =
        stale_merge(&f, "dirty-t", &|d, l| stub_tdd_real_lenient(d, l, ":"));
    assert_refused_unchanged(
        &out,
        &before,
        &after,
        "uncommitted change in the task worktree",
    );
}

/// A4. The original GREEN slot used `--cmd "sh t.sh"` (not the config
/// default). The re-green argv must carry that cmd.
#[test]
fn regreen_reuses_the_slot_cmd() {
    let f = stale_green_fixture();
    let (_out, _before, _after, calls) =
        stale_merge(&f, "cmd", &|d, l| stub_tdd_body(d, l, "exit 0"));
    assert!(
        calls
            .lines()
            .any(|l| l.contains("green") && l.contains("--cmd sh t.sh")),
        "re-green must re-run the slot's cmd (`--cmd sh t.sh`); stub log: {calls:?}"
    );
}

/// A5. The re-green proof is bound to the tip but has counts.determined=false
/// (the real tdd's proof, post-edited): refused.
#[test]
fn regreen_proof_with_undetermined_counts_is_refused() {
    let f = stale_green_fixture();
    let post = "for p in .tdd/*.green.json; do sed 's/\"determined\": *true/\"determined\": false/' \"$p\" > \"$p.tmp\" && mv \"$p.tmp\" \"$p\"; done";
    let (out, before, after, _calls) =
        stale_merge(&f, "undet", &|d, l| stub_tdd_real_lenient(d, l, post));
    assert_refused_unchanged(
        &out,
        &before,
        &after,
        "re-green proof with determined=false",
    );
}

/// Guard: the tip re-green fails -> still refused, main unchanged, and the
/// refusal still carries a `merge-proof-contract(` token.
#[test]
fn guard_failing_tip_regreen_is_refused() {
    let f = stale_green_fixture();
    let dir = f._tmp.path().join("stub-fail");
    let log = f._tmp.path().join("stub-fail.log");
    stub_tdd(&dir, &log, 1);
    let (out, before, after) = merge_with_stub(&f, &dir);
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        !out.status.success() && before == after && stderr.contains("merge-proof-contract("),
        "a failing tip re-green must refuse; exit={:?} main {before} -> {after} stderr={stderr}",
        out.status.code()
    );
}

// ── (1) and (4): testscope hook ─────────────────────────────────────────────

const BARE: &str = "cargo test -p x --test t";
const RED: &str = "tdd red --task t1 --cmd \"cargo test -p x --test t\"";
const GREEN: &str = "tdd green --task t1 --cmd \"cargo test -p x --test t\"";

struct Ts {
    home: tempfile::TempDir,
    _ledger_dir: tempfile::TempDir,
    ledger: PathBuf,
    root: tempfile::TempDir,
}

fn ts_env() -> Ts {
    let home = tempfile::tempdir().unwrap();
    let ledger_dir = tempfile::tempdir().unwrap();
    let ledger = ledger_dir.path().join("ledger.tsv");
    let root = tempfile::tempdir().unwrap();
    git(root.path(), &["init", "-q", "-b", "main"]);
    git(root.path(), &["config", "user.email", "t@t.t"]);
    git(root.path(), &["config", "user.name", "t"]);
    std::fs::write(root.path().join("a.txt"), "one\n").unwrap();
    git(root.path(), &["add", "a.txt"]);
    git(root.path(), &["commit", "-q", "-m", "init"]);
    Ts {
        home,
        _ledger_dir: ledger_dir,
        ledger,
        root,
    }
}

fn ts_send(e: &Ts, cwd: &Path, sub: &str, kind: &str, cmd: &str, tuid: &str) -> String {
    use std::io::Write;
    let payload = serde_json::json!({
        "hook_event_name": kind,
        "session_id": "s-gates-unstop",
        "tool_name": "Bash",
        "tool_input": {"command": cmd},
        "cwd": cwd.to_str().unwrap(),
        "tool_use_id": tuid,
    });
    let mut child = harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_condukt")))
        .arg(sub)
        .env("HOME", e.home.path())
        .env("CONDUKT_TESTSCOPE_LEDGER", &e.ledger)
        .env("CONDUKT_DEFAULT_BRANCH", "main")
        .env_remove("CONDUKT_DISABLE")
        .env_remove("CONDUKT_WORKTREE_BASE")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "hook must exit 0 for {cmd:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// (decision, raw stdout) of the PreToolUse hook.
fn ts_pre(e: &Ts, cwd: &Path, cmd: &str, tuid: &str) -> (String, String) {
    let out = ts_send(e, cwd, "testscope", "PreToolUse", cmd, tuid);
    if out.trim().is_empty() {
        return ("allow".into(), out);
    }
    let v: serde_json::Value =
        serde_json::from_str(&out).unwrap_or_else(|err| panic!("stdout not JSON ({err}): {out:?}"));
    let d = v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("<none>")
        .to_string();
    (d, out)
}

/// An allowed run confirmed as executed.
fn ts_ran(e: &Ts, cmd: &str, tuid: &str) {
    let cwd = e.root.path();
    let (d, raw) = ts_pre(e, cwd, cmd, tuid);
    assert_eq!(d, "allow", "setup run {cmd:?} must be allowed: {raw}");
    ts_send(e, cwd, "testscope-confirm", "PostToolUse", cmd, tuid);
}

fn assert_not_refused(e: &Ts, cmd: &str, tuid: &str, why: &str) {
    let (d, raw) = ts_pre(e, e.root.path(), cmd, tuid);
    assert_ne!(d, "deny", "{why}: {cmd:?} was refused: {raw}");
}

/// RED: a plain run does not block recording the RED proof on the tree.
#[test]
fn tdd_red_after_plain_run_is_not_refused() {
    let e = ts_env();
    ts_ran(&e, BARE, "tu-1");
    assert_not_refused(&e, RED, "tu-2", "tdd red after a plain run");
}

/// A plain run does not block recording the GREEN proof on the tree.
#[test]
fn tdd_green_after_plain_run_is_not_refused() {
    let e = ts_env();
    ts_ran(&e, BARE, "tu-1");
    assert_not_refused(&e, GREEN, "tu-2", "tdd green after a plain run");
}

/// RED: `tdd red` twice on one tree (the second records a fresh proof).
#[test]
fn tdd_red_twice_on_same_tree_is_not_refused() {
    let e = ts_env();
    ts_ran(&e, RED, "tu-1");
    assert_not_refused(&e, RED, "tu-2", "second tdd red on the same tree");
}

/// `tdd green` after a `tdd red` on the same tree.
#[test]
fn tdd_green_after_tdd_red_same_tree_is_not_refused() {
    let e = ts_env();
    ts_ran(&e, RED, "tu-1");
    assert_not_refused(&e, GREEN, "tu-2", "tdd green after tdd red, same tree");
}

/// Ruling 2026-12-08: the identical plain run twice on one tree is no longer refused.
#[test]
fn plain_rerun_on_same_tree_is_allowed() {
    let e = ts_env();
    ts_ran(&e, BARE, "tu-1");
    let (d, raw) = ts_pre(&e, e.root.path(), BARE, "tu-2");
    assert_eq!(d, "allow", "plain rerun must be allowed: {raw}");
    assert!(!raw.contains("rerun refused"), "reason: {raw}");
}

/// Guard: a first `tdd red` on a tree is allowed.
#[test]
fn guard_first_tdd_red_is_allowed() {
    let e = ts_env();
    let (d, raw) = ts_pre(&e, e.root.path(), RED, "tu-1");
    assert_eq!(d, "allow", "first tdd red: {raw}");
}

fn ts_worktree(e: &Ts) -> PathBuf {
    let wt = e.home.path().join(".condukt/worktrees/wt1");
    std::fs::create_dir_all(&wt).unwrap();
    git(&wt, &["init", "-q"]);
    wt
}

fn assert_main_integration_allowed(cmd: &str) {
    let e = ts_env();
    let wt = ts_worktree(&e);
    let (d, raw) = ts_pre(&e, &wt, cmd, "tu-1");
    assert_ne!(
        d, "deny",
        "{cmd:?} inside a task worktree must be allowed (ruling revoked): {raw}"
    );
}

/// RED: `git merge main` in a task worktree mid-run is allowed.
#[test]
fn git_merge_main_in_task_worktree_is_allowed() {
    assert_main_integration_allowed("git merge main");
}

/// RED: `git rebase origin/main` in a task worktree mid-run is allowed.
#[test]
fn git_rebase_main_in_task_worktree_is_allowed() {
    assert_main_integration_allowed("git rebase origin/main");
}

/// `git pull origin main` in a task worktree mid-run is allowed.
#[test]
fn git_pull_main_in_task_worktree_is_allowed() {
    assert_main_integration_allowed("git pull origin main");
}
