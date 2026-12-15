//! pgconfig R3: `parallelguard config set|get|reset|show` CLI（独立テスト作成者が書いた。
//! 実装者の自己検証ではない）。実バイナリを一時 HOME・一時 PARALLELGUARD_CONFIG で起動する。
//!
//! # 実装者が合わせる契約（spec が値を固定していない箇所をここで固定する）
//! - `config get <key>`: stdout に値だけを出す（trim して数値として読めること。50 / 50.0 どちらも可）。
//! - `config show`: 9 キー各 1 行。行は `<key>` と実効値と出所（`default` か `config`）を含む。
//!   既定より緩いキーは行に `LOOSENED <key>` を含める（`status` にも同じ表記）。
//!   緩い方向: psi_deny_at↑, mem_available_min_kib↓, cores_per_agent↓, kib_per_agent↓,
//!   low_load_psi_below↑, low_load_mem_available_min_kib↓, trigger_io↑, consecutive↑, calm_below↑。
//! - history は config と同じディレクトリの `config-history.jsonl`。1 変更 = 1 行の JSON で
//!   フィールドは `time`, `key`, `old`, `new`, `session_id`。old は変更前の実効値、new は変更後の実効値
//!   （reset なら既定値）。session_id は CLAUDE_CODE_SESSION_ID、無ければ "unknown"。
//! - history が追記できない（ここでは config-history.jsonl が「ディレクトリ」）とき:
//!   set は非 0 終了・config ファイル不変。reset は復元を実行し、stderr に history の失敗を報告する
//!   （stderr に `history` を含める）。
//! - 壊れた config: `reset --all` は削除して成功。`reset <key>` は非 0 で、
//!   stdout/stderr のどちらかに `config reset --all` を含めて案内する。ファイルは不変。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod pgconfig_common;
use pgconfig_common::*;

fn ok(o: &std::process::Output) {
    assert_eq!(
        o.status.code(),
        Some(0),
        "stdout={} stderr={}",
        out(o),
        err(o)
    );
}

fn get_f64(fx: &Fx, key: &str) -> f64 {
    let o = fx.config(&["get", key]);
    ok(&o);
    out(&o)
        .trim()
        .parse::<f64>()
        .unwrap_or_else(|_| panic!("get {key}: {:?}", out(&o)))
}

#[test]
fn set_writes_file_and_get_returns_value() {
    let fx = Fx::new();
    ok(&fx.config(&["set", "psi_deny_at", "50"]));
    let text = fx.cfg_text().expect("config file must be written");
    assert!(text.contains("psi_deny_at"), "{text}");
    assert_eq!(get_f64(&fx, "psi_deny_at"), 50.0);
    // 他のキーは既定のまま。
    assert_eq!(get_f64(&fx, "trigger_io"), 60.0);
}

#[test]
fn show_lists_all_nine_keys_with_values_and_sources() {
    let fx = Fx::new();
    ok(&fx.config(&["set", "psi_deny_at", "55"]));
    let o = fx.config(&["show"]);
    ok(&o);
    let text = out(&o);
    for k in KEYS {
        let line = text
            .lines()
            .find(|l| key_pos(l, k).is_some())
            .unwrap_or_else(|| panic!("show must list {k}: {text}"));
        if k == "psi_deny_at" {
            assert!(line.contains("55") && line.contains("config"), "{line}");
        } else {
            assert!(line.contains("default"), "{k}: {line}");
        }
    }
}

#[test]
fn loosened_keys_are_marked_in_show_and_status_and_tightened_are_not() {
    let fx = Fx::new();
    ok(&fx.config(&["set", "psi_deny_at", "70"])); // 既定 60 より緩い
    ok(&fx.config(&["set", "mem_available_min_kib", "524288"])); // 既定より緩い
    ok(&fx.config(&["set", "cores_per_agent", "8"])); // 厳しい（1 agent あたり多く要求）
    for o in [fx.config(&["show"]), fx.status()] {
        let t = out(&o);
        assert!(t.contains("LOOSENED psi_deny_at"), "{t}");
        assert!(t.contains("LOOSENED mem_available_min_kib"), "{t}");
        assert!(!t.contains("LOOSENED cores_per_agent"), "tightened: {t}");
        assert!(!t.contains("LOOSENED trigger_io"), "default: {t}");
    }
}

#[test]
fn tightening_below_default_is_not_loosened() {
    let fx = Fx::new();
    ok(&fx.config(&["set", "psi_deny_at", "40"]));
    let t = out(&fx.config(&["show"]));
    assert!(!t.contains("LOOSENED"), "{t}");
    assert!(!out(&fx.status()).contains("LOOSENED"));
}

#[test]
fn history_append_failure_makes_set_fail_and_leaves_config_unchanged() {
    // 対照: history が書ければ同じ set は成功する（未実装の `config` が非 0 で落ちるだけの
    // 空振りでこのテストが通らないようにする）。
    ok(&Fx::new().config(&["set", "psi_deny_at", "70"]));
    let fx = Fx::new();
    // history パスをディレクトリにして追記を必ず失敗させる。
    std::fs::create_dir(fx.history_path()).unwrap();
    // config ファイル無しの状態から: set は失敗し、ファイルは作られない。
    let o = fx.config(&["set", "psi_deny_at", "70"]);
    assert_ne!(o.status.code(), Some(0), "set must fail: {o:?}");
    assert!(
        err(&o).contains("history"),
        "stderr must name history: {}",
        err(&o)
    );
    assert!(fx.cfg_text().is_none(), "config must not be created");
    // 既存 config がある状態: 内容が 1 バイトも変わらない。
    fx.write_cfg("psi_deny_at = 45\n");
    let o = fx.config(&["set", "psi_deny_at", "70"]);
    assert_ne!(o.status.code(), Some(0), "set must fail: {o:?}");
    assert_eq!(fx.cfg_text().unwrap(), "psi_deny_at = 45\n");
}

#[test]
fn history_append_failure_does_not_block_reset_but_is_reported() {
    let fx = Fx::new();
    fx.write_cfg("psi_deny_at = 70\n");
    std::fs::create_dir(fx.history_path()).unwrap();
    let o = fx.config(&["reset", "psi_deny_at"]);
    // 復元自体は実行される。
    assert_eq!(
        get_f64(&fx, "psi_deny_at"),
        60.0,
        "reset must restore default"
    );
    // 履歴の失敗は stderr に出る。
    assert!(
        err(&o).contains("history"),
        "stderr must report history failure: {}",
        err(&o)
    );
}

#[test]
fn reset_all_removes_an_unparseable_config() {
    let fx = Fx::new();
    fx.write_cfg("this is = = not [toml\n");
    let o = fx.config(&["reset", "--all"]);
    ok(&o);
    assert!(
        fx.cfg_text().map(|t| t.trim().is_empty()).unwrap_or(true),
        "config must be removed or emptied: {:?}",
        fx.cfg_text()
    );
    // 以後は正常に読める。
    assert_eq!(get_f64(&fx, "psi_deny_at"), 60.0);
}

#[test]
fn reset_key_on_unparseable_config_fails_and_points_to_reset_all() {
    let fx = Fx::new();
    fx.write_cfg("this is = = not [toml\n");
    let o = fx.config(&["reset", "psi_deny_at"]);
    assert_ne!(o.status.code(), Some(0), "{o:?}");
    assert!(
        format!("{}{}", out(&o), err(&o)).contains("config reset --all"),
        "must point to reset --all: {o:?}"
    );
    assert_eq!(fx.cfg_text().unwrap(), "this is = = not [toml\n");
}

#[test]
fn reset_key_restores_default_and_reset_all_clears_everything() {
    let fx = Fx::new();
    ok(&fx.config(&["set", "psi_deny_at", "50"]));
    ok(&fx.config(&["set", "trigger_io", "45"]));
    ok(&fx.config(&["reset", "psi_deny_at"]));
    assert_eq!(get_f64(&fx, "psi_deny_at"), 60.0);
    assert_eq!(get_f64(&fx, "trigger_io"), 45.0, "other keys untouched");
    ok(&fx.config(&["reset", "--all"]));
    assert_eq!(get_f64(&fx, "trigger_io"), 60.0);
    let t = out(&fx.config(&["show"]));
    for k in KEYS {
        let line = t.lines().find(|l| key_pos(l, k).is_some()).unwrap();
        assert!(line.contains("default"), "{line}");
    }
}

#[test]
fn set_rejects_invalid_input_and_leaves_file_unchanged() {
    let fx = Fx::new();
    // 緩い方向の関係違反を作る前提（low_load_psi_below=30, calm_below=30）。
    ok(&fx.config(&["set", "low_load_psi_below", "30"]));
    ok(&fx.config(&["set", "calm_below", "30"]));
    let before = fx.cfg_text().unwrap();
    let hist_before = fx.history_lines().len();
    let bad: Vec<(&str, &str)> = vec![
        ("no_such_key", "1"),
        ("psi_deny_at", "abc"),
        ("psi_deny_at", "nan"),
        ("psi_deny_at", "NaN"),
        ("psi_deny_at", "inf"),
        ("psi_deny_at", "-inf"),
        ("psi_deny_at", "-1"),
        ("psi_deny_at", "99"),
        ("psi_deny_at", "24.99"),
        ("psi_deny_at", "80.01"),
        ("psi_deny_at", ""),
        ("mem_available_min_kib", "99999999999999999999999"),
        ("mem_available_min_kib", "524287"),
        ("mem_available_min_kib", "16777217"),
        ("mem_available_min_kib", "-5"),
        ("cores_per_agent", "1"),
        ("cores_per_agent", "17"),
        ("cores_per_agent", "2.5"),
        ("kib_per_agent", "1048575"),
        ("kib_per_agent", "16777217"),
        ("low_load_psi_below", "0.99"),
        ("low_load_psi_below", "50.01"),
        ("low_load_mem_available_min_kib", "2097151"),
        ("low_load_mem_available_min_kib", "67108865"),
        ("trigger_io", "24.99"),
        ("trigger_io", "80.01"),
        ("calm_below", "0.99"),
        ("calm_below", "50.01"),
        ("consecutive", "0"),
        ("consecutive", "21"),
        ("consecutive", "1.5"),
        // 関係違反: low_load_psi_below(30) >= psi_deny_at(25)
        ("psi_deny_at", "25"),
        ("psi_deny_at", "30"),
        // 関係違反: calm_below(30) >= trigger_io(25)
        ("trigger_io", "25"),
        ("trigger_io", "30"),
        // 関係違反: 新しい low_load_psi_below >= psi_deny_at(60)
        ("low_load_psi_below", "50.01"),
    ];
    for (k, v) in bad {
        let o = fx.config(&["set", k, v]);
        assert_ne!(
            o.status.code(),
            Some(0),
            "set {k} {v:?} must be rejected: {o:?}"
        );
        assert_eq!(
            fx.cfg_text().unwrap(),
            before,
            "set {k} {v:?} changed the file"
        );
    }
    assert_eq!(
        fx.history_lines().len(),
        hist_before,
        "rejected sets must not be logged as changes"
    );
}

#[test]
fn set_and_reset_append_one_history_line_each() {
    let fx = Fx::new();
    ok(&fx.config(&["set", "psi_deny_at", "50"]));
    ok(&fx.config(&["set", "psi_deny_at", "45"]));
    ok(&fx.config(&["reset", "psi_deny_at"]));
    let h = fx.history_lines();
    assert_eq!(h.len(), 3, "{h:?}");
    for l in &h {
        assert_eq!(l["key"], "psi_deny_at", "{l}");
        assert_eq!(l["session_id"], SESSION, "{l}");
        assert!(l.get("time").is_some(), "{l}");
    }
    assert_eq!(h[0]["old"].as_f64(), Some(60.0));
    assert_eq!(h[0]["new"].as_f64(), Some(50.0));
    assert_eq!(h[1]["old"].as_f64(), Some(50.0));
    assert_eq!(h[1]["new"].as_f64(), Some(45.0));
    assert_eq!(h[2]["old"].as_f64(), Some(45.0));
    assert_eq!(h[2]["new"].as_f64(), Some(60.0));
}

#[test]
fn history_session_id_is_unknown_without_env() {
    let fx = Fx::new();
    let mut c = std::process::Command::new(BIN);
    c.args(["config", "set", "psi_deny_at", "50"])
        .env("HOME", &fx.home)
        .env("PARALLELGUARD_CONFIG", &fx.cfg)
        .env_remove("CLAUDE_CODE_SESSION_ID");
    assert_eq!(c.output().unwrap().status.code(), Some(0));
    let h = fx.history_lines();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0]["session_id"], "unknown");
}
