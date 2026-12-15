//! pgconfig R5: 壊れた config は gate を無効化せず、判定を緩めない（fail-closed）。
//! 独立テスト作成者が書いた。実装者の自己検証ではない。
//!
//! # 実装者が合わせる契約
//! - 壊れた config 下の gate は即 deny（PARALLELGUARD_WAIT_BUDGET_MS を待たない）。reason に
//!   `config: ERROR` を含める。例外判定は overload_reason / queue / ledger より前。
//! - 例外（壊れているときだけ）: tool_name が Bash で、command が「単純コマンド 1 つ」、
//!   第 1 語を canonicalize したものが実行中の gate バイナリ（current_exe の canonicalize）と同一ファイル、
//!   第 2 語が `config`、全語が [A-Za-z0-9_./:=+-] のみで、区切りは単一の空白かタブ。
//!   それ以外は全て deny。deny の reason には `<current_exe> config reset --all` を逐語で含める。
//! - 壊れた config 下の `status` / `config show` は `config: ERROR <cause>` を出し、
//!   `config show` は非 0 終了。status の `subagent admission limit` は 1（admission_limit = 1 相当）。
//! - 正常な config + 過負荷では `{exe} config show` も通常どおり deny（例外は壊れているときだけ）。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod pgconfig_common;
use pgconfig_common::*;
use std::time::{Duration, Instant};

/// 壊れた config の内容（受け入れ基準の列挙）。
const BROKEN: [(&str, &str); 9] = [
    ("unparseable", "this is = = not [toml\n"),
    ("unknown key", "no_such_key = 1\n"),
    ("nan", "psi_deny_at = nan\n"),
    ("inf", "psi_deny_at = inf\n"),
    ("negative", "psi_deny_at = -1\n"),
    ("out of range", "psi_deny_at = 99\n"),
    ("relation", "psi_deny_at = 30\nlow_load_psi_below = 30\n"),
    (
        "overflow",
        "mem_available_min_kib = 99999999999999999999999\n",
    ),
    ("wrong type", "psi_deny_at = \"high\"\n"),
];

fn broken_fx(text: &str) -> Fx {
    let mut fx = Fx::new();
    // 余裕たっぷり（PSI 0・メモリ潤沢）でも deny されること。待ち時間を測るため budget は長くする。
    fx.proc(0.0, 0.0, 0.0, 32 * KIB_PER_GIB);
    fx.budget_ms = 8000;
    fx.write_cfg(text);
    fx
}

#[test]
fn broken_config_makes_gate_deny_immediately_with_config_error() {
    for (name, text) in BROKEN {
        let fx = broken_fx(text);
        let t0 = Instant::now();
        let o = fx.gate();
        let dt = t0.elapsed();
        let reason = deny_reason(&o).unwrap_or_else(|| panic!("{name}: expected deny: {o:?}"));
        assert!(reason.contains("config: ERROR"), "{name}: {reason}");
        assert!(
            dt < Duration::from_secs(1),
            "{name}: deny must not wait for the budget: {dt:?}"
        );
    }
}

#[test]
fn unreadable_config_path_is_broken_and_denies() {
    let mut fx = Fx::new();
    fx.budget_ms = 8000;
    // config パスがディレクトリ = 読めない。
    std::fs::create_dir(&fx.cfg).unwrap();
    let t0 = Instant::now();
    let o = fx.gate();
    let reason = deny_reason(&o).unwrap_or_else(|| panic!("expected deny: {o:?}"));
    assert!(reason.contains("config: ERROR"), "{reason}");
    assert!(t0.elapsed() < Duration::from_secs(1));
}

#[test]
fn missing_config_is_not_broken() {
    let fx = Fx::new();
    assert!(fx.cfg_text().is_none());
    assert!(is_allow(&fx.gate()));
}

// ------------------------------------------------------------ 例外（肯定）

fn assert_exception_allowed(fx: &Fx, cmd: &str) {
    let o = fx.gate_bash(cmd);
    assert!(is_allow(&o), "must be allowed: {cmd:?} -> {o:?}");
}

#[test]
fn exception_allows_gate_binary_config_commands_while_broken() {
    let exe = gate_exe();
    assert!(
        exe.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./:=+-".contains(c)),
        "test precondition: gate path must use only the allowed charset: {exe}"
    );
    let fx = broken_fx("this is = = not [toml\n");
    // 対照: 同じ状況で例外以外の Bash は deny（例外が「全許可」ではないこと。
    // これが無いと、gate が何も止めない実装でも通ってしまう）。
    assert!(
        deny_reason(&fx.gate_bash("echo hi")).is_some(),
        "non-exception Bash must be denied while broken"
    );
    assert_exception_allowed(&fx, &format!("{exe} config reset --all"));
    assert_exception_allowed(&fx, &format!("{exe} config show"));
    assert_exception_allowed(&fx, &format!("{exe} config set psi_deny_at 50"));
    // 区切りはタブでもよい。
    assert_exception_allowed(&fx, &format!("{exe}\tconfig\tshow"));
}

#[test]
fn deny_message_under_broken_config_prints_exact_repair_command() {
    let exe = gate_exe();
    let fx = broken_fx("psi_deny_at = nan\n");
    let reason = deny_reason(&fx.gate_bash("echo hi")).expect("deny");
    assert!(
        reason.contains(&format!("{exe} config reset --all")),
        "reason must print the absolute repair command: {reason}"
    );
    let reason = deny_reason(&fx.gate_tool("Read", serde_json::json!({"file_path": "/tmp/x"})))
        .expect("deny");
    assert!(
        reason.contains(&format!("{exe} config reset --all")),
        "{reason}"
    );
}

// ------------------------------------------------------------ 例外（否定）

fn assert_denied_with_repair(fx: &Fx, cmd: &str) {
    let exe = gate_exe();
    let o = fx.gate_bash(cmd);
    let reason = deny_reason(&o).unwrap_or_else(|| panic!("must be denied: {cmd:?} -> {o:?}"));
    assert!(
        reason.contains(&format!("{exe} config reset --all")),
        "{cmd:?}: {reason}"
    );
}

#[test]
fn exception_rejects_other_paths_and_odd_characters() {
    let exe = gate_exe();
    let fx = broken_fx("psi_deny_at = nan\n");
    // 一時ディレクトリに置いた parallelguard という名前のスクリプト。
    let dir = fx.tmp.path().join("x");
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("parallelguard");
    std::fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert_denied_with_repair(&fx, &format!("{} config show", script.display()));
    assert_denied_with_repair(&fx, "/tmp/x/parallelguard config show");
    assert_denied_with_repair(&fx, "parallelguard config show");
    // 正しい gate バイナリでも、許可文字以外を 1 つでも含めば例外ではない。
    assert_denied_with_repair(&fx, &format!("{exe} config show 'x'"));
    assert_denied_with_repair(&fx, &format!("{exe} config show \"x\""));
    assert_denied_with_repair(&fx, &format!("{exe} config show \\x"));
    assert_denied_with_repair(&fx, &format!("{exe} config show {{a}}"));
    assert_denied_with_repair(&fx, &format!("{exe} config show ~"));
    assert_denied_with_repair(&fx, &format!("{exe} config show *"));
    assert_denied_with_repair(&fx, &format!("{exe} config show ?"));
    assert_denied_with_repair(&fx, &format!("{exe} config show !"));
    assert_denied_with_repair(&fx, &format!("{exe} config show > /tmp/x"));
    assert_denied_with_repair(&fx, &format!("{exe} config show < /tmp/x"));
    assert_denied_with_repair(&fx, &format!("{exe} config show `id`"));
    // 第 2 語が config でない。
    assert_denied_with_repair(&fx, &format!("{exe} status"));
}

#[test]
fn exception_rejects_compound_commands() {
    let exe = gate_exe();
    let fx = broken_fx("psi_deny_at = nan\n");
    for cmd in [
        "parallelguard config show; rm -rf x".to_string(),
        "true && parallelguard config show".to_string(),
        "parallelguard config show | cat".to_string(),
        "parallelguard config $(echo show)".to_string(),
        "parallelguard config show\nrm -rf x".to_string(),
        "parallelguard status".to_string(),
        format!("{exe} config show; rm -rf x"),
        format!("true && {exe} config show"),
        format!("{exe} config show | cat"),
        format!("{exe} config show & rm x"),
        format!("{exe} config $(echo show)"),
        format!("{exe} config show\nrm -rf x"),
        format!("{exe} config show\n"),
    ] {
        assert_denied_with_repair(&fx, &cmd);
    }
}

#[test]
fn exception_does_not_apply_to_non_bash_tools() {
    let fx = broken_fx("psi_deny_at = nan\n");
    let exe = gate_exe();
    let o = fx.gate_tool(
        "Edit",
        serde_json::json!({"file_path": "/tmp/x", "old_string": "a", "new_string": "b",
                           "command": format!("{exe} config reset --all")}),
    );
    assert!(deny_reason(&o).is_some(), "Edit must be denied: {o:?}");
}

#[test]
fn exception_applies_only_while_config_is_broken() {
    let exe = gate_exe();
    let mut fx = Fx::new();
    fx.budget_ms = 300;
    fx.write_cfg("psi_deny_at = 40\n"); // 正常
    fx.proc(90.0, 0.0, 0.0, 8 * KIB_PER_GIB); // 過負荷
    let o = fx.gate_bash(&format!("{exe} config show"));
    let reason = deny_reason(&o).unwrap_or_else(|| panic!("must be denied under overload: {o:?}"));
    assert!(!reason.contains("config: ERROR"), "{reason}");
}

// ------------------------------------------------------------ admission / status / show

#[test]
fn broken_config_admission_limit_is_one_and_status_shows_error() {
    let mut fx = broken_fx("psi_deny_at = nan\n");
    fx.cores = "64".to_string(); // 健全なら「上限なし（低負荷）」になる環境
    let o = fx.status();
    let t = out(&o);
    assert!(t.contains("config: ERROR"), "{t}");
    assert!(
        t.contains("subagent admission limit: 1\n"),
        "admission must be 1: {t}"
    );
}

#[test]
fn broken_config_show_prints_error_and_exits_nonzero() {
    let fx = broken_fx("psi_deny_at = -1\n");
    let o = fx.config(&["show"]);
    assert_ne!(o.status.code(), Some(0), "{o:?}");
    assert!(
        format!("{}{}", out(&o), err(&o)).contains("config: ERROR"),
        "{o:?}"
    );
}

// ------------------------------------------------------------ 境界

#[test]
fn psi_equal_to_threshold_denies_and_mem_equal_to_minimum_allows() {
    let fx = Fx::new();
    fx.write_cfg("psi_deny_at = 40\nmem_available_min_kib = 2097152\n");
    fx.proc(39.99, 0.0, 0.0, 2_097_152);
    assert!(
        is_allow(&fx.gate()),
        "PSI just below + MemAvailable == min must allow"
    );
    fx.proc(40.0, 0.0, 0.0, 2_097_152);
    assert!(
        deny_reason(&fx.gate()).is_some(),
        "PSI == psi_deny_at must deny"
    );
    fx.proc(0.0, 0.0, 0.0, 2_097_151);
    assert!(
        deny_reason(&fx.gate()).is_some(),
        "MemAvailable < min must deny"
    );
}

#[test]
fn set_accepts_both_range_endpoints_of_every_key() {
    for (i, k) in KEYS.iter().enumerate() {
        let (lo, hi) = RANGES[i];
        for v in [lo, hi] {
            let fx = Fx::new();
            let arg = if v.fract() == 0.0 {
                format!("{}", v as u64)
            } else {
                format!("{v}")
            };
            let o = fx.config(&["set", k, &arg]);
            assert_eq!(
                o.status.code(),
                Some(0),
                "set {k} {arg} (range endpoint) must succeed: {} {}",
                out(&o),
                err(&o)
            );
            let g = fx.config(&["get", k]);
            assert_eq!(out(&g).trim().parse::<f64>().unwrap(), v, "get {k}");
        }
    }
}
