// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 連結した `cd /tmp; fde --version` を拒否すること自体は正しいが、理由が
//! 「subcommand word cannot be statically resolved」なのは誤り(`--version` はリテラル)。
//! Run: `cargo test -p fde --test backlog_20261224_chained_version_deny_reason -- --ignored`.
//!
//! 証明しないこと: 正しい理由の具体的な文言、他の連結形・リダイレクト・環境変数前置の理由、
//! cwd が target の外のときの挙動。

mod common;

use std::io::Write;
use std::process::{Command, Stdio};

use common::{code, fde_bin, pretooluse_payload, show, Engagement, TempPlace};
use serde_json::{json, Value};

const REQS: &[(&str, &str)] = &[("R1", "the fixture requirement")];

#[test]
#[ignore = "backlog RED(923b44e5): 連結した fde --version の拒否理由が cannot be statically resolved になる"]
fn chained_fde_version_deny_reason_is_not_unresolved_subcommand() {
    let e = Engagement::new(REQS);
    e.begin();
    let st = e.fde(&["status"]);
    assert_eq!(code(&st), Some(1), "fixture: unratified: {}", show(&st));

    let home = TempPlace::new("fde-home-");
    let payload = pretooluse_payload(
        e.root(),
        "Bash",
        json!({"command": "cd /tmp; fde --version", "description": "fixture"}),
    );
    let mut child = Command::new(fde_bin())
        .current_dir(e.root())
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .env("HOME", &home.path)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde gate");
    child
        .stdin
        .take()
        .expect("gate stdin")
        .write_all(payload.as_bytes())
        .expect("write payload");
    let out = child.wait_with_output().expect("wait fde gate");

    let v: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("gate stdout is not JSON ({e}): {}", show(&out)));
    let hook = &v["hookSpecificOutput"];
    assert_eq!(
        hook["permissionDecision"].as_str(),
        Some("deny"),
        "chained form stays denied: {}",
        show(&out)
    );
    let reason = hook["permissionDecisionReason"]
        .as_str()
        .unwrap_or_else(|| panic!("no deny reason: {}", show(&out)));
    assert!(
        !reason.contains("cannot be statically resolved"),
        "deny reason names the wrong cause: {reason}"
    );
}
