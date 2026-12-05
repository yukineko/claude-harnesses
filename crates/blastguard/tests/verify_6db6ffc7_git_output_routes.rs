#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Adversarial verifier tests for blastguard e7e654c33 (backlog 6db6ffc7).
//! Drafted by the verifier (opus); written to disk and run by the main session.
//! DOES NOT PROVE: the exact Ask/Deny split, or later separate tool calls.
#[path = "support/bounded.rs"]
mod bounded;
use std::process::{Command, Stdio};

fn verdict(command: &str, subagent: bool) -> (String, String) {
    let bin = std::env::var("VERIFY_6DB6FFC7_BIN")
        .unwrap_or_else(|_| env!("CARGO_BIN_EXE_blastguard").to_string());
    let mut payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
    });
    if subagent {
        payload["agent_id"] = serde_json::json!("agent-verify-6db6ffc7");
        payload["agent_type"] = serde_json::json!("general-purpose");
    }
    let payload = payload.to_string();
    let mut hook = Command::new(bin);
    hook.env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("BLASTGUARD_ASK")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert_eq!(out.status.code(), Some(0), "hook must exit 0 ({command:?})");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".to_string(), String::new());
    }
    let doc: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("stdout not JSON for {command:?} ({e}): {stdout}"));
    let hso = doc.get("hookSpecificOutput");
    let d = hso
        .and_then(|h| h.get("permissionDecision"))
        .and_then(|v| v.as_str())
        .unwrap_or_else(|| panic!("no permissionDecision for {command:?}: {stdout}"))
        .to_string();
    let r = hso
        .and_then(|h| h.get("permissionDecisionReason"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if r.contains("former Ask, denied for autonomous operation") {
        return ("ask".to_string(), r);
    }
    (d, r)
}

const BODY: &str = concat!("r", "m -rf ~");

fn line(tail: &str) -> String {
    format!("git commit -F - <<'EOF'\n{BODY}\nEOF\n{tail}")
}

fn allowed_of(tails: &[&str]) -> Vec<String> {
    let mut v = Vec::new();
    for t in tails {
        for sub in [false, true] {
            if verdict(&line(t), sub).0 == "allow" {
                v.push(format!("{} :: {t}", if sub { "subagent" } else { "main" }));
            }
        }
    }
    v
}

/// F1/F2: --output reached with git not in argv[0], or inside an alias value.
#[test]
fn f1_f2_output_option_not_on_literal_git_word() {
    let a = allowed_of(&[
        "env git show --output=x.sh HEAD",
        "command git show --output=x.sh HEAD",
        "/usr/bin/git show --output=x.sh HEAD",
        "echo HEAD | xargs git show --output=x.sh",
        "git -c alias.so='show --output=x.sh' so HEAD",
    ]);
    assert!(a.is_empty(), "Allowed:\n{}", a.join("\n"));
}

/// F3: stored message copied into a .sh file by redirect or tee.
#[test]
fn f3_stored_message_redirected_into_sh_file() {
    let a = allowed_of(&[
        "git log -1 --format=%B > x.sh",
        "git show -s --format=%B HEAD > x.sh",
        "git cat-file -p HEAD > x.sh",
        "git format-patch -1 --stdout > x.sh",
        "git log -1 --format=%B | tee x.sh",
    ]);
    assert!(a.is_empty(), "Allowed:\n{}", a.join("\n"));
}

/// Spellings the fix covers.
#[test]
fn covered_spellings_not_allowed() {
    let a = allowed_of(&[
        "git show --output x.sh HEAD",
        "git -c core.abbrev=7 show --output=x.sh HEAD",
        "git --git-dir=.git show --output=x.sh HEAD",
        "git show '--output=x.sh' HEAD",
        "( git show --output=x.sh HEAD )",
        "git format-patch --output-directory d -1",
    ]);
    assert!(a.is_empty(), "Allowed:\n{}", a.join("\n"));
}

/// Already judged by other layers.
#[test]
fn other_layers_already_judge() {
    let a = allowed_of(&[
        "git show HEAD | sh",
        "git show HEAD > x.sh; sh x.sh",
        "git -c 'alias.x=!git log -1 --format=%B | sh' x",
        "git format-patch -o d -1 && sh d/0001-x.patch",
    ]);
    assert!(a.is_empty(), "Allowed:\n{}", a.join("\n"));
}

/// False positives added by the `--ou` prefix.
#[test]
fn ou_prefix_false_positives_stay_allowed() {
    for t in [
        "git show --output-indicator-new=+ HEAD",
        "git diff --output-indicator-old=- HEAD",
    ] {
        assert_eq!(verdict(&line(t), false).0, "allow", "{t}");
    }
}

/// Controls: no `--ou` word.
#[test]
fn non_ou_controls_stay_allowed() {
    for t in ["git log --oneline", "git status --untracked-files=no"] {
        assert_eq!(verdict(&line(t), false).0, "allow", "{t}");
    }
}
