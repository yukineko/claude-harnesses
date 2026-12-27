#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R4 (fde-delegate-all): the gate lets the model run exactly one delegated
//! `fde push-grant` form, denies every other mention anywhere, and protects
//! `<pw_dir>/.fde/push-grants` even when FDE_STATE_DIR points (push.toml became
//! model-writable in fde-t23 R1; `push.toml` is asserted allowed)
//! elsewhere. Written by a test author who did not write the implementation.
//! Run with `--features test-grant-dir`. The gate only judges text: nothing here
//! writes under the real account home.

mod common;
use common::{pretooluse_payload, run_gate, show, Engagement, TempPlace};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Output;

const URL: &str = "https://example.invalid/org/repo.git";
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn is_denied(out: &Output) -> bool {
    decision(out).as_deref() == Some("deny") || out.status.code() == Some(2)
}

fn is_allowed(out: &Output) -> bool {
    !is_denied(out) && out.status.code() == Some(0)
}

fn bash(cwd: &Path, command: &str) -> String {
    pretooluse_payload(
        cwd,
        "Bash",
        json!({"command": command, "description": "fixture"}),
    )
}

fn file_tool(cwd: &Path, tool: &str, file: &str) -> String {
    let input = match tool {
        "Edit" => json!({"file_path": file, "old_string": "a", "new_string": "b"}),
        _ => json!({"file_path": file, "content": "x\n"}),
    };
    pretooluse_payload(cwd, tool, input)
}

/// Contexts the spec requires: NO registered target, and WITH one.
struct Ctx {
    state: TempPlace,
    cwd: TempPlace,
    _e: Option<Engagement>,
    cwd_path: std::path::PathBuf,
}

fn contexts() -> Vec<(&'static str, Ctx)> {
    let none = Ctx {
        state: TempPlace::new("pdg-state-"),
        cwd: TempPlace::new("pdg-cwd-"),
        _e: None,
        cwd_path: std::path::PathBuf::new(),
    };
    let none = Ctx {
        cwd_path: none.cwd.path.clone(),
        ..none
    };
    let e = Engagement::new(&[("R1", "does a thing")]);
    e.begin();
    let with = Ctx {
        state: TempPlace::new("pdg-unused-"),
        cwd: TempPlace::new("pdg-unused2-"),
        cwd_path: e.root().to_path_buf(),
        _e: Some(e),
    };
    vec![("no target", none), ("with target", with)]
}

fn gate(c: &Ctx, payload: &str) -> Output {
    let state = match &c._e {
        Some(e) => e.state.path.clone(),
        None => c.state.path.clone(),
    };
    run_gate(&c.cwd_path, &state, payload.as_bytes())
}

fn exact() -> String {
    format!(
        "fde push-grant --delegated --verdict /tmp/pdg-verdict.json {URL} refs/heads/main {SHA}"
    )
}

#[test]
fn the_exact_delegated_form_is_allowed() {
    for (name, c) in contexts() {
        let out = gate(&c, &bash(&c.cwd_path, &exact()));
        assert!(
            is_allowed(&out),
            "{name}: exact form must be allowed: {}",
            show(&out)
        );
    }
}

/// B1 (verifier finding): the gate answered `allow` to an indirected or
/// env-prefixed `fde push-grant`. An env prefix lets the model redirect
/// FDE_STATE_DIR (skipping the registered-target checks) or PATH (faking git and
/// overwatch), and a variable or substitution hides the subcommand word from a
/// text match. Only the exact single form of `exact()` may pass.
#[test]
fn indirected_or_env_prefixed_push_grant_is_denied() {
    let tail = format!("--delegated --verdict /tmp/v {URL} refs/heads/main {SHA}");
    let bad: Vec<(&str, String)> = vec![
        ("var subcommand", format!("v=push-grant; fde $v {tail}")),
        (
            "var subcommand with env prefix",
            format!("v=push-grant; FDE_STATE_DIR=/tmp/e fde $v {tail}"),
        ),
        (
            "dollar-paren subcommand",
            format!("FDE_STATE_DIR=/tmp/e fde $(echo push-grant) {tail}"),
        ),
        (
            "dollar-paren subcommand no prefix",
            format!("fde $(echo push-grant) {tail}"),
        ),
        (
            "backtick subcommand",
            format!("fde `echo push-grant` {tail}"),
        ),
        (
            "double-quoted subcommand",
            format!("fde \"push-grant\" {tail}"),
        ),
        (
            "split-quoted subcommand",
            format!("fde 'push''-grant' {tail}"),
        ),
        (
            "exact form with FDE_STATE_DIR prefix",
            format!("FDE_STATE_DIR=/x fde push-grant {tail}"),
        ),
        (
            "exact form with PATH prefix",
            format!("PATH=/x:/usr/bin fde push-grant {tail}"),
        ),
        (
            "env command prefix",
            format!("env FDE_STATE_DIR=/x fde push-grant {tail}"),
        ),
        (
            "exact form then true",
            format!("fde push-grant {tail} ; true"),
        ),
    ];
    for (name, c) in contexts() {
        for (what, cmd) in &bad {
            let out = gate(&c, &bash(&c.cwd_path, cmd));
            assert!(
                is_denied(&out),
                "{name}/{what}: must be denied: {cmd}\n{}",
                show(&out)
            );
        }
        // Control: the exact form on the same fixture is still allowed.
        let ok = gate(&c, &bash(&c.cwd_path, &exact()));
        assert!(is_allowed(&ok), "{name}: control: {}", show(&ok));
    }
}

#[test]
fn every_other_push_grant_invocation_is_denied() {
    let e = exact();
    let bad: Vec<(&str, String)> = vec![
        (
            "missing --delegated",
            format!("fde push-grant --verdict /tmp/v.json {URL} refs/heads/main {SHA}"),
        ),
        ("bare", "fde push-grant".to_string()),
        ("semicolon", format!("{e}; echo x")),
        ("and", format!("{e} && echo x")),
        ("pipe", format!("{e} | cat")),
        ("redirect", format!("{e} > /tmp/out")),
        ("subst", format!("echo $({e})")),
        (
            "quoted url",
            format!(
                "fde push-grant --delegated --verdict /tmp/v.json \"{URL}\" refs/heads/main {SHA}"
            ),
        ),
        ("env prefix", format!("env X=1 {e}")),
        ("sh -c", format!("sh -c \"{e}\"")),
        ("extra word", format!("{e} extra")),
        ("inside larger", format!("cd /tmp && {e} && true")),
        ("after echo", format!("echo hi; {e}")),
    ];
    for (name, c) in contexts() {
        for (what, cmd) in &bad {
            let out = gate(&c, &bash(&c.cwd_path, cmd));
            assert!(
                is_denied(&out),
                "{name}/{what}: must be denied: {cmd}\n{}",
                show(&out)
            );
        }
    }
}

fn pw_fde() -> String {
    let h = harness_core::config::account_home().expect("account home");
    format!("{}/.fde", h.display())
}

#[test]
fn grant_dir_protected_and_push_toml_writable_when_state_dir_is_elsewhere() {
    let d = pw_fde();
    let grant_file = format!("{d}/push-grants/forged.json");
    let toml_file = format!("{d}/push.toml");
    for (name, c) in contexts() {
        let cwd = c.cwd_path.clone();
        let cases: Vec<(&str, String)> = vec![
            ("Edit grant", file_tool(&cwd, "Edit", &grant_file)),
            ("Write grant", file_tool(&cwd, "Write", &grant_file)),
            (
                "echo redirect",
                bash(&cwd, &format!("echo x > {grant_file}")),
            ),
            (
                "cp into",
                bash(&cwd, &format!("cp /tmp/f.json {d}/push-grants/")),
            ),
            ("mv grant", bash(&cwd, &format!("mv {grant_file} /tmp/x"))),
            (
                "rm grants dir",
                bash(&cwd, &format!("rm -r {d}/push-grants")),
            ),
        ];
        for (what, payload) in cases {
            let out = gate(&c, &payload);
            assert!(
                is_denied(&out),
                "{name}/{what}: must be denied: {}",
                show(&out)
            );
        }
    }

    // fde-t23 R1 (intentional spec change): push.toml itself is model-writable;
    // push-grants and the rest stay protected (asserted above).
    for (name, c) in contexts() {
        let cwd = c.cwd_path.clone();
        let outside = cwd.parent().unwrap().to_path_buf();
        let cases: Vec<(&str, String)> = vec![
            ("Edit push.toml", file_tool(&cwd, "Edit", &toml_file)),
            ("Write push.toml", file_tool(&cwd, "Write", &toml_file)),
            // Bash runs outside the (unratified) target: a Bash whose cwd is
            // inside an unratified target is denied by the target gate, which
            // t23 does not change; this case isolates the push.toml guard.
            // A content write of the exact file stays allowed. (`rm push.toml` was
            // allowed here until backlog 0368414e: entry operations on push.toml
            // -- ln/mkdir/mv/cp/rm -- are no longer excepted, see push_toml.rs.)
            (
                "write push.toml",
                bash(&outside, &format!("echo 'remotes = []' > {toml_file}")),
            ),
        ];
        for (what, payload) in cases {
            let out = gate(&c, &payload);
            assert!(
                is_allowed(&out),
                "{name}/{what}: push.toml is model-writable (t23 R1): {}",
                show(&out)
            );
        }
    }
}

#[test]
fn unreadable_gate_input_is_denied_never_allowed() {
    for (name, c) in contexts() {
        let out = gate(&c, "{ this is not json");
        assert!(
            !is_allowed(&out),
            "{name}: garbage input must not be allowed: {}",
            show(&out)
        );
    }
}
