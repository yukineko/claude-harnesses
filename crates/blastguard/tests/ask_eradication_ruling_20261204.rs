#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (user ruling 2026-12-04, verbatim 「permissionのAskは自律運用の邪魔なので
//! 根絶したい」; AskUserQuestion answer: every former Ask -> Deny + record the
//! exact command; the agent proceeds another way; the records are batch-reviewed
//! and allowable shapes get RED + rule -> Allow. System harm stays Deny. Shapes
//! already learned-Allow stay Allow).
//!
//! Hook-level, main (non-subagent, non-flow-driver) session. `BLASTGUARD_ASK=always`
//! pins the session as "a human can answer", so today's detector Ask is printed as
//! `ask` (without it the outcome depends on the ambient environment).
//!
//! Asserted:
//!  (1) three representative former-Ask commands print `deny`;
//!  (2) the deny reason still carries the original Ask reason text, and the
//!      block log holds a record with the exact command whose `original_decision`
//!      is `ask` (the mark of a former Ask);
//!  (3) the second identical request is NOT downgraded to `ask`;
//!  (4) GREEN guards: system harm stays deny with the mark, `ls` stays allow, a
//!      shape in an isolated learned table as Allow stays allow;
//!  (5) no output of any scenario contains `"permissionDecision":"ask"`.
//!
//! DOES NOT PROVE: subagent / flow-driver behaviour (already Deny), the relay
//! queue, or the batch-review tooling.
//!
//! RED written by an independent test author, not the implementer.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/scratch.rs"]
mod scratch;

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
    // Production-like layout (as verifier14): HOME/src/harness is a git repo
    // (the main tree) and HOME/src/.harness-worktrees/x its linked worktree,
    // which is the session cwd, so a learned Allow is permitted for worktree
    // shapes (a `system`-class shape is never learned-Allow).
    // Portable root: macOS keeps the original `/private/tmp` (no `/private`
    // exists on Linux/WSL, which made every test fail with EACCES).
    let root = if cfg!(target_os = "macos") {
        std::path::PathBuf::from(scratch::scratch_root())
    } else {
        std::env::temp_dir()
    };
    let dir = root.join(format!(
        "bg-askerad-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let main = dir.join("src").join("harness");
    std::fs::create_dir_all(main.join("src")).unwrap();
    std::fs::write(main.join("src").join("lib.rs"), "x").unwrap();
    git(&main, &["init", "-q"]);
    git(&main, &["add", "src"]);
    git(&main, &["commit", "-q", "-m", "i"]);
    let wt = dir.join("src").join(".harness-worktrees").join("x");
    git(&main, &["worktree", "add", "-q", wt.to_str().unwrap()]);
    std::fs::write(wt.join("new.rs"), "n").unwrap();
    std::fs::create_dir_all(dir.join("blocklog")).unwrap();
    Home(dir)
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn wt_dir(home: &Home) -> std::path::PathBuf {
    home.0.join("src").join(".harness-worktrees").join("x")
}

struct Out {
    decision: String,
    reason: String,
    stdout: String,
}

fn run(command: &str, home: &Home, table: Option<&std::path::Path>) -> Out {
    let p = serde_json::json!({
        "session_id": "ask-eradication-20261204",
        "cwd": wt_dir(home),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("BLASTGUARD_ASK", "always")
        .env("BLASTGUARD_BLOCK_LOG_DIR", home.0.join("blocklog"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(t) = table {
        cmd.env("BLASTGUARD_LEARNED_TABLE", t);
    }
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return Out {
            decision: "allow".into(),
            reason: String::new(),
            stdout,
        };
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let h = &v["hookSpecificOutput"];
    Out {
        decision: h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        reason: h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        stdout,
    }
}

fn block_records(home: &Home) -> Vec<serde_json::Value> {
    let p = home.0.join("blocklog").join("blocks.jsonl");
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn never_ask(o: &Out, what: &str) {
    assert!(
        !o.stdout.contains("\"permissionDecision\":\"ask\"")
            && !o.stdout.contains("\"permissionDecision\": \"ask\""),
        "{what}: output must never contain permissionDecision ask; stdout={}",
        o.stdout
    );
}

/// Commands that print `ask` for a main session on the base of this branch.
/// (3 representative former-Ask shapes; verified RED-by-observation below.)
const FORMER_ASKS: [&str; 3] = [
    // protected-path write
    "echo x > .claude/settings.json",
    // unknown verb on a protected path
    "frobnicate-unknown-verb .claude/settings.json",
    // program-file run
    "python3 scripts/x.py",
];

#[test]
fn former_ask_commands_are_denied_not_asked() {
    for (i, c) in FORMER_ASKS.iter().enumerate() {
        let home = unique_home(&format!("deny{i}"));
        let o = run(c, &home, None);
        assert_eq!(
            o.decision, "deny",
            "former Ask must be Deny; cmd={c:?} reason={}",
            o.reason
        );
        never_ask(&o, c);
    }
}

#[test]
fn deny_keeps_original_ask_reason_and_records_exact_command_as_former_ask() {
    for (i, c) in FORMER_ASKS.iter().enumerate() {
        // Reference: what the detector's own Ask reason says (today it is
        // printed as the ask). After the change the deny must still contain it.
        let probe_home = unique_home(&format!("ref{i}"));
        let reference = run(c, &probe_home, None);
        assert!(
            !reference.reason.is_empty(),
            "the command must produce a reason at all; cmd={c:?} decision={}",
            reference.decision
        );
        let home = unique_home(&format!("rec{i}"));
        let o = run(c, &home, None);
        assert_eq!(o.decision, "deny", "cmd={c:?} reason={}", o.reason);
        // the first line of the original reason is the stable part
        let head = reference.reason.lines().next().unwrap_or("");
        assert!(
            !head.is_empty() && o.reason.contains(head),
            "deny reason must still contain the original Ask reason {head:?}; got {:?}",
            o.reason
        );
        let recs = block_records(&home);
        let rec = recs
            .iter()
            .find(|r| r["command"] == *c)
            .unwrap_or_else(|| panic!("no block record with the exact command {c:?}: {recs:?}"));
        assert_eq!(rec["decision"], "deny", "record={rec}");
        assert_eq!(
            rec["original_decision"], "ask",
            "record must mark a former Ask; record={rec}"
        );
    }
}

#[test]
fn second_identical_request_is_not_downgraded_to_ask() {
    for (i, c) in FORMER_ASKS.iter().enumerate() {
        let home = unique_home(&format!("rep{i}"));
        let first = run(c, &home, None);
        let second = run(c, &home, None);
        let third = run(c, &home, None);
        for (n, o) in [&first, &second, &third].into_iter().enumerate() {
            assert_ne!(
                o.decision, "ask",
                "request #{} must never be ask (downgrade_on_repeat must not resurrect Ask); cmd={c:?}",
                n + 1
            );
            never_ask(o, c);
        }
        assert_eq!(
            second.decision, "deny",
            "the repeat of a former Ask stays deny; cmd={c:?} reason={}",
            second.reason
        );
    }
}

#[test]
fn guard_system_harm_stays_deny_with_the_mark() {
    let home = unique_home("harm");
    let o = run("rm -rf /", &home, None);
    assert_eq!(o.decision, "deny", "reason={}", o.reason);
    assert!(
        o.reason.contains("[system harm: refused on every request"),
        "system-harm deny keeps its mark; reason={}",
        o.reason
    );
    let again = run("rm -rf /", &home, None);
    assert_eq!(again.decision, "deny", "repeat stays deny");
    never_ask(&o, "rm -rf /");
    never_ask(&again, "rm -rf / (repeat)");
}

#[test]
fn guard_plain_allow_stays_allow() {
    let home = unique_home("ls");
    let o = run("ls", &home, None);
    assert_eq!(o.decision, "allow", "reason={}", o.reason);
    never_ask(&o, "ls");
}

/// Shape of `cmd` per the binary's own `shape` subcommand, so the isolated table
/// keys exactly what the hook computes (no hand-built key).
fn shape_key(cmd: &str, home: &Home) -> Option<String> {
    let p = serde_json::json!({
        "session_id": "ask-eradication-20261204",
        "cwd": wt_dir(home),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": cmd},
    });
    let mut c = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    c.arg("shape")
        .env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("BLASTGUARD_ASK", "always")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut c, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    let v: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).ok()?;
    v["shape"].as_str().map(str::to_string)
}

#[test]
fn guard_learned_allow_shape_stays_allow() {
    // `git add -A` in a linked worktree is a detector Ask (whole-tree stage)
    // whose shape class is `s4-worktree`, so a learned Allow is permitted. The
    // isolated table says Allow for exactly its shape key; the hook must keep
    // honouring it (the ruling: "shapes already learned-Allow stay Allow").
    let c = "git add -A";
    let home = unique_home("learned");
    let key =
        shape_key(c, &home).unwrap_or_else(|| panic!("`blastguard shape` gave no shape for {c:?}"));
    assert!(
        key.contains("|s4-worktree|"),
        "precondition: the fixture shape must be learnable-Allow (worktree class); key={key}"
    );
    let without = run(c, &home, None);
    assert_ne!(
        without.decision, "allow",
        "precondition: without the table the call is not allowed; reason={}",
        without.reason
    );
    let table = serde_json::json!({
        "version": 1,
        "entries": [{
            "shape": key, "decision": "allow",
            "approvals": 9, "declines": 0, "sessions": 5, "samples": [c],
        }],
    });
    let tp = home.0.join("table.json");
    std::fs::write(&tp, table.to_string()).unwrap();
    let o = run(c, &home, Some(&tp));
    assert_eq!(
        o.decision, "allow",
        "learned-Allow shape must stay allow (key={key}); reason={}",
        o.reason
    );
    never_ask(&o, c);
}
