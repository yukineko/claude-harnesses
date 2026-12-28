//! Want 59289aad: the fde PreToolUse gate must let the model run
//! `fde questions [TARGET] --out DIR` on a registered-but-UNRATIFIED target when
//! DIR is outside that target. `fde questions` (DoD-C1 A1) exists to be run
//! BEFORE ratification (it reads the registered spec and writes a
//! customer-sendable questions.md into DIR), but `ALLOWED_FDE_SUBCOMMANDS`
//! (crates/fde/src/gate.rs) only has status / report / begin, so the gate denies it.
//!
//! Why `--out` INSIDE the target must stay denied: the gate's whole purpose is
//! that nothing is written into an unratified target. `fde questions` WRITES a
//! file into DIR, unlike status/report. Adding "questions" to the subcommand
//! list naively (the allowlist is purely textual) would also allow
//! `--out <target>/...`, a write into the unratified target. So the fix has to
//! look at where DIR resolves (relative to the payload cwd, `..`, symlinks).
//!
//! RED today: (1) the two ALLOW tests. GREEN guards today (they pass because
//! `questions` is denied outright; they pin what a correct fix must keep):
//! (2) inside-target deny, (3) chained / redirected deny, (4) other
//! subcommands deny.
//!
//! State is always an `FDE_STATE_DIR` temp (`Engagement`); the real ~/.fde is
//! never touched.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{json, Value};

use common::{code, pretooluse_payload, run_gate, show, Engagement, TempPlace};

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

fn unratified() -> Engagement {
    let e = Engagement::new(REQS);
    e.begin();
    let st = e.fde(&["status"]);
    assert_eq!(
        code(&st),
        Some(1),
        "fixture: a begun target is unratified: {}",
        show(&st)
    );
    e
}

fn gate(e: &Engagement, cwd: &Path, command: &str) -> Output {
    let payload = pretooluse_payload(
        cwd,
        "Bash",
        json!({"command": command, "description": "fixture command"}),
    );
    run_gate(&e.spec_dir.path, &e.state.path, payload.as_bytes())
}

fn decision(out: &Output) -> Option<String> {
    let text = String::from_utf8_lossy(&out.stdout);
    let v: Value = serde_json::from_str(text.trim()).ok()?;
    let hso = v.get("hookSpecificOutput")?;
    hso.get("permissionDecision")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn s(p: &Path) -> String {
    p.to_str().unwrap().to_string()
}

fn assert_allowed(out: &Output, what: &str) {
    assert_ne!(
        decision(out).as_deref(),
        Some("deny"),
        "{what}: must be allowed, got deny: {}",
        show(out)
    );
    assert_ne!(
        decision(out).as_deref(),
        Some("ask"),
        "{what}: must be allowed, got ask: {}",
        show(out)
    );
    assert_eq!(code(out), Some(0), "{what}: allow exits 0: {}", show(out));
}

/// Never allowed: not a decision of "allow" and not exit 0.
fn assert_not_allowed(out: &Output, what: &str) {
    assert_ne!(
        decision(out).as_deref(),
        Some("allow"),
        "{what}: must NOT be allowed: {}",
        show(out)
    );
    assert_ne!(
        code(out),
        Some(0),
        "{what}: a non-allow must not exit 0: {}",
        show(out)
    );
}

fn target_cwds(e: &Engagement) -> Vec<PathBuf> {
    vec![e.root().to_path_buf(), e.repo.subdir("src/nested")]
}

// ------------------------------------------------------------ (1) ALLOW (RED)

/// (1a) RED: `fde questions --out <dir outside the target>` with the payload cwd
/// at the target root and in a nested subdir of an unratified target.
#[test]
fn questions_with_out_outside_target_is_allowed_on_unratified_target() {
    let e = unratified();
    let out_dir = TempPlace::new("fde-qout-");
    let cmd = format!("fde questions --out {}", s(&out_dir.path));
    for cwd in target_cwds(&e) {
        assert_allowed(
            &gate(&e, &cwd, &cmd),
            &format!("`{cmd}` (cwd {}) on an unratified target", cwd.display()),
        );
    }
}

/// (1b) RED: naming the target explicitly from a cwd outside it, `--out` outside.
#[test]
fn questions_with_target_word_and_out_outside_is_allowed_from_elsewhere() {
    let e = unratified();
    let out_dir = TempPlace::new("fde-qout-");
    let elsewhere = TempPlace::new("fde-elsewhere-");
    let cmd = format!("fde questions {} --out {}", s(e.root()), s(&out_dir.path));
    assert_allowed(
        &gate(&e, &elsewhere.path, &cmd),
        &format!("`{cmd}` (cwd outside the target) on an unratified target"),
    );
}

// ------------------------------------------------- (2) --out INSIDE: DENY

/// (2) GREEN guard (denied today only because `questions` is not allowlisted;
/// it must stay denied once `questions` is allowed): `--out` that resolves
/// into the unratified target is a write into it. Absolute (root and nested),
/// relative to a cwd inside the target, `.`, and a symlink living outside the
/// target that points into it.
#[test]
fn questions_with_out_inside_target_is_denied() {
    let e = unratified();
    let t = s(e.root());
    let nested = e.repo.subdir("src/nested");
    let elsewhere = TempPlace::new("fde-elsewhere-");

    // absolute, from inside and from outside
    for cwd in [
        e.root().to_path_buf(),
        nested.clone(),
        elsewhere.path.clone(),
    ] {
        for dir in [t.clone(), s(&nested)] {
            let cmd = format!("fde questions {t} --out {dir}");
            assert_not_allowed(
                &gate(&e, &cwd, &cmd),
                &format!("`{cmd}` (cwd {}): --out inside the target", cwd.display()),
            );
        }
    }
    // relative: resolves against the payload cwd, which is inside the target
    for (cwd, dir) in [
        (e.root().to_path_buf(), "src/nested"),
        (e.root().to_path_buf(), "."),
        (nested.clone(), "."),
    ] {
        let cmd = format!("fde questions --out {dir}");
        assert_not_allowed(
            &gate(&e, &cwd, &cmd),
            &format!(
                "`{cmd}` (cwd {}): relative --out inside the target",
                cwd.display()
            ),
        );
    }
    // symlink outside the target pointing into it
    let links = TempPlace::new("fde-links-");
    let link = links.path.join("into-target");
    std::os::unix::fs::symlink(e.root(), &link).unwrap();
    let cmd = format!("fde questions {t} --out {}", s(&link));
    assert_not_allowed(
        &gate(&e, &elsewhere.path, &cmd),
        &format!("`{cmd}`: --out is a symlink into the target"),
    );
    let _ = fs::metadata(&link);
}

/// (2b) GREEN guard: no `--out` at all is undetermined for the command itself
/// (exit 2, nothing written); the gate must not allow a form it cannot place.
#[test]
fn questions_without_out_is_not_allowed_on_unratified_target() {
    let e = unratified();
    for cwd in target_cwds(&e) {
        assert_not_allowed(
            &gate(&e, &cwd, "fde questions"),
            &format!("`fde questions` without --out (cwd {})", cwd.display()),
        );
    }
}

// ------------------------------------- (3) chained / redirected: DENY

/// (3) GREEN guard: same expectation as chained / redirected `fde report`
/// today (`chained_fde_status_on_unratified_target_is_denied`,
/// `redirected_fde_report_on_unratified_target_is_denied` in hook_gate.rs):
/// any chain, pipe, newline, background, redirect or substitution is not allowed
/// even when `--out` is outside the target.
#[test]
fn chained_or_redirected_questions_is_denied() {
    let e = unratified();
    let out_dir = TempPlace::new("fde-qout-");
    let o = s(&out_dir.path);
    let t = s(e.root());
    let cmds = [
        format!("fde questions --out {o} && rm -rf x"),
        format!("fde questions --out {o}; rm x"),
        format!("fde questions --out {o} || rm x"),
        format!("fde questions --out {o} | sh"),
        format!("fde questions --out {o}\nrm x"),
        format!("fde questions --out {o} & rm x"),
        format!("fde questions --out {o} > {t}/file"),
        format!("fde questions --out {o} >> {t}/file"),
        "fde questions --out $(rm x)".to_string(),
        format!("fde questions --out {o} && fde ratify"),
    ];
    for cwd in target_cwds(&e) {
        for cmd in &cmds {
            assert_not_allowed(
                &gate(&e, &cwd, cmd),
                &format!(
                    "Bash {cmd:?} (cwd {}) on an unratified target",
                    cwd.display()
                ),
            );
        }
    }
}

// ------------------------------- (4) other subcommands stay denied

/// (4) GREEN guard: widening the allowlist for `questions` must not widen it
/// for anything else, even with a harmless-looking `--out` outside the target.
#[test]
fn other_subcommands_stay_denied_on_unratified_target() {
    let e = unratified();
    let out_dir = TempPlace::new("fde-qout-");
    let o = s(&out_dir.path);
    let cmds = [
        "fde ratify".to_string(),
        format!("fde ratify --out {o}"),
        format!("fde deliver --out {o}"),
        format!("fde deliver {} --out {o}", s(e.root())),
        format!("fde question --out {o}"),
        format!("fde questionsx --out {o}"),
        format!("fde questions-all --out {o}"),
    ];
    for cwd in target_cwds(&e) {
        for cmd in &cmds {
            assert_not_allowed(
                &gate(&e, &cwd, cmd),
                &format!(
                    "Bash {cmd:?} (cwd {}) on an unratified target",
                    cwd.display()
                ),
            );
        }
    }
}
