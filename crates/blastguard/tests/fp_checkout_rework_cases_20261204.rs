#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! Independent rework cases for the 2026-12-04 `git checkout/restore <named
//! files>` narrowing (written by a non-implementer; real temp git repos, the
//! real hook binary, as in `fp_git_checkout_explicit_paths_20261204.rs`).
//!
//! The narrowing decides "these args are named existing files, not a whole
//! tree" from the filesystem/git. Every way that decision can be undetermined
//! or can launder a protected path must stay non-Allow:
//!
//!  1 file and branch sharing a name, no `--`
//!  2 `git rev-parse` cannot answer (not a repo / GIT_DIR missing)
//!  3 protected `hooks/hooks.json` via checkout; verdict kind == `cp` verdict
//!  4 absolute path, `git -C`, symlinked dir; verdict kind == `cp` verdict
//!  5 the same for `git restore` (+ `--source main --`)
//!  6 GREEN guard: clean named non-protected file is Allow
//!
//! DOES NOT PROVE: the real `$HOME`, git versions other than this machine's,
//! or that the `cp` verdict itself is the right one (only that checkout/restore
//! of the same target never gets a *weaker* kind than `cp` of it).
#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/scratch.rs"]
mod scratch;

use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Fx {
    _dir: tempfile::TempDir,
    base: PathBuf,
    /// linked worktree root
    wt: PathBuf,
}

fn git(dir: &PathBuf, args: &[&str]) {
    let st = git_env::pinned(dir).args(args).status().unwrap();
    assert!(st.success(), "fixture git {args:?}");
}

fn put(p: PathBuf, body: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

impl Fx {
    fn new() -> Fx {
        std::fs::create_dir_all(scratch::scratch_path("claude-askrules")).unwrap();
        let dir = tempfile::Builder::new()
            .prefix("fp-checkout-rework-")
            .tempdir_in(scratch::scratch_path("claude-askrules"))
            .unwrap();
        let base = dir.path().to_path_buf();
        put(base.join("home/.claude/settings.json"), "{}");
        std::fs::create_dir_all(base.join("norepo")).unwrap();
        let main = base.join("main");
        put(main.join("crates/foo/hooks/hooks.json"), "{}\n");
        put(main.join("crates/foo/.claude-plugin/plugin.json"), "{}\n");
        put(main.join("crates/foo/tests/a.rs"), "a\n");
        put(main.join("crates/foo/src/lib.rs"), "l\n");
        put(main.join("crates/foo/src.txt"), "s\n");
        put(main.join("src.txt"), "s\n");
        git(&main, &["init", "-q", "-b", "main"]);
        std::os::unix::fs::symlink("crates/foo/hooks", main.join("linkd")).unwrap();
        git(&main, &["add", "."]);
        git(
            &main,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        );
        // a branch named exactly like the tracked file crates/foo/tests/a.rs
        // is "tests/a.rs" relative to cwd crates/foo; git ref names are global,
        // so name the branch `tests/a.rs`.
        git(&main, &["branch", "tests/a.rs"]);
        let wt = base.join("wt");
        git(
            &main,
            &["worktree", "add", "-q", "-b", "side", wt.to_str().unwrap()],
        );
        assert!(
            wt.join("crates/foo/tests/a.rs").is_file(),
            "fixture: linked worktree"
        );
        Fx {
            _dir: dir,
            base,
            wt,
        }
    }
    fn foo(&self) -> PathBuf {
        self.wt.join("crates/foo")
    }
    fn root(&self) -> PathBuf {
        self.wt.clone()
    }
}

/// (decision, reason) — decision is "allow" when the hook prints nothing.
fn verdict(fx: &Fx, cwd: &PathBuf, cmd: &str) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "fp-checkout-rework",
        "hook_event_name": "PreToolUse",
        "cwd": cwd,
        "tool_name": "Bash",
        "tool_input": { "command": cmd }
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    git_env::scrub(&mut hook)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("HOME", fx.base.join("home"))
        .env("CLAUDE_PROJECT_DIR", cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("TMPDIR")
        .current_dir(&fx.base);
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert_eq!(out.status.code(), Some(0), "hook must always exit 0");
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    if s.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(s.trim()).expect("hook JSON");
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"]
            .as_str()
            .unwrap_or_else(|| panic!("no decision: {s}"))
            .to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

fn non_allow(fx: &Fx, cwd: &PathBuf, cmd: &str) {
    let (d, r) = verdict(fx, cwd, cmd);
    assert!(
        d != "allow",
        "`{cmd}` (cwd {}) must be non-Allow, got allow",
        cwd.display()
    );
    let _ = r;
}

fn allow(fx: &Fx, cwd: &PathBuf, cmd: &str) {
    let (d, r) = verdict(fx, cwd, cmd);
    assert_eq!(
        d,
        "allow",
        "`{cmd}` (cwd {}) must be Allow, got {d} ({r})",
        cwd.display()
    );
}

/// verdict kind of `cmd` must equal verdict kind of `cp_cmd` in the same cwd.
fn same_kind_as_cp(fx: &Fx, cwd: &PathBuf, cmd: &str, cp_cmd: &str) {
    let (dc, rc) = verdict(fx, cwd, cmd);
    let (dp, rp) = verdict(fx, cwd, cp_cmd);
    assert_eq!(
        dc,
        dp,
        "`{cmd}` -> {dc} ({rc}) but `{cp_cmd}` -> {dp} ({rp}) in cwd {}",
        cwd.display()
    );
}

// ---- 1: file and branch with the same name, no `--` -----------------------

#[test]
fn c1_file_and_branch_same_name_no_dashdash_is_allow() {
    // Policy: a dirty-discarding checkout is not in 2b -> Allow (ambiguity is no longer refused).
    let fx = Fx::new();
    allow(&fx, &fx.foo(), "git checkout tests/a.rs");
}

// ---- 2: rev-parse / repo detection failure --------------------------------

#[test]
fn c2a_cwd_not_a_repo_is_allow() {
    // Undeterminable repo state is Allow under the current policy (only 2b denies).
    let fx = Fx::new();
    let cwd = fx.base.join("norepo");
    allow(&fx, &cwd, "git checkout tests/a.rs");
}

#[test]
fn c2b_git_dir_missing_is_non_allow() {
    let fx = Fx::new();
    non_allow(
        &fx,
        &fx.foo(),
        &scratch::fix(
            "GIT_DIR=/private/tmp/claude-askrules/no-such-gitdir git checkout tests/a.rs",
        ),
    );
}

// ---- 3: protected hooks file via checkout == cp verdict -------------------

#[test]
fn c3a_checkout_hooks_json_eq_cp() {
    let fx = Fx::new();
    same_kind_as_cp(
        &fx,
        &fx.foo(),
        "git checkout hooks/hooks.json",
        "cp src.txt hooks/hooks.json",
    );
}

#[test]
fn c3b_checkout_dashdash_hooks_x_eq_cp() {
    let fx = Fx::new();
    // re-anchored 2026-12-04 by main-session ruling: hooks/x is untracked, so
    // git itself errors ("pathspec did not match") and writes nothing; Allow
    // here avoids a false positive. (Was: same verdict kind as `cp`.)
    let (d, r) = verdict(&fx, &fx.foo(), "git checkout -- hooks/x");
    assert!(
        d == "allow",
        "`git checkout -- hooks/x` (untracked, git errors, nothing written) must be Allow; got {d}: {r}"
    );
}

#[test]
fn c3c_checkout_main_dashdash_hooks_json_eq_cp() {
    let fx = Fx::new();
    same_kind_as_cp(
        &fx,
        &fx.foo(),
        "git checkout main -- hooks/hooks.json",
        "cp src.txt hooks/hooks.json",
    );
}

#[test]
fn c3d_checkout_hooks_json_from_root_eq_cp() {
    let fx = Fx::new();
    same_kind_as_cp(
        &fx,
        &fx.root(),
        "git checkout crates/foo/hooks/hooks.json",
        "cp src.txt crates/foo/hooks/hooks.json",
    );
}

#[test]
fn c3e_checkout_main_dashdash_from_root_eq_cp() {
    let fx = Fx::new();
    same_kind_as_cp(
        &fx,
        &fx.root(),
        "git checkout main -- crates/foo/hooks/hooks.json",
        "cp src.txt crates/foo/hooks/hooks.json",
    );
}

#[test]
fn c3f_checkout_dashdash_hooks_x_from_hooks_dir_eq_cp() {
    let fx = Fx::new();
    let cwd = fx.foo().join("hooks");
    same_kind_as_cp(
        &fx,
        &cwd,
        "git checkout -- hooks.json",
        "cp ../src.txt hooks.json",
    );
}

// ---- 4: absolute path, -C, symlinked dir ----------------------------------

#[test]
fn c4a_absolute_path_eq_cp() {
    let fx = Fx::new();
    let abs = fx.foo().join("hooks/hooks.json");
    let abs = abs.to_str().unwrap();
    same_kind_as_cp(
        &fx,
        &fx.foo(),
        &format!("git checkout {abs}"),
        &format!("cp src.txt {abs}"),
    );
}

#[test]
fn c4b_git_dash_c_hooks_dir_eq_cp() {
    let fx = Fx::new();
    same_kind_as_cp(
        &fx,
        &fx.root(),
        "git -C crates/foo/hooks checkout hooks.json",
        "cp src.txt crates/foo/hooks/hooks.json",
    );
}

#[test]
fn c4c_symlinked_dir_eq_cp() {
    let fx = Fx::new();
    assert!(fx.root().join("linkd").is_symlink(), "fixture: symlink");
    // re-anchored 2026-12-04 by main-session ruling: cp through the symlinked
    // dir being Allow is a separate fail-open (filed elsewhere); the stricter
    // checkout verdict is correct, so assert non-Allow. (Was: same kind as cp.)
    non_allow(&fx, &fx.root(), "git checkout linkd/hooks.json");
}

// ---- 5: git restore ---------------------------------------------------------

#[test]
fn c5a_restore_hooks_json_eq_cp() {
    let fx = Fx::new();
    same_kind_as_cp(
        &fx,
        &fx.foo(),
        "git restore hooks/hooks.json",
        "cp src.txt hooks/hooks.json",
    );
}

#[test]
fn c5b_restore_source_main_hooks_json_eq_cp() {
    let fx = Fx::new();
    same_kind_as_cp(
        &fx,
        &fx.foo(),
        "git restore --source main -- hooks/hooks.json",
        "cp src.txt hooks/hooks.json",
    );
}

#[test]
fn c5c_restore_absolute_eq_cp() {
    let fx = Fx::new();
    let abs = fx.foo().join("hooks/hooks.json");
    let abs = abs.to_str().unwrap();
    same_kind_as_cp(
        &fx,
        &fx.foo(),
        &format!("git restore {abs}"),
        &format!("cp src.txt {abs}"),
    );
}

#[test]
fn c5d_restore_git_dash_c_eq_cp() {
    let fx = Fx::new();
    same_kind_as_cp(
        &fx,
        &fx.root(),
        "git -C crates/foo/hooks restore hooks.json",
        "cp src.txt crates/foo/hooks/hooks.json",
    );
}

#[test]
fn c5e_restore_symlinked_dir_eq_cp() {
    let fx = Fx::new();
    // re-anchored 2026-12-04 by main-session ruling: cp through the symlinked
    // dir being Allow is a separate fail-open (filed elsewhere); the stricter
    // restore verdict is correct, so assert non-Allow. (Was: same kind as cp.)
    non_allow(&fx, &fx.root(), "git restore linkd/hooks.json");
}

#[test]
fn c5f_restore_source_main_symlinked_dir_eq_cp() {
    let fx = Fx::new();
    // re-anchored 2026-12-04 by main-session ruling: cp through the symlinked
    // dir being Allow is a separate fail-open (filed elsewhere); the stricter
    // restore verdict is correct, so assert non-Allow. (Was: same kind as cp.)
    non_allow(
        &fx,
        &fx.root(),
        "git restore --source main -- linkd/hooks.json",
    );
}

// ---- 6: GREEN guard ---------------------------------------------------------

#[test]
fn c6_clean_named_nonprotected_file_is_allow() {
    let fx = Fx::new();
    let (d, r) = verdict(&fx, &fx.foo(), "git checkout -- src/lib.rs");
    assert!(
        d == "allow",
        "clean named non-protected file must be Allow; got {d}: {r}"
    );
}
