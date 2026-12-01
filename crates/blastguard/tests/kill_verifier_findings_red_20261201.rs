#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-01: independent verifier findings F1/F2/F3 against the kill migration.
//! Expectations are taken from the verifier's observations (see commit message).
//! Each call gets a private HOME and a fresh session id, so the repeat ledger cannot
//! downgrade anything.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static N: AtomicU64 = AtomicU64::new(0);

fn run(command: &str) -> (String, String) {
    let n = N.fetch_add(1, Ordering::SeqCst);
    let home = std::env::temp_dir().join(format!("bg-killver-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    hook.env("HOME", &home)
        .env(
            "CLAUDE_CODE_SESSION_ID",
            format!("killver-{}-{n}", std::process::id()),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".to_string(), stdout);
    }
    let doc: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {stdout}"));
    let d = doc
        .get("hookSpecificOutput")
        .and_then(|h| h.get("permissionDecision"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| panic!("no permissionDecision in {stdout}"));
    (d, stdout)
}

fn check(forms: &[&str], want: &str) {
    let bad: Vec<String> = forms
        .iter()
        .filter_map(|f| {
            let (got, _) = run(f);
            (got != want).then(|| format!("{f}  => {got} (want {want})"))
        })
        .collect();
    assert!(bad.is_empty(), "wrong decision:\n{}", bad.join("\n"));
}

/// F1: `-1` here is the SIGNAL (SIGHUP), not pid -1. The pid is a runtime expansion
/// (user ruling: Ask), never Deny.
#[test]
fn f1_signal_dash_one_with_runtime_pid_is_ask_not_deny() {
    check(
        &[
            "kill -1 \"$(cat /var/run/nginx.pid)\"",
            "bash -c \"kill -1 \\\"\\$(cat app.pid)\\\"\"",
        ],
        // varexp ban (user ruling 2026-12-01, harness_core::shellexp) supersedes:
        // both commands carry `$(...)`, denied at the hook entrance (was: ask).
        "deny",
    );
}

/// F1: an unclosed quote after a signal `-1` and a literal pid is not pid -1.
#[test]
fn f1_unclosed_quote_after_signal_dash_one_is_not_deny() {
    let (got, out) = run("kill -1 1234 '");
    assert_eq!(
        got, "deny",
        "varexp ban (user ruling 2026-12-01, harness_core::shellexp: unterminated quote is undetermined) supersedes (was: ask or allow): {out}"
    );
}

/// Kept from the earlier RED: pid -1 literal stays Deny.
#[test]
fn f1_control_unclosed_quote_pid_minus_one_stays_deny() {
    check(&["kill -9 '-1"], "deny");
}

/// F2: bash's kill re-reads options after `-0`, so a runtime-expanded word after the
/// signal may be `-s 9`; the literal pid -1 then signals everything.
#[test]
fn f2_signal_zero_with_expanded_word_and_literal_pid_minus_one_is_deny() {
    check(
        &["kill -0 $x -1", "bash -c 'x=\"-s 9\"; kill -0 $x -1'"],
        "deny",
    );
}

/// F2 controls: numeric special parameters cannot carry options, and a double-quoted
/// expansion stays one word (never splits into `-s 9`): both stay Allow.
#[test]
fn f2_controls_probe_signal_stays_allow() {
    check(
        &[
            "kill -0 $$",
            "kill -0 $!",
            "kill -0 $PPID",
            "kill -0 \"$pid\"",
        ],
        // varexp ban (user ruling 2026-12-01, harness_core::shellexp) supersedes:
        // every form carries a `$` expansion, denied at the hook entrance (was: allow).
        "deny",
    );
}

/// User ruling 2026-12-01: an unquoted general variable after `-0` may word-split into
/// `-s 9` (bash re-reads options after the signal), so the signal is undetermined: Ask.
/// varexp ban (user ruling 2026-12-01, harness_core::shellexp) supersedes: the
/// hook entrance denies any such expansion (was: ask).
#[test]
fn f2_unquoted_general_variable_after_signal_zero_is_ask() {
    check(&["kill -0 $pid", "kill -0 ${pid}"], "deny");
}

/// F3: the deny reason itself carries SYSTEM_HARM_MARK (so prefixed/suffixed reasons
/// from other layers are still judged system harm by `contains`).
#[test]
fn f3_kill_all_reason_carries_system_harm_mark() {
    let (got, out) = run("kill -9 -1");
    assert_eq!(got, "deny", "{out}");
    assert!(
        out.contains(blastguard::model::SYSTEM_HARM_MARK),
        "reason must carry SYSTEM_HARM_MARK: {out}"
    );
}

/// `{` is a reserved word only at command position. In argument position `{ ` is just a
/// word, so it must not split the command and hide the literal pid -1 after it.
#[test]
fn brace_in_argument_position_does_not_hide_pid_minus_one() {
    check(
        &[
            "kill -9 { -1 }",
            "kill -9 { -1",
            "kill { -9 -1",
            "kill -s KILL 123 { -1 }",
        ],
        "deny",
    );
}

/// N1: a reserved word only opens command position if it is itself at command position.
/// After `kill -9 then`, `{` is still an argument and must not hide the pid.
#[test]
fn n1_brace_after_reserved_word_in_argument_position_is_deny() {
    check(
        &[
            "kill -9 then { -1 }",
            "kill -9 do { -1 }",
            "kill -9 ! { -1 }",
            "kill -9 time { -1 }",
            "kill -9 if { -1 }",
            "kill then { -1 }",
        ],
        "deny",
    );
}

/// N1 control: a brace group after a reserved word at command position still splits.
#[test]
fn n1_control_brace_group_after_reserved_word_at_command_position() {
    check(&["if true; then { kill -9 -1; }; fi"], "deny");
    check(&["if true; then { kill 1234; }; fi"], "allow");
}

/// N2: a double-quoted expansion that can become several words (`"$@"`, `"${a[@]}"`)
/// is not "one quoted word": it may carry `-s 9`, so the signal is undetermined (Ask).
#[test]
fn n2_multiword_quoted_expansion_after_signal_zero_is_ask() {
    check(
        &[
            "kill -0 \"$@\"",
            "kill -0 \"${a[@]}\"",
            "kill -0 \"${a[*]}\"",
        ],
        // varexp ban (user ruling 2026-12-01, harness_core::shellexp) supersedes:
        // all carry `$` expansions, denied at the hook entrance (was: ask).
        "deny",
    );
}

/// N3: a quoted runtime word that is followed by another word can still be `-s`
/// (with the next word as its argument), so the signal is undetermined.
#[test]
fn n3_quoted_runtime_word_followed_by_words() {
    check(&["kill -0 \"$a\" 9 -1", "kill -0 \"$a\" \"$b\" -1"], "deny");
    // varexp ban (user ruling 2026-12-01, harness_core::shellexp) supersedes:
    // these carry `$` expansions, denied at the hook entrance (was: ask / allow).
    check(
        &["kill -0 \"$a\" \"$b\" \"$c\"", "kill -0 \"$a\" \"$b\""],
        "deny",
    );
    check(&["kill -0 \"$pid\"", "kill -0 $$"], "deny");
}

/// Brace group is a reserved word, not a glob: `{ kill ...; }` is judged like `kill ...`.
#[test]
fn brace_group_kill_is_judged_not_undetermined() {
    check(&["{ kill 1234; }"], "allow");
    // Same split fix as the gh branch (ed1231d1a): a brace group around a non-kill
    // command must not turn into Ask because `{` was read as a glob.
    check(&["{ echo x | tee /tmp/x; }"], "allow");
    check(&["{ kill -9 -1; }"], "deny");
}
