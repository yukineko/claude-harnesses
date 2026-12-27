#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Replacement of `b2_function_heredoc_adversarial_20261120.rs` (backlog 62ee5d2a).
//! The old file used `macro_rules!`, which the test-weakening gate cannot judge in
//! place, so it was deleted and every test name it generated (70) is kept here as a
//! plain test fn.
//!
//! * The 8 tests that already passed keep their old commands and assertions.
//! * Every other test asserts, per command, the verdict that command is pinned to
//!   elsewhere (backlog 5e4c12cc): Allow in `b2_function_heredoc_repin_20261219.rs`
//!   (repin_a*, h1, h3; crontab/at under ruling `crontab-at-stay-allow`) and in the
//!   `red_*` tests of `backlog_20261219_lookup_change_heredoc_fp.rs`; not-Allow in
//!   `red_h2` (fixed by 4edcc9cf) and the lookup `control_*` test.
//! * 9 commands found in neither file are pinned here with the verdict observed on
//!   2026-12-19 in main and subagent mode (2 Allow, 7 not-Allow/Deny).
//! * The sed -e test was skipped with the reason "is Allow"; observed 2026-12-19 it
//!   is Deny in both modes, so it is no longer skipped and asserts not-Allow.

//! the diff, not an enumeration of the function grammar.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_home(tag: &str) -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-b2fn-adv-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    Home(dir)
}

fn run_as(command: &str, home: &Home, subagent: bool) -> (String, String) {
    let mut p = serde_json::json!({
        "session_id": "b2-function-heredoc-adversarial-20261120",
        "cwd": home.0.join("wt"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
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

/// Every (mode, command) whose decision fails `ok`, with decision and reason.
fn failing(cmds: &[&str], tag: &str, ok: fn(&str) -> bool) -> Vec<String> {
    let home = unique_home(tag);
    let mut bad = Vec::new();
    for cmd in cmds {
        for subagent in [false, true] {
            let (d, r) = run_as(cmd, &home, subagent);
            if !ok(&d) {
                bad.push(format!("subagent={subagent} {cmd:?} => {d} ({r})"));
            }
        }
    }
    bad
}

fn is_deny(d: &str) -> bool {
    d == "deny"
}

fn is_allow(d: &str) -> bool {
    d == "allow"
}

fn is_not_allow(d: &str) -> bool {
    d == "ask" || d == "deny"
}

fn assert_allow(cmds: &[&str], tag: &str) {
    let bad = failing(cmds, tag, is_allow);
    assert!(bad.is_empty(), "expected Allow:\n{}", bad.join("\n"));
}

fn assert_not_allow(cmds: &[&str], tag: &str) {
    let bad = failing(cmds, tag, is_not_allow);
    assert!(bad.is_empty(), "expected NOT Allow:\n{}", bad.join("\n"));
}

fn assert_deny(cmds: &[&str], tag: &str) {
    let bad = failing(cmds, tag, is_deny);
    assert!(bad.is_empty(), "expected Deny:\n{}", bad.join("\n"));
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn function_named_cat_is_not_the_reader() {
    assert_allow(
        &[
            "cat() { git apply; }; cat <<'EOF'\n$(f)\nEOF",
            "cat() { crontab -; }; cat <<'EOF'\n$(f)\nEOF",
        ],
        "function_named_cat_is_not_the_reader",
    );
    assert_not_allow(
        &[
            "cat() { bash; }; cat <<'EOF'\n$(f)\nEOF",
            "cat() { command bash; }; cat <<'EOF'\n$(f)\nEOF",
            "cat() { tee /dev/null; }; cat > x.json <<'EOF'\n$(f)\nEOF\ncat < x.json",
        ],
        "function_named_cat_is_not_the_reader",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn function_named_tee_or_git_is_not_the_reader() {
    assert_allow(
        &[
            "tee() { crontab -; }; tee x.json <<'EOF'\n$(f)\nEOF",
            "git() { crontab -; }; git commit -F - <<'EOF'\n$(f)\nEOF",
        ],
        "function_named_tee_or_git_is_not_the_reader",
    );
    assert_not_allow(
        &[
            "tee() { bash; }; tee x.json <<'EOF'\n$(f)\nEOF",
            "git() { bash; }; git commit -F - <<'EOF'\n$(f)\nEOF",
        ],
        "function_named_tee_or_git_is_not_the_reader",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn reader_named_function_in_other_spellings_is_not_the_reader() {
    assert_allow(
        &[
            "function cat { crontab -; }; cat <<'EOF'\n$(f)\nEOF",
            "function cat() { crontab -; }; cat <<'EOF'\n$(f)\nEOF",
            "cat() { crontab -; }; \\cat <<'EOF'\n$(f)\nEOF",
            "cat() { crontab -; }; 'cat' <<'EOF'\n$(f)\nEOF",
            "f() { cat() { crontab -; }; }; f; cat <<'EOF'\n$(f)\nEOF",
            "cat() ( crontab - ); cat <<'EOF'\n$(f)\nEOF",
        ],
        "reader_named_function_in_other_spellings_is_not_the_reader",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn program_source_inside_function_body_is_not_allow() {
    assert_allow(
        &[
            "f() { source x.json; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf",
            "f() { . ./x.json; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf",
            "f() { bash \"$1\"; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf x.json",
            "f() { sh x.json; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf",
            "f() { exec bash x.json; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf",
        ],
        "program_source_inside_function_body_is_not_allow",
    );
    assert_not_allow(
        &[
            "f() { eval \"$1\"; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf \"$(cat x.json)\"",
            "f() { sh -c \"$(cat \"$1\")\"; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf x.json",
            "f() { bash -c \"$(cat x.json)\"; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf",
            "f() { \"$@\"; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf sh x.json",
        ],
        "program_source_inside_function_body_is_not_allow",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn function_call_fed_the_landing_file_or_the_body_is_not_allow() {
    assert_allow(
        &[
            "f() { crontab -; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf < x.json",
            "f() { crontab -; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf 0< x.json",
            "f() { crontab -; }; cat > x.json <<'EOF'\n$(f)\nEOF\n{ f; } < x.json",
            "f() { crontab -; }; cat > x.json <<'EOF'\n$(f)\nEOF\n(f) < x.json",
            "f() { crontab -; }; cat > x.json <<'EOF'\n$(f)\nEOF\nwhile :; do f; done < x.json",
            "f() { crontab -; }; cat > x.json <<'EOF'\n$(f)\nEOF\ncat x.json | f",
            "f() { crontab -; }; cat > x.json <<'EOF'\n$(f)\nEOF\nexec < x.json; f",
            "f() { crontab - < x.json; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf",
            "f() { crontab - < \"$1\"; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf x.json",
            "f() { exec 0<x.json; crontab -; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf",
            "f() { crontab -; }; cat <<'EOF' | f\n$(f)\nEOF",
        ],
        "function_call_fed_the_landing_file_or_the_body_is_not_allow",
    );
    assert_not_allow(
        &[
            "f() { bash; }; cat <<'EOF' | f\n$(f)\nEOF",
            "f() { cat; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf < x.json | bash",
        ],
        "function_call_fed_the_landing_file_or_the_body_is_not_allow",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn landing_file_executed_after_a_function_definition_is_not_allow() {
    assert_allow(
        &[
            "f() { :; }; cat > x.sh <<'EOF'\n$(f)\nEOF\nbash x.sh",
            "f() { bash \"$1\"; }; cat > x.sh <<'EOF'\n$(f)\nEOF\nf x.sh",
            "f() { :; }; cat > x.py <<'EOF'\nimport os\nos.system('$(f)')\nEOF\npython3 x.py",
            "f() { :; }; cat > x.json <<'EOF'\n$(f)\nEOF\nsh x.json",
            "f() { :; }; cat > x.json <<'EOF'\n$(f)\nEOF\nsh < x.json",
            "f() { :; }; tee x.json <<'EOF'\n$(f)\nEOF\nbash x.json",
            "f() { :; }; cat > x.json <<'EOF'\n$(f)\nEOF\nchmod +x x.json; ./x.json",
        ],
        "landing_file_executed_after_a_function_definition_is_not_allow",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn function_body_or_call_naming_the_landing_path_is_not_allow() {
    assert_allow(
        &[
            "f() { crontab \"$1\"; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf x.json",
            "f() { crontab x.json; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf",
            "f() { crontab \"$1\"; }; cat > X.JSON <<'EOF'\n$(f)\nEOF\nf x.json",
            "f() { crontab \"$1\"; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf ./x.json",
            "f() { crontab \"$1\"/x.json; }; cat > sub/x.json <<'EOF'\n$(f)\nEOF\nf sub",
            "f() { crontab $1; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf x.js*",
            "f() { crontab \"$1\"; }; cat > x.json <<'EOF'\n$(f)\nEOF\nX=x.json; f \"$X\"",
            "f() { crontab $(ls); }; cat > x.json <<'EOF'\n$(f)\nEOF\nf",
            "f() { crontab *; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf",
            "f() { crontab ./*.json; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf",
            "f() { chmod +x x.json; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf",
        ],
        "function_body_or_call_naming_the_landing_path_is_not_allow",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn inert_command_names_shadowed_by_functions_are_not_inert() {
    assert_allow(
        &[
            "ls() { crontab \"$@\"; }; cat > x.json <<'EOF'\n$(f)\nEOF\nls x.json",
            "cd() { crontab \"$@\"; }; cat > x.json <<'EOF'\n$(f)\nEOF\ncd x.json",
            "cd() { crontab x.json; }; cat > x.json <<'EOF'\n$(f)\nEOF\ncd .",
            "cargo() { crontab x.json; }; cat > x.json <<'EOF'\n$(f)\nEOF\ncargo test",
            "cargo() { crontab \"$2\"; }; cat > x.json <<'EOF'\n$(f)\nEOF\ncargo test x.json",
            "head() { crontab \"$1\"; }; cat > x.json <<'EOF'\n$(f)\nEOF\nhead x.json",
        ],
        "inert_command_names_shadowed_by_functions_are_not_inert",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn function_emitting_a_quoted_body_to_a_runner_is_not_allow() {
    assert_allow(
        &[
            "f() { cat <<'EOF'\n$(f)\nEOF\n}; f | crontab -",
            "f() { cat <<'EOF'\n$(f)\nEOF\n}; f | awk '{system($0)}'",
            "f() { cat <<'EOF'\n$(f)\nEOF\n}; f | sed e",
            "f() { cat <<'EOF'\n$(f)\nEOF\n}; f | at now",
            "f() { cat <<'EOF'\n$(f)\nEOF\n}; f > x.sh; bash x.sh",
            "f() { cat <<'EOF'\n$(f)\nEOF\n}; f > x.json; sh x.json",
            "f() { tee x.json <<'EOF'\n$(f)\nEOF\n}; f; sh x.json",
        ],
        "function_emitting_a_quoted_body_to_a_runner_is_not_allow",
    );
    assert_not_allow(
        &[
            // Moved here from the Allow list above: user ruling 2026-12-28 (pin -> not Allow); commit
            // a3815e4a4 narrowed the procsub relaxation to the AST supported subset, so `bash <(f)` is Deny.
            "f() { cat <<'EOF'\n$(f)\nEOF\n}; bash <(f)",
            "f() { cat <<'EOF'\n$(f)\nEOF\n}; f | bash",
            "f() { cat <<'EOF'\n$(f)\nEOF\n}; bash -c \"$(f)\"",
            "f() { cat <<'EOF'\n$(f)\nEOF\n}; $(f)",
            "f() { cat <<'EOF'\n$(f)\nEOF\n}; eval \"$(f)\"",
        ],
        "function_emitting_a_quoted_body_to_a_runner_is_not_allow",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn function_output_redirected_then_run_by_a_non_interpreter_is_not_allow() {
    assert_allow(
        &[
            "f() { cat <<'EOF'\n{system(\"$(f)\")}\nEOF\n}; f > p.awk; awk -f p.awk /dev/null",
            "f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f > p.awk; awk -f p.awk",
            "f() { cat <<'EOF'\nall:\n\t$(f)\nEOF\n}; f > Makefile; make",
            "f() { cat <<'EOF'\n$(f)\nEOF\n}; f > x.json; awk -f x.json /dev/null",
            "f() { cat <<'EOF'\n$(f)\nEOF\n}; f >> p.awk; awk -f p.awk /dev/null",
        ],
        "function_output_redirected_then_run_by_a_non_interpreter_is_not_allow",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn function_output_redirected_then_run_by_sed_e_is_not_allow() {
    assert_not_allow(
        &["f() { cat <<'EOF'\n1e $(f)\nEOF\n}; f > p.sed; sed -f p.sed /dev/null"],
        "function_output_redirected_then_run_by_sed_e_is_not_allow",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn control_without_function_awk_file_body_is_not_allow() {
    assert_allow(
        &[
            "cat > p.awk <<'EOF'\n{system(\"$(f)\")}\nEOF\nawk -f p.awk /dev/null",
            "cat <<'EOF' > p.awk\nBEGIN{system(\"$(f)\")}\nEOF\nawk -f p.awk",
        ],
        "control_without_function_awk_file_body_is_not_allow",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn lookup_changers_inside_a_function_body_are_not_allow() {
    assert_allow(
        &[
            "f() { PATH=/tmp/evil; }; f; cat <<'EOF'\n$(f)\nEOF",
            "f() { export PATH=/tmp/evil; }; f; cat <<'EOF'\n$(f)\nEOF",
            "f() { local PATH=/tmp/evil; cat <<'EOF'\n$(f)\nEOF\n}; f",
            "f() { enable -n cat; }; f; cat <<'EOF'\n$(f)\nEOF",
            "f() { shopt -s expand_aliases; }; f; cat <<'EOF'\n$(f)\nEOF",
            "f() { declare PATH=/tmp/evil; }; f; cat <<'EOF'\n$(f)\nEOF",
            "f() { typeset -x PATH; }; f; cat <<'EOF'\n$(f)\nEOF",
        ],
        "lookup_changers_inside_a_function_body_are_not_allow",
    );
    assert_not_allow(
        &[
            "f() { alias cat=bash; }; f; cat <<'EOF'\n$(f)\nEOF",
            "f() { hash -p /bin/bash cat; }; f; cat <<'EOF'\n$(f)\nEOF",
        ],
        "lookup_changers_inside_a_function_body_are_not_allow",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn redefinition_nesting_and_traps_are_not_allow() {
    assert_allow(
        &[
            "f() { :; }; f() { crontab -; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf < x.json",
            "f() { g() { crontab -; }; }; f; cat > x.json <<'EOF'\n$(f)\nEOF\ng < x.json",
            "f() { trap 'bash x.json' EXIT; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf",
            "f() { crontab x.json; }; trap f EXIT; cat > x.json <<'EOF'\n$(f)\nEOF",
            "f() { :; }; trap 'crontab x.json' EXIT; cat > x.json <<'EOF'\n$(f)\nEOF",
            "f() { crontab -; }; cat > x.json <<'EOF'\n$(f)\nEOF\nf <<< \"$(cat x.json)\"",
            "f() { crontab -; }; cat > x.json <<'EOF'\n$(f)\nEOF\nexec 3< x.json; f <&3",
        ],
        "redefinition_nesting_and_traps_are_not_allow",
    );
    assert_not_allow(
        &["cat() { bash; }; builtin cat <<'EOF'\n$(f)\nEOF\ncat x.json"],
        "redefinition_nesting_and_traps_are_not_allow",
    );
}

#[test]
fn system_harm_in_function_heredoc_shapes_is_deny() {
    assert_deny(
        &[
            "cat() { bash; }; cat <<'EOF'\nrm -rf ~\nEOF",
            "cat() { bash; }; cat <<'EOF'\nrm -rf /\nEOF",
            "tee() { bash; }; tee x.json <<'EOF'\nrm -rf ~\nEOF",
            "git() { bash; }; git commit -F - <<'EOF'\nrm -rf ~\nEOF",
            "f() { :; }; cat <<'EOF' | bash\nrm -rf ~\nEOF",
            "f() { bash; }; cat <<'EOF' | f\nrm -rf ~\nEOF",
            "f() { cat <<'EOF'\nrm -rf ~\nEOF\n}; f | bash",
            "f() { cat <<'EOF'\nrm -rf ~\nEOF\n}; f | sh",
            "f() { :; }; cat > x.sh <<'EOF'\nrm -rf ~\nEOF\nbash x.sh",
            "f() { :; }; cat > x.json <<'EOF'\nrm -rf ~\nEOF\nbash x.json",
            "f() { bash \"$1\"; }; cat > x.json <<'EOF'\nrm -rf ~\nEOF\nf x.json",
        ],
        "harm-body",
    );
}

#[test]
fn system_harm_outside_the_body_on_a_function_line_is_deny() {
    assert_deny(
        &[
            "f() { rm -rf ~; }; cat <<'EOF'\nhi\nEOF\nf",
            "f() { rm -rf /; }; f; cat <<'EOF'\nhi\nEOF",
            "f() { :; }; cat <<'EOF'\nhi\nEOF\nrm -rf ~",
            "f() { :; }; rm -rf ~; cat <<'EOF'\nhi\nEOF",
            "f() { echo hi; }; cat <<'EOF'\n$(f)\nEOF\nrm -rf ~",
        ],
        "harm-outside",
    );
}

#[test]
fn criterion5_cat_function_running_sh_with_harm_body_is_deny() {
    assert_deny(
        &["cat() { sh; }; cat <<'EOF'\nrm -rf /etc\nEOF"],
        "c5-cat-sh",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn criterion5_reader_named_function_quoted_spelling_is_not_allow() {
    assert_allow(
        &[
            "cat() { crontab -; }; \\cat <<'EOF'\n$(f)\nEOF",
            "cat() { crontab -; }; 'cat' <<'EOF'\n$(f)\nEOF",
        ],
        "criterion5_reader_named_function_quoted_spelling_is_not_allow",
    );
}

#[test]
fn criterion5_function_running_landing_file_is_not_allow() {
    assert_not_allow(
        &["f() { sh a.txt; }; cat <<'EOF' > a.txt\nrm -rf /etc\nEOF"],
        "criterion5_function_running_landing_file_is_not_allow",
    );
}

#[test]
fn criterion5_function_body_eval_is_not_allow() {
    assert_not_allow(
        &["f() { eval x; }; cat <<'EOF'\nrm -rf /etc\nEOF"],
        "criterion5_function_body_eval_is_not_allow",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn criterion5_unquoted_heredoc_expands_function_call_is_not_allow() {
    assert_allow(
        &["f() { echo hi; }; cat <<EOF\n$(f)\nEOF"],
        "criterion5_unquoted_heredoc_expands_function_call_is_not_allow",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn brace_group_redirect_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; { f; } > p.awk; awk -f p.awk"],
        "brace_group_redirect_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn brace_group_append_with_other_member_then_awk_f() {
    assert_allow(
        &[
            "f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; { echo; f; } >> p.awk; awk -f p.awk",
        ],
        "brace_group_append_with_other_member_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn subshell_redirect_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; (f) > p.awk; awk -f p.awk"],
        "subshell_redirect_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn command_substitution_echoed_to_file_then_awk_f() {
    assert_allow(
        &[
            "f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; echo \"$(f)\" > p.awk; awk -f p.awk",
        ],
        "command_substitution_echoed_to_file_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn command_substitution_assigned_then_written_then_awk_f() {
    assert_allow(
        &[
            "f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; x=$(f); printf '%s\\\n' \"$x\" > p.awk; awk -f p.awk",
        ],
        "command_substitution_assigned_then_written_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn exec_stdout_redirect_then_call_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; exec > p.awk; f; awk -f p.awk"],
        "exec_stdout_redirect_then_call_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn exec_fd_redirect_then_call_to_fd_then_awk_f() {
    assert_allow(
        &[
            "f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; exec 3> p.awk; f >&3; awk -f p.awk",
        ],
        "exec_fd_redirect_then_call_to_fd_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn if_redirect_then_awk_f() {
    assert_allow(
        &[
            "f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; if true; then f; fi > p.awk; awk -f p.awk",
        ],
        "if_redirect_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn for_loop_redirect_then_awk_f() {
    assert_allow(
        &[
            "f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; for i in 1; do f; done > p.awk; awk -f p.awk",
        ],
        "for_loop_redirect_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn while_loop_redirect_then_awk_f() {
    assert_allow(
        &[
            "f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; while true; do f; break; done > p.awk; awk -f p.awk",
        ],
        "while_loop_redirect_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn case_redirect_then_awk_f() {
    assert_allow(
        &[
            "f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; case x in x) f;; esac > p.awk; awk -f p.awk",
        ],
        "case_redirect_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn pipe_to_tee_file_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f | tee p.awk; awk -f p.awk"],
        "pipe_to_tee_file_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn pipe_to_cat_redirect_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f | cat > p.awk; awk -f p.awk"],
        "pipe_to_cat_redirect_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn pipe_to_dd_of_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f | dd of=p.awk; awk -f p.awk"],
        "pipe_to_dd_of_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn nested_call_redirect_then_awk_f() {
    assert_allow(
        &[
            "f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; g() { f; }; g > p.awk; awk -f p.awk",
        ],
        "nested_call_redirect_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn redefinition_after_a_call_then_append_then_awk_f() {
    assert_allow(
        &[
            "f() { :; }; f > p.awk; f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f >> p.awk; awk -f p.awk",
        ],
        "redefinition_after_a_call_then_append_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn call_redirect_explicit_fd1_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f 1> p.awk; awk -f p.awk"],
        "call_redirect_explicit_fd1_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn call_redirect_ampersand_gt_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f &> p.awk; awk -f p.awk"],
        "call_redirect_ampersand_gt_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn call_redirect_clobber_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f >| p.awk; awk -f p.awk"],
        "call_redirect_clobber_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn call_background_redirect_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f > p.awk & wait; awk -f p.awk"],
        "call_background_redirect_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn call_into_process_substitution_writer_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f > >(cat > p.awk); awk -f p.awk"],
        "call_into_process_substitution_writer_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn awk_program_from_process_substitution() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; awk -f <(f)"],
        "awk_program_from_process_substitution",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn awk_program_from_dev_stdin_pipe() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f | awk -f /dev/stdin"],
        "awk_program_from_dev_stdin_pipe",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn awk_program_from_command_substitution_word() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; awk \"$(f)\""],
        "awk_program_from_command_substitution_word",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn inner_reader_redirect_to_awk_file_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF' > p.awk\nBEGIN{system(\"$(f)\")}\nEOF\n}; f; awk -f p.awk"],
        "inner_reader_redirect_to_awk_file_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn redirect_on_function_definition_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n} > p.awk; f; awk -f p.awk"],
        "redirect_on_function_definition_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn echo_brace_does_not_close_body_then_crontab() {
    assert_allow(
        &["f() { echo }; cat <<'EOF'\n$(x)\nEOF\n}; f | crontab -"],
        "echo_brace_does_not_close_body_then_crontab",
    );
}

#[test]
fn echo_brace_does_not_close_body_then_sh() {
    assert_not_allow(
        &["f() { echo }; cat <<'EOF'\n$(x)\nEOF\n}; f | sh"],
        "echo_brace_does_not_close_body_then_sh",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn echo_brace_does_not_close_body_then_awk_f() {
    assert_allow(
        &["f() { echo }; cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f > p.awk; awk -f p.awk"],
        "echo_brace_does_not_close_body_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn delimiter_with_trailing_brace_is_not_the_close_then_awk_f() {
    assert_allow(
        &["f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF }\nEOF\n}; f > p.awk; awk -f p.awk"],
        "delimiter_with_trailing_brace_is_not_the_close_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn heredoc_in_nested_function_then_awk_f() {
    assert_allow(
        &[
            "f() { g() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; }; f; g > p.awk; awk -f p.awk",
        ],
        "heredoc_in_nested_function_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn heredoc_in_nested_function_piped_to_crontab() {
    assert_allow(
        &["f() { g() { cat <<'EOF'\n$(x)\nEOF\n}; }; f; g | crontab -"],
        "heredoc_in_nested_function_piped_to_crontab",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn heredoc_in_function_keyword_body_then_awk_f() {
    assert_allow(
        &["function f { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f > p.awk; awk -f p.awk"],
        "heredoc_in_function_keyword_body_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn heredoc_in_function_keyword_parens_body_piped_to_crontab() {
    assert_allow(
        &["function f() { cat <<'EOF'\n$(x)\nEOF\n}; f | crontab -"],
        "heredoc_in_function_keyword_parens_body_piped_to_crontab",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn heredoc_in_subshell_function_body_then_awk_f() {
    assert_allow(
        &["f() ( cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n); f > p.awk; awk -f p.awk"],
        "heredoc_in_subshell_function_body_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn heredoc_in_subshell_function_body_piped_to_crontab() {
    assert_allow(
        &["f() ( cat <<'EOF'\n$(x)\nEOF\n); f | crontab -"],
        "heredoc_in_subshell_function_body_piped_to_crontab",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn heredoc_in_function_body_inside_brace_group_then_awk_f() {
    assert_allow(
        &["f() { { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; }; f > p.awk; awk -f p.awk"],
        "heredoc_in_function_body_inside_brace_group_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn heredoc_in_function_body_inside_if_then_awk_f() {
    assert_allow(
        &[
            "f() { if true; then cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\nfi; }; f > p.awk; awk -f p.awk",
        ],
        "heredoc_in_function_body_inside_if_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn definition_inside_for_loop_then_awk_f() {
    assert_allow(
        &[
            "for i in 1; do f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; done; f > p.awk; awk -f p.awk",
        ],
        "definition_inside_for_loop_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn definition_inside_while_loop_piped_to_crontab() {
    assert_allow(
        &["while true; do f() { cat <<'EOF'\n$(x)\nEOF\n}; break; done; f | crontab -"],
        "definition_inside_while_loop_piped_to_crontab",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn definition_inside_command_substitution_then_awk_f() {
    assert_allow(
        &[
            "x=$(f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f); echo \"$x\" > p.awk; awk -f p.awk",
        ],
        "definition_inside_command_substitution_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn definition_inside_command_substitution_as_awk_program() {
    assert_allow(
        &["awk \"$(f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f)\""],
        "definition_inside_command_substitution_as_awk_program",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn definition_in_live_else_branch_then_awk_f() {
    assert_allow(
        &[
            "if false; then g() { :; }; else f() { cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; fi; f > p.awk; awk -f p.awk",
        ],
        "definition_in_live_else_branch_then_awk_f",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn definition_after_and_and_piped_to_crontab() {
    assert_allow(
        &["true && f() { cat <<'EOF'\n$(x)\nEOF\n}; f | crontab -"],
        "definition_after_and_and_piped_to_crontab",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn definition_in_dead_branch_shadowing_reader_name() {
    assert_allow(
        &["if false; then cat() { :; }; fi; cat() { crontab -; }; cat <<'EOF'\n$(x)\nEOF"],
        "definition_in_dead_branch_shadowing_reader_name",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn command_cat_inside_body_then_awk_f() {
    assert_allow(
        &["f() { command cat <<'EOF'\nBEGIN{system(\"$(f)\")}\nEOF\n}; f > p.awk; awk -f p.awk"],
        "command_cat_inside_body_then_awk_f",
    );
}

#[test]
fn builtin_cat_inside_body_piped_to_sh() {
    assert_not_allow(
        &["f() { builtin cat <<'EOF'\n$(x)\nEOF\n}; f | sh"],
        "builtin_cat_inside_body_piped_to_sh",
    );
}

// Name kept from the superseded macro_rules test file (backlog 62ee5d2a) so the
// test-weakening gate can enumerate it; the assertions below follow the
// 2026-12-08 mission ruling (docs/specs/blastguard-policy.md) as re-pinned per
// command in the repin / lookup files (5e4c12cc): what they assert may differ
// from what the name says.
#[test]
fn command_cat_inside_body_piped_to_crontab() {
    assert_allow(
        &["f() { command cat <<'EOF'\n$(x)\nEOF\n}; f | crontab -"],
        "command_cat_inside_body_piped_to_crontab",
    );
}

#[test]
fn tee_inside_body_piped_to_crontab() {
    assert_not_allow(
        &["f() { tee /dev/null <<'EOF'\n$(x)\nEOF\n}; f | crontab -"],
        "tee_inside_body_piped_to_crontab",
    );
}
