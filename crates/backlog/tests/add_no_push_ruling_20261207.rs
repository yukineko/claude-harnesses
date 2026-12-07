#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 裁定 2026-12-07（原文「backlog addのpushは禁止して」）: `backlog add` は
//! ledger row を primary の `main` へ merge するところまでで、origin へ push
//! してはならない。旧裁定「backlog addの時点で台帳も更新される。mainにいく、
//! issueができる」のうち push の部分を撤回したもの（main への merge と issue
//! 作成は残る）。
//!
//! Hermetic: `remote.origin.url` は GitHub、`remote.origin.pushurl` はローカルの
//! bare repo（push が起きれば bare 側が動くので観測できる）。`gh` はスタブ。
mod common;

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

fn tool_path(name: &str) -> PathBuf {
    for d in std::env::var("PATH").unwrap().split(':') {
        let p = PathBuf::from(d).join(name);
        if p.exists() {
            return p;
        }
    }
    panic!("no {name} on PATH");
}

struct Env {
    root: PathBuf,
    home: PathBuf,
    bin: PathBuf,
    repo: PathBuf,
    primary: PathBuf,
    ghlog: PathBuf,
    title: String,
}

fn git_in(cwd: &Path, args: &[&str]) -> (bool, String, String) {
    let o = harness_core::git_env::scrub(&mut Command::new("git"))
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .expect("git runs");
    (
        o.status.success(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn git_ok(cwd: &Path, args: &[&str]) -> String {
    let (ok, out, err) = git_in(cwd, args);
    assert!(ok, "git {args:?} in {} failed: {err}", cwd.display());
    out
}

fn setup(tag: &str, pushurl_ok: bool) -> Env {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("bl-nopush-{tag}-{}-{nanos}", std::process::id()));
    let (home, bin, repo, bare, ghlog) = (
        root.join("home"),
        root.join("bin"),
        root.join("repo"),
        root.join("origin.git"),
        root.join("gh.log"),
    );
    for d in [&home, &bin] {
        std::fs::create_dir_all(d).unwrap();
    }
    common::linked_checkout(&repo);
    let primary = root.join("repo.main");
    // The linked worktree is detached; give it a real, non-main branch.
    git_ok(&repo, &["checkout", "-q", "-b", "work/add-test"]);
    common::commit_repro(&repo);

    // bare origin, seeded with main
    std::fs::create_dir_all(&bare).unwrap();
    git_ok(&bare, &["init", "-q", "--bare", "-b", "main"]);
    git_ok(&primary, &["push", "-q", bare.to_str().unwrap(), "main"]);
    git_ok(
        &primary,
        &["remote", "add", "origin", "https://github.com/o/r.git"],
    );
    let pushurl = if pushurl_ok {
        bare.display().to_string()
    } else {
        root.join("does-not-exist.git").display().to_string()
    };
    git_ok(&primary, &["config", "remote.origin.pushurl", &pushurl]);

    for t in ["git", "grep", "cat", "sh"] {
        symlink(tool_path(t), bin.join(t)).unwrap();
    }
    symlink("/bin/bash", bin.join("bash")).unwrap();
    let exec = |name: &str, body: &str| {
        std::fs::write(bin.join(name), body).unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    exec("condukt", "#!/bin/sh\necho '{\"claimed\":false}'\nexit 1\n");
    let _ = Command::new(bin.join("condukt"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();

    let title = format!("nopush-{tag}-{nanos}");
    let stub = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {log}\n\
         if [ \"$1\" = issue ] && [ \"$2\" = create ]; then\n\
         \u{20} if git -C {primary} show main:.backlog/tasks.toml 2>/dev/null | grep -q '{title}'; then echo MAIN_HAS_ROW=yes >> {log}; else echo MAIN_HAS_ROW=no >> {log}; fi\n\
         \u{20} if git --git-dir {bare} show main:.backlog/tasks.toml 2>/dev/null | grep -q '{title}'; then echo ORIGIN_HAS_ROW=yes >> {log}; else echo ORIGIN_HAS_ROW=no >> {log}; fi\n\
         \u{20} echo https://github.com/o/r/issues/701\n\
         fi\nexit 0\n",
        log = ghlog.display(),
        primary = primary.display(),
        bare = bare.display(),
        title = title,
    );
    exec("gh", &stub);

    Env {
        root,
        home,
        bin,
        repo,
        primary,
        ghlog,
        title,
    }
}

fn run_add(e: &Env) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_backlog"))
        .args([
            "add",
            "--title",
            &e.title,
            "--project",
            ".",
            "--repro-test",
            common::COMMITTED_REPRO,
        ])
        .current_dir(&e.repo)
        .env_clear()
        .env("HOME", &e.home)
        .env("PATH", &e.bin)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn ghlog(e: &Env) -> String {
    std::fs::read_to_string(&e.ghlog).unwrap_or_default()
}

fn cleanup(e: &Env) {
    let _ = std::fs::remove_dir_all(&e.root);
}

fn bare(e: &Env) -> PathBuf {
    e.root.join("origin.git")
}

fn origin_main(e: &Env) -> String {
    git_ok(&bare(e), &["rev-parse", "main"]).trim().to_string()
}

fn origin_refs(e: &Env) -> String {
    git_ok(
        &bare(e),
        &["for-each-ref", "--format=%(refname) %(objectname)"],
    )
}

/// row は primary の main に merge され、origin の main は add 前の commit のまま
/// （origin 上の ref 一式も不変）。
///
/// 証明しないこと: pushurl 以外の経路（`remote.origin.url` への直接 push、別 remote
/// 名、`git push` 以外の転送手段）での送信がないこと。観測しているのはこの fixture の
/// bare repo の ref だけ。add 後に別プロセスが push しないことも証明しない。
#[test]
fn row_lands_on_main_but_origin_is_not_pushed() {
    let e = setup("nopush", true);
    let before_origin_main = origin_main(&e);
    let before_refs = origin_refs(&e);
    let before_local_main = git_ok(&e.primary, &["rev-parse", "main"]);

    let (code, stdout, stderr) = run_add(&e);
    assert_eq!(
        code, 0,
        "add must succeed\nstdout: {stdout}\nstderr: {stderr}"
    );
    let id = common::parse_added(&stdout);

    let main_ledger = git_ok(&e.primary, &["show", "main:.backlog/tasks.toml"]);
    assert!(
        main_ledger.contains(&id),
        "row {id} must be merged into primary main:\n{main_ledger}"
    );
    let after_local_main = git_ok(&e.primary, &["rev-parse", "main"]);
    assert_ne!(
        before_local_main, after_local_main,
        "primary main must have advanced (the merge)"
    );

    assert_eq!(
        origin_main(&e),
        before_origin_main,
        "origin main must stay at the pre-add commit (push is forbidden, ruling 2026-12-07)"
    );
    assert_eq!(
        origin_refs(&e),
        before_refs,
        "no ref on origin may be created or moved by add (push is forbidden)"
    );
    let (_, on_origin, _) = git_in(&bare(&e), &["show", "main:.backlog/tasks.toml"]);
    assert!(
        !on_origin.contains(&e.title),
        "row must NOT be on origin main"
    );
    cleanup(&e);
}

/// push が（pushurl 破損で）失敗する環境でも add は成功し、row は main に載り、
/// issue も作られる。push をしない以上、push 失敗は add の成否に影響してはならない。
///
/// 証明しないこと: push が「試みられたが握りつぶされた」のではなく「試みられなかった」
/// こと（観測できるのは終了コード・結果・stderr の文言であり、git の呼び出し列ではない）。
/// その区別は `row_lands_on_main_but_origin_is_not_pushed`（有効な pushurl で origin が
/// 動かないこと）と合わせて初めて成り立つ。
#[test]
fn add_succeeds_even_when_push_would_fail() {
    let e = setup("brokenpush", false);
    let (code, stdout, stderr) = run_add(&e);
    assert_eq!(
        code, 0,
        "add must succeed with a broken pushurl (no push is attempted)\nstdout: {stdout}\nstderr: {stderr}"
    );
    let id = common::parse_added(&stdout);
    let main_ledger = git_ok(&e.primary, &["show", "main:.backlog/tasks.toml"]);
    assert!(
        main_ledger.contains(&id),
        "row must be on primary main:\n{main_ledger}"
    );
    let log = ghlog(&e);
    assert_eq!(
        log.matches("issue create").count(),
        1,
        "issue must still be created; gh.log:\n{log}"
    );
    assert!(
        !stderr.contains("push to origin"),
        "add must not mention a push attempt: {stderr}"
    );
    cleanup(&e);
}

/// 旧 `no_issue_when_push_fails`（push 失敗なら issue を作らない）の置き換え: push が
/// 前提から消えたので、新裁定下で守る順序は「issue は row が main に載った後にだけ作る」
/// 「issue 作成時点で origin には row が無い」の 2 点。
///
/// 証明しないこと: issue 作成後（issue_number 書き戻しなど後続処理）に push が起きない
/// こと。そちらは `row_lands_on_main_but_origin_is_not_pushed` が add 完了後の origin ref
/// で別途見る。
#[test]
fn issue_is_created_after_main_merge_while_origin_has_no_row() {
    let e = setup("order", true);
    let (code, stdout, stderr) = run_add(&e);
    assert_eq!(
        code, 0,
        "add must succeed\nstdout: {stdout}\nstderr: {stderr}"
    );
    let log = ghlog(&e);
    assert!(
        log.contains("MAIN_HAS_ROW=yes"),
        "row must be on main BEFORE gh issue create; gh.log:\n{log}"
    );
    assert!(
        log.contains("ORIGIN_HAS_ROW=no"),
        "row must NOT be on origin when the issue is created (no push); gh.log:\n{log}"
    );
    cleanup(&e);
}
