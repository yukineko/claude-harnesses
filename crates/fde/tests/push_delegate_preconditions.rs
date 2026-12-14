#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 (fde-delegate-all): deterministic git preconditions of `fde push-grant
//! --delegated`. Written by a test author who did not write the implementation.
//! Run with `--features test-grant-dir`.

mod pd_support;
use pd_support::*;
use std::fs;

fn refused(fx: &Fx, out: &std::process::Output, want: i32, what: &str) {
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
    assert_eq!(fx.grant_count(), 0, "{what}: a grant file was written");
}

fn grant(fx: &Fx, url: &str, rref: &str, sha: &str) -> std::process::Output {
    let mut v = fx.verdict();
    v["remote_url"] = serde_json::json!(url);
    v["ref"] = serde_json::json!(rref);
    v["sha"] = serde_json::json!(sha);
    let vp = fx.write_verdict(&v);
    fx.delegated(&vp, url, rref, sha)
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn exact_entry_with_ff_main_tip_is_granted() {
    let fx = Fx::new();
    let out = grant(&fx, URL, REF, &fx.sha.clone());
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert_eq!(fx.grant_count(), 1);
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn sha_not_the_local_main_tip_is_exit_1() {
    let fx = Fx::new();
    let out = grant(&fx, URL, REF, &fx.old_sha.clone());
    refused(&fx, &out, 1, "sha != local tip");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn non_main_ref_is_exit_1() {
    let fx = Fx::new();
    git(&fx.repo.path, &["branch", "dev"]);
    let out = grant(&fx, URL, "refs/heads/dev", &fx.sha.clone());
    refused(&fx, &out, 1, "ref != refs/heads/main");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn all_zero_sha_deletion_is_exit_1() {
    let fx = Fx::new();
    let out = grant(&fx, URL, REF, &"0".repeat(40));
    refused(&fx, &out, 1, "all-zero sha");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn malformed_sha_is_exit_1() {
    let fx = Fx::new();
    let upper = fx.sha.to_uppercase();
    let out = grant(&fx, URL, REF, &upper);
    refused(&fx, &out, 1, "uppercase sha");
    let out = grant(&fx, URL, REF, &fx.sha[..39]);
    refused(&fx, &out, 1, "short sha");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn diverged_remote_tracking_ref_is_exit_1() {
    let fx = Fx::new();
    let r = &fx.repo.path;
    git(r, &["checkout", "-q", "-b", "side", &fx.old_sha]);
    fs::write(r.join("b.txt"), "x\n").unwrap();
    git(r, &["add", "b.txt"]);
    git(r, &["commit", "-q", "-m", "side"]);
    let side = git(r, &["rev-parse", "HEAD"]).trim().to_string();
    git(r, &["update-ref", "refs/remotes/origin/main", &side]);
    git(r, &["checkout", "-q", "main"]);
    let out = grant(&fx, URL, REF, &fx.sha.clone());
    refused(
        &fx,
        &out,
        1,
        "not a fast-forward of the remote-tracking ref",
    );
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn url_only_in_global_gitconfig_is_exit_1() {
    let fx = Fx::new();
    let other = "https://example.invalid/org/global-only.git";
    fs::write(
        fx.cfg.path.join("gitconfig"),
        format!("[remote \"g\"]\n\turl = {other}\n"),
    )
    .unwrap();
    let out = grant(&fx, other, REF, &fx.sha.clone());
    refused(&fx, &out, 1, "URL only in the global gitconfig");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn url_only_in_repo_config_is_exit_1() {
    let fx = Fx::new();
    let other = "https://example.invalid/org/repo-only.git";
    git(&fx.repo.path, &["remote", "add", "extra", other]);
    let out = grant(&fx, other, REF, &fx.sha.clone());
    refused(&fx, &out, 1, "URL only in the repo's own config");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn near_miss_urls_are_exit_1() {
    let near = [
        "https://example.invalid/org/rep",
        "https://example.invalid/org/repo.git/extra",
        "https://example.invalid/org/repo.gitx",
        "https://example.invalid/org/other.git",
        "https://example.invalid/org/repo",
        "https://example.invalid/org/repo.git.git",
        "https://EXAMPLE.invalid/org/repo.git",
        "https://example.invalid/org/Repo.git",
    ];
    for u in near {
        let fx = Fx::new();
        let out = grant(&fx, u, REF, &fx.sha.clone());
        refused(&fx, &out, 1, &format!("near-miss URL {u}"));
    }
    // listed URL without .git: adding `.git` must not match either
    let fx = Fx::new();
    let listed = "https://example.invalid/org/plain";
    fx.write_push_toml(&format!("remotes = [\"{listed}\"]\n"));
    let out = grant(&fx, &format!("{listed}.git"), REF, &fx.sha.clone());
    refused(&fx, &out, 1, "listed URL with .git added");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn push_toml_absent_without_key_or_empty_is_exit_1() {
    let fx = Fx::new();
    fs::remove_file(fx.fde_dir().join("push.toml")).unwrap();
    let out = grant(&fx, URL, REF, &fx.sha.clone());
    refused(&fx, &out, 1, "absent push.toml");

    let fx = Fx::new();
    fx.write_push_toml("push = \"delegated\"\n");
    let out = grant(&fx, URL, REF, &fx.sha.clone());
    refused(&fx, &out, 1, "push.toml without remotes");

    let fx = Fx::new();
    fx.write_push_toml("remotes = []\n");
    let out = grant(&fx, URL, REF, &fx.sha.clone());
    refused(&fx, &out, 1, "empty remotes");
}

#[test]
fn unreadable_or_unparseable_push_toml_is_exit_2() {
    let fx = Fx::new();
    let p = fx.fde_dir().join("push.toml");
    fs::remove_file(&p).unwrap();
    fs::create_dir(&p).unwrap();
    let out = grant(&fx, URL, REF, &fx.sha.clone());
    refused(&fx, &out, 2, "push.toml is a directory");

    let fx = Fx::new();
    fx.write_push_toml("remotes = \"not-a-list\"\n");
    let out = grant(&fx, URL, REF, &fx.sha.clone());
    refused(&fx, &out, 2, "remotes is not a list");

    let fx = Fx::new();
    fx.write_push_toml("remotes = [\n");
    let out = grant(&fx, URL, REF, &fx.sha.clone());
    refused(&fx, &out, 2, "push.toml is not TOML");
}

#[test]
fn not_a_git_repo_is_exit_2() {
    let fx = Fx::new();
    let plain = TempPlace::new("pd-plain-");
    let vp = fx.write_verdict(&fx.verdict());
    let out = fx
        .cmd(&plain.path)
        .env("GIT_CEILING_DIRECTORIES", plain.path.parent().unwrap())
        .args(["push-grant", "--delegated", "--verdict"])
        .arg(&vp)
        .args([URL, REF, &fx.sha.clone()])
        .output()
        .unwrap();
    refused(&fx, &out, 2, "cwd is not a git work tree");
}

// F8: registered targets of the same git common dir must be fully reported.
fn register_linked_worktree_target(fx: &Fx) -> std::path::PathBuf {
    let wt_parent = TempPlace::new("pd-wt-");
    let wt = wt_parent.path.join("wt");
    git(
        &fx.repo.path,
        &["worktree", "add", "-q", "-b", "wtb", wt.to_str().unwrap()],
    );
    let spec_dir = TempPlace::new("pd-spec-");
    let spec = common::write_spec(&spec_dir.path, "spec.toml", "pd", &[("R1", "does a thing")]);
    let out = fx
        .cmd(&wt)
        .args(["begin", "--spec"])
        .arg(&spec)
        .output()
        .unwrap();
    assert_eq!(
        code(&out),
        Some(0),
        "fixture: fde begin failed: {}",
        show(&out)
    );
    std::mem::forget(wt_parent);
    std::mem::forget(spec_dir);
    wt
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn same_common_dir_target_with_undetermined_item_blocks_the_grant() {
    let fx = Fx::new();
    let _wt = register_linked_worktree_target(&fx);
    let out = grant(&fx, URL, REF, &fx.sha.clone());
    refused(
        &fx,
        &out,
        1,
        "registered same-common-dir target without a clean report",
    );
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn target_of_another_common_dir_does_not_block() {
    let fx = Fx::new();
    let other = TempPlace::new("pd-other-");
    common::init_repo_at(&other.path);
    let spec_dir = TempPlace::new("pd-spec2-");
    let spec = common::write_spec(
        &spec_dir.path,
        "spec.toml",
        "pd2",
        &[("R1", "does a thing")],
    );
    let out = fx
        .cmd(&other.path)
        .args(["begin", "--spec"])
        .arg(&spec)
        .output()
        .unwrap();
    assert_eq!(
        code(&out),
        Some(0),
        "fixture: fde begin failed: {}",
        show(&out)
    );
    let out = grant(&fx, URL, REF, &fx.sha.clone());
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert_eq!(fx.grant_count(), 1);
}

#[test]
fn undeterminable_target_common_dir_is_exit_2() {
    let fx = Fx::new();
    let wt = register_linked_worktree_target(&fx);
    // the registered checkout vanishes without `git worktree remove`: its common dir cannot be read
    fs::remove_dir_all(&wt).unwrap();
    let out = grant(&fx, URL, REF, &fx.sha.clone());
    refused(&fx, &out, 2, "target common dir undeterminable");
}
