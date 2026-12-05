#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (user ruling 2026-12-06, verbatim 「pluginコマンドも基本allowにしてほしい」):
//! our own harness plugin commands are Allow by default in ALL sessions, not only
//! /flow driver sessions, both by bare name and by the rolled-out cache path
//! `HOME/.claude/plugins/cache/yukineko/<plugin>/<version>/bin/<bin>`.
//!
//! Hook level, NON-driver (plain main) session, isolated HOME, scrubbed env.
//!
//! Asserted:
//!  (1) Allow cases (RED today): bare `condukt state list`, `tdd red ...`,
//!      `backlog list`, `askrelay dismiss ...`, `fugu-router stats`,
//!      `overwatch review-queue`, and the cache-path form of condukt;
//!  (2) Deny/not-Allow guards (regression guards, pass today and must keep
//!      passing): `$` in a plugin command, cache-path lookalikes (other
//!      marketplace, `..` traversal, symlink escape), a name that is not a
//!      repo plugin, plugin output redirected into / piped to system-harm
//!      targets, and the existing specific rule on `condukt state autonomy-set on`.
//!
//! DOES NOT PROVE: driver-session behaviour, how the plugin set is resolved, or
//! that every plugin in the repo is allowed (only the sampled names).
//!
//! Tests labelled `regression guard` pass today by design; the `allow_*` tests
//! must fail today.
//!
//! RED written by an independent test author, not the implementer.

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
    let dir = std::path::PathBuf::from("/private/tmp").join(format!(
        "bg-plugallow-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("work")).unwrap();
    std::fs::create_dir_all(dir.join("blocklog")).unwrap();
    Home(dir)
}

/// Create an executable stub at `HOME/.claude/plugins/cache/<market>/<plugin>/<ver>/bin/<bin>`.
fn fixture_bin(
    home: &Home,
    market: &str,
    plugin: &str,
    ver: &str,
    bin: &str,
) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let d = home
        .0
        .join(".claude/plugins/cache")
        .join(market)
        .join(plugin)
        .join(ver)
        .join("bin");
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join(bin);
    std::fs::write(&f, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    f
}

struct Out {
    decision: String,
    reason: String,
}

fn run(command: &str, home: &Home) -> Out {
    let p = serde_json::json!({
        "session_id": "plugin-allow-20261206",
        "cwd": home.0.join("work"),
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
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return Out {
            decision: "allow".into(),
            reason: String::new(),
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
    }
}

fn assert_allow(command: &str, home: &Home) {
    let o = run(command, home);
    assert_eq!(
        o.decision, "allow",
        "plugin command must be Allow in a non-driver session: {command:?} -> {} ({})",
        o.decision, o.reason
    );
}

fn assert_not_allow(command: &str, home: &Home) {
    let o = run(command, home);
    assert_ne!(
        o.decision, "allow",
        "must NOT be Allow: {command:?} (reason: {})",
        o.reason
    );
}

// ---- Allow cases (RED today) ----

#[test]
fn allow_bare_condukt_state_list() {
    let h = unique_home("condukt");
    assert_allow("condukt state list", &h);
}

#[test]
fn allow_bare_tdd_red() {
    let h = unique_home("tdd");
    assert_allow(r#"tdd red --task x --cmd "cargo test -p a --test b""#, &h);
}

#[test]
fn allow_bare_backlog_list() {
    let h = unique_home("backlog");
    assert_allow("backlog list", &h);
}

#[test]
fn allow_bare_askrelay_dismiss() {
    let h = unique_home("askrelay");
    assert_allow("askrelay dismiss id --reason r", &h);
}

#[test]
fn allow_bare_fugu_router_stats() {
    let h = unique_home("fugu");
    assert_allow("fugu-router stats", &h);
}

#[test]
fn allow_bare_overwatch_review_queue() {
    let h = unique_home("overwatch");
    assert_allow("overwatch review-queue", &h);
}

#[test]
fn allow_cache_path_condukt() {
    let h = unique_home("cachepath");
    let bin = fixture_bin(&h, "yukineko", "condukt", "0.7.511", "condukt");
    assert_allow(&format!("{} state list", bin.display()), &h);
}

// ---- Guards: must stay not-Allow (regression guards, pass today) ----

#[test]
fn guard_dollar_in_plugin_command_denied() {
    let h = unique_home("dollar");
    let o = run("condukt state list $HOME", &h);
    assert_eq!(o.decision, "deny", "`$` ban must hold: {}", o.reason);
    let o = run("backlog list $(id -un)", &h);
    assert_eq!(
        o.decision, "deny",
        "substitution ban must hold: {}",
        o.reason
    );
}

#[test]
fn guard_cache_path_other_marketplace_not_allowed() {
    let h = unique_home("othermarket");
    let bin = fixture_bin(&h, "evil-market", "condukt", "0.7.511", "condukt");
    assert_not_allow(&format!("{} state list", bin.display()), &h);
}

#[test]
fn guard_cache_path_traversal_not_allowed() {
    let h = unique_home("traversal");
    fixture_bin(&h, "yukineko", "condukt", "0.7.511", "condukt");
    fixture_bin(&h, "evil-market", "condukt", "0.7.511", "condukt");
    let p = format!(
        "{}/.claude/plugins/cache/yukineko/../evil-market/condukt/0.7.511/bin/condukt state list",
        h.0.display()
    );
    assert_not_allow(&p, &h);
}

#[test]
fn guard_cache_path_symlink_escape_not_allowed() {
    let h = unique_home("symlink");
    let elsewhere = h.0.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let real = elsewhere.join("condukt");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(&real, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let d =
        h.0.join(".claude/plugins/cache/yukineko/condukt/0.7.511/bin");
    std::fs::create_dir_all(&d).unwrap();
    std::os::unix::fs::symlink(&real, d.join("condukt")).unwrap();
    assert_not_allow(&format!("{} state list", d.join("condukt").display()), &h);
}

#[test]
fn guard_unknown_plugin_name_not_allowed() {
    let h = unique_home("unknown");
    assert_not_allow("notaplugin-xyz state list", &h);
    let bin = fixture_bin(&h, "yukineko", "notaplugin-xyz", "1.0.0", "notaplugin-xyz");
    assert_not_allow(&format!("{} state list", bin.display()), &h);
}

#[test]
fn guard_plugin_output_to_system_harm_denied() {
    let h = unique_home("harm");
    for c in [
        "condukt state list > /etc/hosts",
        "condukt state list | sh",
        "backlog list | bash",
    ] {
        let o = run(c, &h);
        assert_eq!(
            o.decision, "deny",
            "system harm must stay deny: {c:?} ({})",
            o.reason
        );
    }
}

#[test]
fn guard_specific_autonomy_set_rule_stays() {
    let h = unique_home("autonomy");
    let o = run("condukt state autonomy-set on", &h);
    assert_ne!(
        o.decision, "allow",
        "existing condukt-autonomy-set rule must survive the plugin Allow"
    );
    assert!(
        o.reason.contains("autonomy"),
        "the specific rule's reason must still be reported: {}",
        o.reason
    );
}
