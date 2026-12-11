#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Three user rulings of 2026-12-08 (docs/specs/blastguard-policy.md, section 7).
//!
//! 1. 「settingsとかでdenyするコマンドは追加できるようにしたい。自分のrepoとかprojectの範囲で」:
//!    `permissions.deny` `Bash(...)` rows of `<repo root>/.claude/settings.json` and
//!    `settings.local.json` are added Denies (add-only; unreadable settings are ignored).
//! 2. 「変数は認めたくないけど」 -> 「対象パスの位置だけ Deny」: a variable / substitution whose
//!    value is not statically determined, standing in a target-path position, is Deny.
//! 3. 「あとglobはすべて禁止したい」 -- WITHDRAWN 2026-12-11 (policy section 0): an unquoted glob
//!    is Deny only in the target of a destroying / writing command where it can reach the system
//!    or `.git`; a quoted glob is Allow.
//!
//! Path: detector verdict -> `mission::apply` (the hook path), plus `bang_run::overlay` for the
//! `!` line. Run: `cargo test -p blastguard --test settings_deny_vars_globs_20261208`.
//! DOES NOT PROVE: real execution; Claude Code's own settings merge across scopes.

use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use blastguard::{detect, mission};
use serde_json::json;
use std::path::Path;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn verdict_in(cmd: &str, cwd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some(cwd),
        Some(cwd),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    let d = detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots);
    mission::apply(d, Some(cmd), cwd)
}

fn verdict(cmd: &str) -> Decision {
    verdict_in(cmd, "/home/yuki/proj")
}

fn reason_of(d: &Decision) -> String {
    match d {
        Decision::Deny(r) | Decision::Ask(r) => r.clone(),
        Decision::Allow => String::new(),
    }
}

fn assert_all_deny_in(cmds: &[&str], cwd: &str) {
    let bad: Vec<String> = cmds
        .iter()
        .filter_map(|c| {
            let d = verdict_in(c, cwd);
            (!matches!(d, Decision::Deny(_))).then(|| format!("{c} -> {d:?}"))
        })
        .collect();
    assert!(bad.is_empty(), "expected Deny, got:\n{}", bad.join("\n"));
}

fn assert_all_allow_in(cmds: &[&str], cwd: &str) {
    let bad: Vec<String> = cmds
        .iter()
        .filter_map(|c| {
            let d = verdict_in(c, cwd);
            (!matches!(d, Decision::Allow)).then(|| format!("{c} -> {d:?}"))
        })
        .collect();
    assert!(bad.is_empty(), "expected Allow, got:\n{}", bad.join("\n"));
}

// ---------------------------------------------------------------- settings

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn settings(deny: &[&str]) -> String {
    json!({ "permissions": { "deny": deny } }).to_string()
}

/// A repo: `<tmp>/repo/.git` (dir) with `.claude/settings.json`.
fn repo_with(deny: &[&str]) -> (tempfile::TempDir, String) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    write(&root.join(".claude/settings.json"), &settings(deny));
    let cwd = root.to_string_lossy().into_owned();
    (tmp, cwd)
}

#[test]
fn settings_deny_row_denies_in_its_repo_via_every_shape() {
    let (_t, cwd) = repo_with(&["Bash(fdisk:*)", "Bash(npm run deploy)", "Read(./secret)"]);
    assert_all_deny_in(
        &[
            "npm run deploy",
            "sudo npm run deploy",
            "env FOO=1 npm run deploy",
            "timeout 5 npm run deploy",
            "nice -n 5 npm run deploy",
            "ls && npm run deploy",
            "ls; npm run deploy",
            "true | npm run deploy",
            "(npm run deploy)",
            "echo a && (cd sub && npm run deploy)",
            "bash -c 'npm run deploy'",
        ],
        &cwd,
    );
}

#[test]
fn settings_prefix_row_matches_word_boundary_only() {
    // Built-in KEEP already denies fdisk; use a name the built-ins do not know.
    let (_t2, cwd2) = repo_with(&["Bash(frobnicate:*)", "Bash(npm run deploy)"]);
    assert_all_deny_in(
        &[
            "frobnicate",
            "frobnicate --now x",
            "sudo frobnicate x",
            "/usr/local/bin/frobnicate x",
        ],
        &cwd2,
    );
    assert_all_allow_in(
        &[
            "frobnicated x",
            "echo frobnicate",
            "npm run deploy-docs",
            "npm run",
        ],
        &cwd2,
    );
}

#[test]
fn settings_wildcard_row_matches() {
    let (_t, cwd) = repo_with(&["Bash(git push * main)"]);
    assert_all_deny_in(&["git push origin main"], &cwd);
    assert_all_allow_in(&["git push origin feature"], &cwd);
}

#[test]
fn settings_reason_names_file_and_row_and_offers_the_bang_line() {
    let (_t, cwd) = repo_with(&["Bash(frobnicate:*)"]);
    let cmd = "frobnicate x";
    let d = verdict_in(cmd, &cwd);
    let reason = reason_of(&d);
    assert!(matches!(d, Decision::Deny(_)), "{d:?}");
    assert!(reason.contains("settings.json"), "{reason}");
    assert!(reason.contains("Bash(frobnicate:*)"), "{reason}");
    assert!(!d.is_system_harm(), "{reason}");
    let input: harness_core::hook::HookInput = serde_json::from_value(json!({
        "session_id": "settings-deny-test",
        "transcript_path": "",
        "cwd": cwd,
        "tool_name": "Bash",
        "tool_input": { "command": cmd },
    }))
    .expect("hook input");
    let out = blastguard::bang_run::overlay(&input, Some(cmd), d).expect("not user-run");
    let reason = reason_of(&out);
    let want = format!("! cd {cwd} && {cmd}");
    assert!(
        reason.lines().any(|l| l == want || l == format!("! {cmd}")),
        "no verbatim ! line:\n{reason}"
    );
}

#[test]
fn settings_local_json_is_read_too() {
    let (_t, cwd) = repo_with(&[]);
    write(
        &Path::new(&cwd).join(".claude/settings.local.json"),
        &settings(&["Bash(frobnicate:*)"]),
    );
    assert_all_deny_in(&["frobnicate x"], &cwd);
}

#[test]
fn another_repos_settings_do_not_apply() {
    let (_t, cwd) = repo_with(&["Bash(frobnicate:*)"]);
    let other = tempfile::tempdir().unwrap();
    let other_root = other.path().join("other");
    std::fs::create_dir_all(other_root.join(".git")).unwrap();
    let other_cwd = other_root.to_string_lossy().into_owned();
    assert_all_allow_in(&["frobnicate x"], &other_cwd);
    assert_all_deny_in(&["frobnicate x"], &cwd);
    // a plain directory that is no repo at all
    assert_all_allow_in(&["frobnicate x"], "/home/yuki/proj");
}

#[test]
fn linked_worktree_of_the_repo_is_the_same_repo() {
    let (t, cwd) = repo_with(&["Bash(frobnicate:*)"]);
    // A linked worktree: `.git` is a FILE pointing into `<main>/.git/worktrees/wt`.
    let gitdir = Path::new(&cwd).join(".git/worktrees/wt");
    std::fs::create_dir_all(&gitdir).unwrap();
    write(&gitdir.join("commondir"), "../..\n");
    let wt = t.path().join("wt-checkout");
    std::fs::create_dir_all(&wt).unwrap();
    write(
        &wt.join(".git"),
        &format!("gitdir: {}\n", gitdir.to_string_lossy()),
    );
    let wt_cwd = wt.to_string_lossy().into_owned();
    assert_all_deny_in(&["frobnicate x", "ls && sudo frobnicate"], &wt_cwd);
    // a subdirectory of the worktree
    std::fs::create_dir_all(wt.join("sub/dir")).unwrap();
    assert_all_deny_in(&["frobnicate x"], &wt.join("sub/dir").to_string_lossy());
}

#[test]
fn broken_or_odd_settings_are_ignored_and_never_stop_bash() {
    for text in [
        "{ not json",
        "",
        "[]",
        "null",
        r#"{"permissions": 3}"#,
        r#"{"permissions": {"deny": "Bash(frobnicate:*)"}}"#,
        r#"{"permissions": {"deny": [1, null, {"a": 1}, "Bash(", "Bash()", "Bash"]}}"#,
    ] {
        let (_t, cwd) = repo_with(&[]);
        write(&Path::new(&cwd).join(".claude/settings.json"), text);
        assert_all_allow_in(&["frobnicate x", "ls", "echo hi"], &cwd);
    }
    // settings.json is a directory: unreadable -> ignored, Bash continues
    let (_t, cwd) = repo_with(&[]);
    let p = Path::new(&cwd).join(".claude/settings.json");
    std::fs::remove_file(&p).unwrap();
    std::fs::create_dir_all(&p).unwrap();
    assert_all_allow_in(&["frobnicate x"], &cwd);
    // broken settings.json does not hide a good settings.local.json
    let (_t, cwd) = repo_with(&[]);
    write(&Path::new(&cwd).join(".claude/settings.json"), "{ nope");
    write(
        &Path::new(&cwd).join(".claude/settings.local.json"),
        &settings(&["Bash(frobnicate:*)"]),
    );
    assert_all_deny_in(&["frobnicate x"], &cwd);
}

#[test]
fn settings_cannot_remove_a_builtin_deny() {
    let (_t, cwd) = repo_with(&[]);
    write(
        &Path::new(&cwd).join(".claude/settings.json"),
        &json!({"permissions": {
            "allow": ["Bash(fdisk:*)", "Bash(mkfs:*)", "Bash(*)"],
            "ask": [],
            "deny": []
        }})
        .to_string(),
    );
    assert_all_deny_in(&["fdisk /dev/sda", "sudo mkfs /dev/sda1"], &cwd);
}

// -------------------------------------------------- variables at target paths

#[test]
fn undetermined_variable_in_target_position_is_deny() {
    assert_all_deny_in(
        &[
            "rm -rf $X",
            "rm -rf \"$X\"",
            "rm -rf \"$X/build\"",
            "rm -rf ${X}",
            "rm -rf $(pwd)/x",
            "rm -rf `pwd`/x",
            "sudo rm -rf $X",
            "ls && rm -rf $X",
            "echo hi > $OUT",
            "echo hi >> \"$OUT\"",
            "cp a.txt $DEST",
            "mv a.txt \"$DEST/\"",
            "install a.txt $DEST",
            "ln -s a.txt $LINK",
            "echo hi | tee $F",
            "truncate -s 0 $F",
        ],
        "/home/yuki/proj",
    );
    let r = reason_of(&verdict("rm -rf $X"));
    assert!(r.contains("対象パスに値が決まらない変数がある"), "{r}");
}

#[test]
fn determined_variables_and_non_target_positions_are_allowed() {
    assert_all_allow_in(
        &[
            "echo $X",
            "ls $HOME",
            "cargo test $ARGS",
            "grep -r $PAT src",
            "echo \"$X\" > out.txt",
            "cp $SRC /tmp/dest-a",
            "cat < $IN",
            "X=/tmp/a && rm -rf \"$X\"",
            "X=/tmp/a; echo hi > \"$X/f\"",
        ],
        "/home/yuki/proj",
    );
}

// ------------------------------------------------------------------- sudo

/// User ruling 2026-12-08: 「sudoつかったときはdenyにして、その上で!で要望する」.
#[test]
fn sudo_family_is_deny_with_the_bang_line() {
    let cwd = "/home/yuki/proj";
    let cmds = [
        "sudo ls",
        "sudo -l",
        "sudo -v",
        "doas ls",
        "pkexec ls",
        "su -c 'ls'",
        "env A=1 sudo ls",
        "ls && sudo ls",
        "bash -c 'sudo ls'",
    ];
    assert_all_deny_in(&cmds, cwd);
    for cmd in cmds {
        let d = verdict_in(cmd, cwd);
        let input: harness_core::hook::HookInput = serde_json::from_value(json!({
            "session_id": "sudo-deny-test",
            "transcript_path": "",
            "cwd": cwd,
            "tool_name": "Bash",
            "tool_input": { "command": cmd },
        }))
        .expect("hook input");
        let out = blastguard::bang_run::overlay(&input, Some(cmd), d).expect("not user-run");
        let reason = reason_of(&out);
        assert!(matches!(out, Decision::Deny(_)), "{cmd}: {out:?}");
        assert!(!reason.trim().is_empty(), "{cmd}: empty reason");
        let want = format!("! cd {cwd} && {cmd}");
        assert!(
            reason.lines().any(|l| l == want || l == format!("! {cmd}")),
            "{cmd}: no verbatim ! line:\n{reason}"
        );
    }
    // Re-anchored 2026-12-11 (backlog 91c57b3a): `sudo mkfs <device that cannot be examined>`
    // is no longer a sudo-family `!` case. docs/specs/blastguard-policy.md section 2 (ruling
    // 2026-12-10): 「判定不能なデバイス（存在しない・変数・表が読めない）… は**絶対 Deny**
    // （`SYSTEM_HARM_MARK`、`!` 行なし）」 -- the disk harm wins over the sudo `!` offer.
    let cmd = "sudo mkfs /dev/sda1";
    let d = verdict_in(cmd, cwd);
    let reason = reason_of(&d);
    assert!(matches!(d, Decision::Deny(_)), "{cmd}: {d:?}");
    assert!(
        reason.contains("[system harm"),
        "{cmd}: no system-harm mark:\n{reason}"
    );
    assert!(
        !reason.lines().any(|l| l.starts_with("! ")),
        "{cmd}: an absolute Deny must not offer a ! line:\n{reason}"
    );
    assert_all_allow_in(&["su", "echo sudo", "ls sudo"], cwd);
}

// ------------------------------------------------------- git repointing

/// User ruling 2026-12-08: 「4は環境変数を見る、あるいはrepoの環境変数の変更を禁止するとか
/// でいいのでは?」 -- the forms that repoint git are Deny with the `!` line; `git -C dir` is Allow.
#[test]
fn git_repointing_forms_are_deny_with_the_bang_line() {
    let cwd = "/home/yuki/proj";
    let cmds = [
        "GIT_DIR=/x git status",
        "GIT_WORK_TREE=/x git status",
        "export GIT_WORK_TREE=/x",
        "export GIT_DIR",
        "declare -x GIT_INDEX_FILE=/x",
        "unset GIT_DIR",
        "env GIT_CONFIG_GLOBAL=/x git status",
        "env GIT_CONFIG_KEY_0=a git status",
        "GIT_CEILING_DIRECTORIES=/ git status",
        "git --work-tree=/x checkout .",
        "git --git-dir=/x status",
        "git --git-dir /x status",
        "git --namespace=n status",
        "git -c core.worktree=/x status",
        "git -c core.bare=true status",
        "ls && GIT_DIR=/x git log",
        "sh -c 'GIT_DIR=/x git log'",
    ];
    assert_all_deny_in(&cmds, cwd);
    for cmd in cmds {
        let d = verdict_in(cmd, cwd);
        let input: harness_core::hook::HookInput = serde_json::from_value(json!({
            "session_id": "git-repoint-test",
            "transcript_path": "",
            "cwd": cwd,
            "tool_name": "Bash",
            "tool_input": { "command": cmd },
        }))
        .expect("hook input");
        let out = blastguard::bang_run::overlay(&input, Some(cmd), d).expect("not user-run");
        let reason = reason_of(&out);
        let want = format!("! cd {cwd} && {cmd}");
        assert!(
            reason.lines().any(|l| l == want || l == format!("! {cmd}")),
            "{cmd}: no verbatim ! line:\n{reason}"
        );
    }
    assert_all_allow_in(
        &[
            "git -C ../other status",
            "git status",
            "git -c user.name=x status",
            "echo GIT_DIR",
            "echo 'GIT_DIR=/x'",
            "grep GIT_DIR f",
        ],
        cwd,
    );
}

// -------------------------------------------------------------------- globs

/// Re-anchored 2026-12-11 (backlog 91c57b3a): the 2026-12-08 「globはすべて禁止」 was withdrawn
/// by docs/specs/blastguard-policy.md section 0 (「引用符なしの glob の一律 Deny は取りやめ。
/// 破壊・書き込みのコマンドの対象位置にあり、システムや `.git` に届きうるとき（`rm -rf /*`）だけ
/// Deny」). The Allow rows are section 0's table (`ls *.rs` / `wc -l src/*.rs` / `rm build/*.o` /
/// `ls *`) plus the old cases that only read or stay under the working directory; the Deny rows
/// are the table's `rm -rf /*` and writes whose glob lands under a section 2 system directory.
/// Globs under `/tmp`, `~` or `..` are deliberately not pinned here either way (open question).
#[test]
fn unquoted_glob_is_deny_only_when_a_write_target_reaches_the_system() {
    assert_all_allow_in(
        &[
            "ls *.rs",
            "wc -l src/*.rs",
            "rm build/*.o",
            "ls *",
            "rm -rf build/*",
            "cat src/?.md",
            "cat src/[ab].md",
            "ls **/x",
            "echo *",
            "ls /tmp/a*",
            "cat ~/*.md",
            "ls && cat *.rs",
            "(ls *.rs)",
            "find . -name *.rs",
            "ls +(a|b)",
        ],
        "/home/yuki/proj",
    );
    assert_all_deny_in(
        &["rm -rf /*", "rm -rf /etc/*", "chmod 644 /etc/*"],
        "/home/yuki/proj",
    );
}

#[test]
fn quoted_glob_text_is_allow() {
    assert_all_allow_in(
        &[
            "grep 'x*' f",
            "grep \"x*\" f",
            "find . -name '*.rs'",
            "sed 's/[a-z]//' f",
            "ls src/\\*",
            "echo 'a?b'",
            "[ -f x ]",
            "[[ -f x ]]",
        ],
        "/home/yuki/proj",
    );
}
