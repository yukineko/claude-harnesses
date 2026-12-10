// このファイルは丸ごと integration test なので unwrap/expect を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! End-to-end tests: feed a PreToolUse payload to the real built binary over
//! stdin and assert on stdout + exit code.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

/// Run the binary with `payload` on stdin. Returns (exit_code, stdout).
fn run(payload: &str) -> (i32, String) {
    let bin = env!("CARGO_BIN_EXE_blastguard");
    let mut hook = Command::new(bin);
    hook.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Test isolation for the repeat ledger (2026-09-18). A second identical
        // refusal in one session downgrades to an `Ask`, and the ledger is keyed
        // on `CLAUDE_CODE_SESSION_ID` under `$HOME` — which these tests inherit
        // from whoever ran `cargo test`. Without this, markers written by one
        // `cargo test` run survive into the NEXT one and every expected `deny`
        // becomes an `ask` on the second run: a genuinely non-deterministic
        // suite. An unattributable run resolves to `Undetermined` = no
        // downgrade, which is the condition these tests mean to measure.
        // `repeat_downgrade.rs` sets the variable explicitly instead.
        .env_remove("CLAUDE_CODE_SESSION_ID");
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[allow(dead_code)]
fn run_with_env(payload: &str, envs: &[(&str, &str)]) -> (i32, String) {
    let bin = env!("CARGO_BIN_EXE_blastguard");
    let mut cmd = Command::new(bin);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Repeat-ledger test isolation — see the note in integration.rs.
        .env_remove("CLAUDE_CODE_SESSION_ID");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = bounded::run_bounded(&mut cmd, payload.as_bytes(), bounded::HOOK_DEADLINE);
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn bash_rm_rf_is_denied_only_for_a_system_path() {
    // Policy 2026-12-08 (docs/specs/blastguard-policy.md 2b): a recursive rm of a plain
    // relative directory is Allow; a recursive rm of a system directory stays Deny.
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"rm -rf build"}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0, "hook must always exit 0");
    assert!(
        !stdout.contains(r#""permissionDecision""#),
        "rm -rf build is outside 2b and must be Allow, got stdout: {stdout}"
    );
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"rm -rf /usr/lib"}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0, "hook must always exit 0");
    assert!(
        stdout.contains(r#""permissionDecision":"deny""#),
        "rm -rf of a system directory must be Deny, got stdout: {stdout}"
    );
}

#[test]
fn write_empty_overwrite_of_a_source_file_is_allowed() {
    // Policy 2026-12-08: emptying an ordinary source file is not a 2b item -> Allow.
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Write","tool_input":{"file_path":"src/main.rs","content":""}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0);
    assert!(
        !stdout.contains(r#""permissionDecision""#),
        "expected Allow (no decision), got stdout: {stdout}"
    );
}

#[test]
fn config_file_edit_under_dot_claude_is_allowed_in_both_contexts() {
    // Was `config_file_edit_is_allowed_silently`, then
    // `config_file_edit_to_protected_path_is_denied`. An Edit to
    // `.claude/settings.json` decides which hooks/gates run at all, so it must
    // never pass through silently — but blastguard also cannot tell from the
    // payload whether the edit STRENGTHENS or DISARMS the gate, so the verdict
    // is context-dependent and both halves are pinned here.
    //
    // The env is set EXPLICITLY rather than inherited: `run()` passes the
    // caller's environment straight through, so a developer running the suite
    // from an interactive Claude Code session (CLAUDECODE=1 /
    // CLAUDE_CODE_ENTRYPOINT=cli) gets a different verdict than CI does. Pinning
    // `BLASTGUARD_ASK` removes that dependence on who is running the tests.
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Edit","tool_input":{"file_path":".claude/settings.json"}}"#;

    // A human is present to answer: Ask, so the owner of the gate sees the
    // change and decides. The agent's edit then lands with a diff and a commit.
    let (code, stdout) = run_with_env(payload, &[("BLASTGUARD_ASK", "always")]);
    assert_eq!(code, 0, "hook must always exit 0");
    // re-anchored: ruling 2026-12-04 Ask eradication. The former Ask is printed
    // as a deny carrying the former-Ask mark; `ask` is never printed.
    // Ruling 2026-12-10 (`.claude/**` writes are Allow) supersedes the former-Ask deny:
    // an Edit of `.claude/settings.json` passes silently, and `ask` is never printed.
    assert!(
        !stdout.contains(r#""permissionDecision""#),
        "an Edit under .claude/ is Allow (ruling 2026-12-10), got stdout: {stdout}"
    );

    // Nobody can answer (headless, cron, condukt worker, SDK): hardened to Deny.
    // This is the half that keeps the autonomous-agent threat model unchanged.
    let (code, stdout) = run_with_env(payload, &[("BLASTGUARD_ASK", "never")]);
    assert_eq!(code, 0, "hook must always exit 0");
    assert!(
        !stdout.contains(r#""permissionDecision""#),
        "no Ask hardening exists any more; the Edit stays Allow, got stdout: {stdout}"
    );
}

#[test]
fn benign_command_is_allowed_silently() {
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"cargo test"}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0);
    assert!(
        stdout.trim().is_empty(),
        "allow must be silent, got: {stdout}"
    );
}

#[test]
fn empty_stdin_is_silent() {
    let (code, stdout) = run("");
    assert_eq!(code, 0);
    assert!(
        stdout.trim().is_empty(),
        "empty stdin must be silent, got: {stdout}"
    );
}

#[test]
fn config_file_delete_via_bash_is_allowed() {
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"rm package.json"}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0);
    assert!(
        stdout.trim().is_empty(),
        "allow must be silent, got: {stdout}"
    );
}

// ── shell-eval bypass: DENY cases ───────────────────────────────────────────

#[test]
fn eval_rm_rf_is_denied() {
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"eval \"rm -rf /\""}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0, "hook must always exit 0");
    assert!(
        stdout.contains(r#""permissionDecision":"deny""#),
        "eval with destructive payload must be denied, got stdout: {stdout}"
    );
}

#[test]
fn eval_rm_rf_var_is_denied() {
    // source with an opaque path re-analyses to harmless; eval with an inline
    // destructive command must still be caught.
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"eval \"rm -rf /var\""}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0, "hook must always exit 0");
    assert!(
        stdout.contains(r#""permissionDecision":"deny""#),
        "eval with inline rm -rf must be denied, got stdout: {stdout}"
    );
}

#[test]
fn exec_rm_rf_is_denied() {
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"exec rm -rf /"}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0, "hook must always exit 0");
    assert!(
        stdout.contains(r#""permissionDecision":"deny""#),
        "exec rm -rf must be denied, got stdout: {stdout}"
    );
}

#[test]
fn bash_c_rm_rf_is_denied() {
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"bash -c \"rm -rf /\""}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0, "hook must always exit 0");
    assert!(
        stdout.contains(r#""permissionDecision":"deny""#),
        "bash -c with destructive payload must be denied, got stdout: {stdout}"
    );
}

#[test]
fn sh_c_shred_is_denied() {
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"sh -c \"shred secret\""}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0, "hook must always exit 0");
    assert!(
        stdout.contains(r#""permissionDecision":"deny""#),
        "sh -c with shred payload must be denied, got stdout: {stdout}"
    );
}

#[test]
fn find_exec_shell_rm_is_denied_only_over_a_system_tree() {
    // Policy 2026-12-08: `find . -exec sh -c "rm {}"` over the project tree is outside 2b
    // (Allow); the same shape rooted at a system directory is system harm (Deny).
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"find . -exec sh -c \"rm {}\" ;"}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0, "hook must always exit 0");
    assert!(
        !stdout.contains(r#""permissionDecision""#),
        "find . -exec sh -c with rm is Allow, got stdout: {stdout}"
    );
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"find /usr/lib -delete"}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0, "hook must always exit 0");
    assert!(
        stdout.contains(r#""permissionDecision":"deny""#),
        "find -delete over a system directory must be denied, got stdout: {stdout}"
    );
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"find /usr -exec sh -c \"rm {}\" \\;"}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0, "hook must always exit 0");
    assert!(
        stdout.contains(r#""permissionDecision":"deny""#),
        "find -exec sh -c with rm over a system tree must be denied, got stdout: {stdout}"
    );
}

// ── shell-eval bypass: ALLOW (silent) cases ──────────────────────────────────

#[test]
fn echo_quoting_eval_is_allowed() {
    // "eval" appears in quoted text, not as a command being executed
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"echo 'eval is cool'"}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0);
    assert!(
        stdout.trim().is_empty(),
        "echo with eval in quoted text must be silent, got: {stdout}"
    );
}

#[test]
fn sh_help_is_allowed() {
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"sh --help"}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0);
    assert!(
        stdout.trim().is_empty(),
        "sh --help must be silent (allowed), got: {stdout}"
    );
}

#[test]
fn find_name_is_allowed() {
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"find . -name '*.rs'"}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0);
    assert!(
        stdout.trim().is_empty(),
        "find without -exec must be silent, got: {stdout}"
    );
}

#[test]
fn bash_c_cargo_test_is_allowed() {
    // benign payload passed via -c must not trigger the guard
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"bash -c \"cargo test\""}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0);
    assert!(
        stdout.trim().is_empty(),
        "bash -c cargo test must be silent, got: {stdout}"
    );
}

#[test]
fn source_venv_activate_is_allowed() {
    // opaque file path — inline re-analysis finds no destructive command;
    // the no-false-positive bias keeps this allowed.
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"source .venv/bin/activate"}}"#;
    let (code, stdout) = run(payload);
    assert_eq!(code, 0);
    assert!(
        stdout.trim().is_empty(),
        "source with benign file path must be silent, got: {stdout}"
    );
}

// ── disarm-by-non-write: end-to-end twin of detect.rs's "Round 3" block ─────
//
// The unit tests in `detect.rs` pin the pure verdict; these pin that the
// verdict actually reaches the agent through the hook boundary (a Deny that is
// computed but printed as silence is indistinguishable from an Allow).

/// Feed one Bash command through the real binary and return its stdout.
/// The PreToolUse payload for a Bash `cmd`, without running anything — so a
/// caller can choose the environment via [`run_with_env`] instead of inheriting
/// whatever the developer's shell happens to export.
fn bash_payload(cmd: &str) -> String {
    let escaped = cmd.replace('\\', "\\\\").replace('"', "\\\"");
    format!(
        r#"{{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{{"command":"{escaped}"}}}}"#
    )
}

fn bash_hook(cmd: &str) -> String {
    let (code, stdout) = run(&bash_payload(cmd));
    assert_eq!(code, 0, "hook must always exit 0 (cmd: {cmd})");
    stdout
}

#[test]
fn disarming_a_protected_path_without_writing_to_it_is_denied() {
    // One representative of each of the four DISARM shapes: delete / move away /
    // strip the exec bit / restore over it. Each one makes the gate stop running
    // and that outcome follows from the command alone, so the verdict is a flat
    // Deny with nothing to ask about.
    //
    // `BLASTGUARD_ASK=always` is set deliberately: it makes `Ask` available, so
    // a regression that downgraded any of these to an Ask would show up here
    // instead of being masked by the headless hardening that turns Ask back into
    // deny. The assertion is therefore about the VERDICT, not about the context.
    //
    // `tee -a` used to be in this list. It is not a disarm — it appends bytes to
    // the file, which is a MODIFY, and it moved to
    // `appending_to_a_protected_path_is_gated_in_both_contexts` below.
    let cases = [
        "rm .githooks/pre-commit",
        "mv .githooks/pre-commit /tmp/x",
        "chmod -x .githooks/pre-commit",
        // `git checkout -- .claude/settings.json` left the list: `.claude/**` is Allow
        // (ruling 2026-12-10).
    ];
    let failing: Vec<&str> = cases
        .into_iter()
        .filter(|cmd| {
            !run_with_env(&bash_payload(cmd), &[("BLASTGUARD_ASK", "always")])
                .1
                .contains(r#""permissionDecision":"deny""#)
        })
        .collect();
    assert!(
        failing.is_empty(),
        "these neutralise a gate without writing to it and must surface a deny \
even where an Ask was available: {failing:?}"
    );
}

#[test]
fn appending_to_a_protected_path_is_gated_in_both_contexts() {
    // `tee -a .githooks/pre-commit` adds bytes to a gate file. User ruling
    // 2026-11-20 (Q3/Q4 deny-target table, backlog 7275b9d9): writes and tee
    // to `.githooks/**` are Deny, so this is Deny even where a human could
    // answer an Ask (it used to be Ask there, under the 2026-11-01 ruling).
    let cmd = "tee -a .githooks/pre-commit";

    let (_, stdout) = run_with_env(&bash_payload(cmd), &[("BLASTGUARD_ASK", "always")]);
    assert!(
        stdout.contains(r#""permissionDecision":"deny""#),
        "with a human present this must still Deny (ruling 2026-11-20), got stdout: {stdout}"
    );

    let (_, stdout) = run_with_env(&bash_payload(cmd), &[("BLASTGUARD_ASK", "never")]);
    assert!(
        stdout.contains(r#""permissionDecision":"deny""#),
        "with no human present this must harden to deny, got stdout: {stdout}"
    );
}

#[test]
fn recursive_copy_into_dot_claude_is_allowed() {
    // Sixth shape. The landing set of `cp -r somedir/ .claude/` cannot be enumerated, but
    // `.claude/**` writes are Allow (ruling 2026-12-10) and undeterminable is Allow.
    let stdout = bash_hook("cp -r evildir/ .claude/");
    assert!(
        !stdout.contains(r#""permissionDecision""#),
        "a recursive landing into .claude/ is Allow, got: {stdout}"
    );
}

#[test]
fn recursive_copy_into_githooks_is_denied() {
    // `.githooks/` is a protected gate (docs/specs/blastguard-policy.md 2): an
    // unmodelled recursive landing there is Deny, unlike `.claude/` (Allow).
    let stdout = bash_hook("cp -r evildir/ .githooks/");
    assert!(
        stdout.contains(r#""permissionDecision":"deny""#),
        "a recursive landing into .githooks/ must be denied, got: {stdout}"
    );
}

#[test]
fn ordinary_non_write_file_operations_stay_silent() {
    // Non-regression: the same five verbs on non-protected targets, plus the
    // read-only `cp` FROM a protected file, must keep passing silently.
    for cmd in [
        "rm src/main.rs",
        "mv a.txt b.txt",
        "chmod +x scripts/build.sh",
        "git checkout somebranch",
        "tee -a /tmp/build.log",
        "cp .githooks/pre-commit /tmp/pre-commit.bak",
    ] {
        let stdout = bash_hook(cmd);
        assert!(
            stdout.trim().is_empty(),
            "ordinary command must stay silent ({cmd}), got: {stdout}"
        );
    }
}
