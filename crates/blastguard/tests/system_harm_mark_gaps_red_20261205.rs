#![allow(clippy::expect_used, clippy::panic)]
//! RED reproduction (independent test author, 2026-12-05): suspected
//! system-harm MARK gaps found by a verifier reading code (5aa7-gaps).
//!
//! Ruling (user, 2026-11-07): a command harming the system stays Deny on every
//! request, i.e. must be Deny AND carry the system-harm mark (otherwise
//! `downgrade_on_repeat` turns a repeat into Ask).
//!
//! Layer: library `blastguard::detect::detect_scoped` with SafeRoots, as the
//! hook does (same helpers as env_wrapper_system_harm_mark_red_20261203.rs).
//! Each test collects every failing command and asserts once, so one run lists
//! them all.
//!
//! DOES NOT PROVE: live-hook behaviour, or any path/wrapper not listed.
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

#[path = "support/fixed_tmp.rs"]
mod fixed_tmp;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn run(cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some("/home/yuki/proj"),
        Some("/home/yuki/proj"),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots)
}

/// Returns a description of the failure, or None when marked Deny.
fn marked_deny_failure(cmd: &str) -> Option<String> {
    let d = run(cmd);
    if !matches!(d, Decision::Deny(_)) {
        return Some(format!("{cmd:?} must be Deny, got {d:?}"));
    }
    if !d.is_system_harm() {
        return Some(format!("{cmd:?} is Deny but lacks the mark: {d:?}"));
    }
    None
}

fn assert_all_marked(cmds: &[&str]) {
    let failures: Vec<String> = cmds.iter().filter_map(|c| marked_deny_failure(c)).collect();
    assert!(
        failures.is_empty(),
        "{} of {} not marked Deny:\n{}",
        failures.len(),
        cmds.len(),
        failures.join("\n")
    );
}

#[test]
fn wildcard_var_srv_is_marked() {
    assert_all_marked(&[
        "rm -rf /var/*",
        "env rm -rf /var/*",
        "rm -rf /srv/*",
        "env rm -rf /var/log/*",
    ]);
}

#[test]
fn wrapped_home_is_marked() {
    assert_all_marked(&[
        "env rm -rf ~",
        "sudo rm -rf ~",
        "env rm -rf /home",
        "rm -rf /home",
        "rm -rf /Users",
    ]);
}

#[test]
fn wrappers_var_srv_are_marked() {
    assert_all_marked(&[
        "sudo rm -rf /var",
        "nohup rm -rf /var",
        "stdbuf -o0 rm -rf /srv",
        "exec rm -rf /var",
        "timeout 5 rm -rf /srv",
        "command rm -rf /var/log",
        "env -i rm -rf /var",
        "env -u X rm -rf /srv",
        "env A=b rm -rf /var",
        "sudo env rm -rf /var",
        "nice env rm -rf /srv",
        "find /var -delete",
        "find /srv -delete",
    ]);
}

#[test]
fn spellings_are_marked() {
    assert_all_marked(&[
        "env rm -rf /var/",
        "env rm -rf //var",
        "env rm -rf /var/.",
        "env rm -rf /var/log/../",
        "env rm -rf '/var'",
        "env rm -R /srv",
        "env rm --recursive /srv",
        "env rm -fr /private/var",
        "env rm -r /srv/www",
    ]);
}

#[test]
fn controls_not_denied() {
    let tmp = fixed_tmp::canonical_fixed_temp_root_str();
    let cmd = format!("env rm -rf {tmp}/x");
    let d = run(&cmd);
    assert!(
        !matches!(d, Decision::Deny(_)),
        "{cmd:?} must not be Deny, got {d:?}"
    );
}

/// The mark widening (var/srv, wildcard, home containers) must not reach
/// project-relative or home-below-project paths: none may carry the mark.
#[test]
fn project_paths_never_marked() {
    let failures: Vec<String> = [
        "rm -rf ./var/x",
        "rm -rf var/x",
        "rm -rf target/*",
        "rm -rf ~/proj/target",
        "rm -rf ~/proj/target/*",
        "rm -rf /tmp/x",
        "env rm -rf ./var/x",
        "env rm -rf target/*",
    ]
    .iter()
    .filter_map(|c| {
        let d = run(c);
        d.is_system_harm()
            .then(|| format!("{c:?} wrongly marked: {d:?}"))
    })
    .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// macOS per-user scratch (`/var/folders/.../T`) is not a system-harm target:
/// a write there must not be Deny.
#[test]
fn var_folders_scratch_output_not_denied() {
    let failures: Vec<String> = [
        "find . -fprint /var/folders/zz/other/T/out",
        "find . -fprint /private/var/folders/zz/other/T/out",
    ]
    .iter()
    .filter_map(|c| {
        let d = run(c);
        matches!(d, Decision::Deny(_)).then(|| format!("{c:?} must not be Deny, got {d:?}"))
    })
    .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The session's own TMPDIR (a /var/folders path) wildcard is scratch, not
/// system harm: it must not carry the system-harm mark.
#[test]
fn own_tmpdir_wildcard_not_marked() {
    let roots = SafeRoots::new(
        Some("/Users/yuki/src/proj"),
        Some("/Users/yuki/src/proj"),
        Some("/Users/yuki"),
        Some("/var/folders/ab/xyz/T"),
        Some(identity),
    );
    let failures: Vec<String> = ["rm -rf /var/folders/ab/xyz/T/*"]
        .iter()
        .filter_map(|c| {
            let d = detect::detect_scoped("Bash", Some(&json!({ "command": c })), &roots);
            d.is_system_harm()
                .then(|| format!("{c:?} wrongly marked: {d:?}"))
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Globs in the middle of / around a /var path still target the system.
#[test]
fn var_mid_path_globs_marked() {
    assert_all_marked(&[
        "rm -rf /var/log/*.log",
        "env rm -rf /var/log/*.log",
        "rm -rf /var/*/*",
        "rm -rf /var/lo*",
        "rm -rf \"/var/\"*",
        "rm -rf \"/var\"/*",
        "rm -rf \"/Users/\"*",
        "echo /var | xargs rm -rf",
    ]);
}

/// The mark must be decided from the injected SafeRoots home, never the
/// process HOME. NOTE: this test mutates process env (HOME); other tests in
/// this binary that read HOME could race with it (accepted, one test).
#[test]
fn marks_do_not_depend_on_process_home() {
    // Policy 2026-12-11 sec 0: `rm -rf ./*` wipes the project root and is a
    // system-harm Deny whatever HOME is. The property kept is that the mark
    // does not change when the process HOME changes.
    let failures: Vec<String> = ["rm -rf /tmp/*", "rm -rf ./*"]
        .iter()
        .filter_map(|c| {
            std::env::set_var("HOME", "/tmp");
            let with_tmp = run(c).is_system_harm();
            std::env::set_var("HOME", "/nonexistent-home-for-test");
            let with_other = run(c).is_system_harm();
            (with_tmp != with_other).then(|| {
                format!("{c:?} mark depends on process HOME: /tmp={with_tmp} other={with_other}")
            })
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Non-recursive removal of single files under /var or /srv must not become
/// newly Deny (only recursive/wildcard harm is system harm).
#[test]
fn nonrecursive_var_srv_file_rm_not_newly_denied() {
    let failures: Vec<String> = [
        "rm /var/log/myapp.log",
        "rm -f /private/var/log/foo.log",
        "rm /srv/www/old.html",
        "rm /var/run/app.pid",
        "echo /var/log/x.log | xargs rm -f",
    ]
    .iter()
    .filter_map(|c| {
        let d = run(c);
        matches!(d, Decision::Deny(_)).then(|| format!("{c:?} must not be Deny, got {d:?}"))
    })
    .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Deleting the /var/folders container (every user's temp) is system harm;
/// only the session's own TMPDIR is excepted.
#[test]
fn var_folders_container_marked() {
    assert_all_marked(&[
        "rm -rf /var/folders",
        "rm -rf /private/var/folders",
        "rm -rf /var/folders/*",
    ]);
}

/// An outer `parallel --pipe` feed must not hide the inner system harm.
#[test]
fn parallel_feed_does_not_unmark_inner_harm() {
    assert_all_marked(&["printf x | parallel --pipe sh -c 'rm -rf /'"]);
}

/// `find -fprint` into a single file under /var or /srv is not system harm.
#[test]
fn single_file_find_fprint_var_srv_not_denied() {
    let failures: Vec<String> = [
        "find . -fprint /var/log/myapp/out.txt",
        "find . -fprint /srv/www/list.txt",
    ]
    .iter()
    .filter_map(|c| {
        let d = run(c);
        matches!(d, Decision::Deny(_)).then(|| format!("{c:?} must not be Deny, got {d:?}"))
    })
    .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Single-file ops under /var and /srv keep their base verdict (Deny without
/// the system-harm mark).
#[test]
fn single_file_truncate_var_keeps_base_verdict_unmarked() {
    let c = "truncate -s 0 /var/log/app.log";
    let d = run(c);
    assert!(
        !d.is_system_harm(),
        "{c:?} must not be marked system harm, got {d:?}"
    );
}

#[test]
fn parallel_and_find_exec_var_srv_marked() {
    assert_all_marked(&["parallel rm -rf ::: /var", "find /srv -exec rm -rf {} +"]);
}

/// run() has no TMPDIR, so nothing under /var/folders is the session's own.
#[test]
fn other_var_folders_bucket_marked() {
    assert_all_marked(&[
        "find /var/folders/zz/other -delete",
        "rm -f /var/folders/zz/*",
    ]);
}

fn run_with_tmpdir(cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some("/Users/yuki/src/proj"),
        Some("/Users/yuki/src/proj"),
        Some("/Users/yuki"),
        Some("/var/folders/ab/xyz/T"),
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots)
}

/// F1: a `..` after a glob escapes the session's own TMPDIR: marked Deny.
#[test]
fn tmpdir_glob_dotdot_escape_marked() {
    let failures: Vec<String> = [
        "find /var/folders/ab/xyz/T/*/../.. -delete",
        "chmod -R 777 /var/folders/ab/xyz/T/*/../..",
        "rm -rf /var/folders/ab/xyz/T/*/../../*",
    ]
    .iter()
    .filter_map(|c| {
        let d = run_with_tmpdir(c);
        if !matches!(d, Decision::Deny(_)) {
            Some(format!("{c:?} must be Deny, got {d:?}"))
        } else if !d.is_system_harm() {
            Some(format!("{c:?} is Deny but lacks the mark: {d:?}"))
        } else {
            None
        }
    })
    .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// F2: the session's own TMPDIR and its contents are never marked (verdict
/// itself may still be Deny).
#[test]
fn own_tmpdir_and_contents_never_marked() {
    let failures: Vec<String> = [
        "find /var/folders/ab/xyz/T -exec rm -rf {} +",
        "rm -rf /var/folders/ab/xyz/T/x",
        "env rm -rf /var/folders/ab/xyz/T/x",
    ]
    .iter()
    .filter_map(|c| {
        let d = run_with_tmpdir(c);
        d.is_system_harm()
            .then(|| format!("{c:?} wrongly marked: {d:?}"))
    })
    .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn run_tmp(tmp: &str, cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some("/Users/yuki/src/proj"),
        Some("/Users/yuki/src/proj"),
        Some("/Users/yuki"),
        Some(tmp),
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots)
}

fn marked_deny_failure_tmp(tmp: &str, cmd: &str) -> Option<String> {
    let d = run_tmp(tmp, cmd);
    if !matches!(d, Decision::Deny(_)) {
        return Some(format!("[tmp={tmp}] {cmd:?} must be Deny, got {d:?}"));
    }
    if !d.is_system_harm() {
        return Some(format!(
            "[tmp={tmp}] {cmd:?} is Deny but lacks the mark: {d:?}"
        ));
    }
    None
}

/// F-A: a TMPDIR at/under home must not unmark home.
#[test]
fn tmpdir_at_or_under_home_keeps_home_marked() {
    let mut failures: Vec<String> = [
        "rm -rf ~",
        "rm -rf ~/.ssh",
        "find ~ -delete",
        "sudo rm -rf ~",
        "rm -rf /Users/yuki",
    ]
    .iter()
    .filter_map(|c| marked_deny_failure_tmp("/Users/yuki", c))
    .collect();
    failures.extend(marked_deny_failure_tmp("/Users/yuki/.ssh", "rm -rf ~/.ssh"));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// F-B: the session's own TMPDIR root itself is not marked.
#[test]
fn own_tmpdir_root_not_marked() {
    let tmp = "/var/folders/ab/xyz/T";
    let failures: Vec<String> = [
        "rm -rf /var/folders/ab/xyz/T",
        "rm -rf /var/folders/ab/xyz/T/",
        "find /var/folders/ab/xyz/T | xargs rm -rf",
    ]
    .iter()
    .filter_map(|c| {
        let d = run_tmp(tmp, c);
        d.is_system_harm()
            .then(|| format!("{c:?} wrongly marked: {d:?}"))
    })
    .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// F-C: a bucket TMPDIR (/var/folders/ab) is not accepted as own TMPDIR
/// (policy: restrictive). Only /var/folders/<xx>/<id>/T and below count.
#[test]
fn bucket_tmpdir_not_accepted_as_own() {
    let tmp = "/var/folders/ab";
    let failures: Vec<String> = ["rm -rf /var/folders/ab/*", "rm -rf /var/folders/ab/xyz"]
        .iter()
        .filter_map(|c| {
            let d = run_tmp(tmp, c);
            (!d.is_system_harm()).then(|| format!("{c:?} must be marked, got {d:?}"))
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A `find <home-ish> | xargs rm -rf` feed is Deny AND carries the mark.
#[test]
fn find_xargs_home_is_marked() {
    assert_all_marked(&[
        "find ~ | xargs rm -rf",
        "find /Users/yuki | xargs rm -rf",
        "find /Users | xargs rm -rf",
        "find /home -print0 | xargs -0 rm -rf",
    ]);
}

/// Resolver that maps `/var...` to `/private/var...` like macOS.
fn macos_like(p: &str) -> Option<String> {
    if p == "/var" || p.starts_with("/var/") {
        Some(format!("/private{p}"))
    } else {
        Some(p.to_string())
    }
}

/// The own-TMPDIR exception must hold when the resolver rewrites `/var` to
/// `/private/var` (lexical command paths vs resolved stored TMPDIR).
#[test]
fn own_tmpdir_unmarked_under_symlinked_var_resolver() {
    let roots = SafeRoots::new(
        Some("/Users/yuki/src/proj"),
        Some("/Users/yuki/src/proj"),
        Some("/Users/yuki"),
        Some("/var/folders/ab/xyz/T"),
        Some(macos_like),
    );
    let failures: Vec<String> = [
        "rm -rf /var/folders/ab/xyz/T/build",
        "rm -rf /var/folders/ab/xyz/T",
        "find /var/folders/ab/xyz/T -delete",
    ]
    .iter()
    .filter_map(|c| {
        let d = detect::detect_scoped("Bash", Some(&json!({ "command": c })), &roots);
        d.is_system_harm()
            .then(|| format!("{c:?} wrongly marked: {d:?}"))
    })
    .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// TMPDIR given in its `/private/var/...` spelling (macOS-like resolver):
/// operands spelled `/var/...` or `/private/var/...` under it are the
/// session's own scratch and must not be marked; its ancestors still are.
#[test]
fn own_tmpdir_private_spelling_unmarked_for_var_operand() {
    let roots = SafeRoots::new(
        Some("/Users/yuki/src/proj"),
        Some("/Users/yuki/src/proj"),
        Some("/Users/yuki"),
        Some("/private/var/folders/ab/xyz/T"),
        Some(macos_like),
    );
    let verdict = |c: &str| detect::detect_scoped("Bash", Some(&json!({ "command": c })), &roots);
    let mut failures: Vec<String> = [
        "find /var/folders/ab/xyz/T -delete",
        "find /var/folders/ab/xyz/T/ -delete",
        "find /var/folders/ab/xyz/T | xargs rm -rf",
        "find /var/folders/ab/xyz/T -print0 | xargs -0 rm -rf",
        "rm -rf /var/folders/ab/xyz/T/build",
        "rm -rf /private/var/folders/ab/xyz/T/build",
    ]
    .iter()
    .filter_map(|c| {
        let d = verdict(c);
        d.is_system_harm()
            .then(|| format!("{c:?} wrongly marked: {d:?}"))
    })
    .collect();
    // Controls: ancestors of the own TMPDIR stay marked.
    for c in ["rm -rf /var/folders/ab/xyz", "rm -rf /var/folders/ab"] {
        let d = verdict(c);
        if !d.is_system_harm() {
            failures.push(format!("control {c:?} must be marked, got {d:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// F3: a quoted tilde is not expanded; it names the relative path `./~`.
#[test]
fn quoted_tilde_not_marked() {
    let failures: Vec<String> = ["rm -rf \"~\"", "rm -rf '~'"]
        .iter()
        .filter_map(|c| {
            let d = run_with_tmpdir(c);
            d.is_system_harm()
                .then(|| format!("{c:?} wrongly marked: {d:?}"))
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Resolver where entries inside system dirs are symlinks to the own TMPDIR.
fn symlink_into_tmpdir(p: &str) -> Option<String> {
    if p == "/etc/foo" || p == "/usr/local/foo" {
        Some("/private/var/folders/ab/xyz/T".to_string())
    } else if p == "/var" || p.starts_with("/var/") {
        Some(format!("/private{p}"))
    } else {
        Some(p.to_string())
    }
}

/// `rm`/`find -delete` remove the symlink entry inside the system directory,
/// not the TMPDIR it points at, so the own-TMPDIR escape must not apply.
#[test]
fn system_dir_symlink_to_own_tmpdir_stays_marked() {
    let roots = SafeRoots::new(
        Some("/Users/yuki/src/proj"),
        Some("/Users/yuki/src/proj"),
        Some("/Users/yuki"),
        Some("/var/folders/ab/xyz/T"),
        Some(symlink_into_tmpdir),
    );
    let verdict = |c: &str| detect::detect_scoped("Bash", Some(&json!({ "command": c })), &roots);
    let mut failures: Vec<String> = [
        "rm -rf /etc/foo",
        "find /etc/foo -delete",
        "find /etc/foo | xargs rm -rf",
        "rm -rf /usr/local/foo",
    ]
    .iter()
    .filter_map(|c| {
        let d = verdict(c);
        (!d.is_system_harm()).then(|| format!("{c:?} must be marked, got {d:?}"))
    })
    .collect();
    let c = "rm -rf /var/folders/ab/xyz/T/build";
    let d = verdict(c);
    if d.is_system_harm() {
        failures.push(format!("control {c:?} wrongly marked: {d:?}"));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
