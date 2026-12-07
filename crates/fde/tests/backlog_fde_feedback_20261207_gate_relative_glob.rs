// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 再現テスト (fde-feedback 2026-12-07 指摘5): cwd が target の外にあるセッションの Bash が、
//! 相対 glob (`git grep -ln x -- crates/*/Cargo.toml`) を含むだけで
//! 「registered target ... is guarded ... the gate cannot tell whether the call touches it」と
//! deny される。cwd が target の外で、glob が `..` も絶対パスも `~` も含まない相対パス
//! (cwd 起点) なら target には触れ得ないので deny しないことを要求する。
//!
//! 注意: bash_path_resolution.rs の既存契約 (`ls *` を無関係 cwd から deny) とは緊張関係にある。
//! 本テストはより狭い「cwd 配下に閉じる相対 glob + target への symlink が無い cwd」だけを要求する。

mod common;

use serde_json::{json, Value};

use common::{
    code, init_repo_at, pretooluse_payload, run_fde, run_gate, show, write_spec, TempPlace,
};

#[test]
#[ignore = "backlog repro: target 外 cwd の相対 glob (crates/*/Cargo.toml) を fde gate が undetermined として deny する"]
fn relative_glob_from_cwd_outside_target_is_not_denied() {
    let parent = TempPlace::new("fde-fb-glob-parent-");
    let root = init_repo_at(&parent.path.join("target"));
    let state = TempPlace::new("fde-fb-glob-state-");
    let spec_dir = TempPlace::new("fde-fb-glob-spec-");
    let spec = write_spec(&spec_dir.path, "spec.toml", "glob", &[("R1", "one")]);
    let spec = spec.to_str().unwrap().to_string();
    // 未批准で登録 = guarded。
    let out = run_fde(&root, &state.path, &["begin", "--spec", &spec]);
    assert_eq!(code(&out), Some(0), "fixture: begin: {}", show(&out));

    // target と無関係な cwd (別リポジトリ想定)。crates/a/Cargo.toml を持つ。
    let other = TempPlace::new("fde-fb-glob-other-");
    std::fs::create_dir_all(other.path.join("crates/a")).unwrap();
    std::fs::write(other.path.join("crates/a/Cargo.toml"), "[package]\n").unwrap();

    let payload = pretooluse_payload(
        &other.path,
        "Bash",
        json!({"command": "git grep -ln x -- crates/*/Cargo.toml", "description": "repro"}),
    );
    let out = run_gate(&other.path, &state.path, payload.as_bytes());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    let decision = v["hookSpecificOutput"]["permissionDecision"].as_str();
    assert!(
        decision == Some("allow") && code(&out) == Some(0),
        "a relative glob from a cwd outside the target cannot touch it and must be allowed: {}",
        show(&out)
    );
}
