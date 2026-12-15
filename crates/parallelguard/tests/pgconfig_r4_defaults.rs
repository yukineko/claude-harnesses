//! pgconfig R4（guard）: config ファイルが無ければ挙動は現行どおり。既定値は現行定数と同一。
//! 独立テスト作成者が書いた。実装前は `config` サブコマンドが無いので落ちてよい。
//!
//! # 契約
//! - `config show` は 9 キーを 1 行ずつ出し、config 無しなら全て出所 `default`、
//!   値は現行定数（60.0, 1048576, 4, 2097152, 20.0, 4194304, 60.0, 20.0, 3）。LOOSENED は出ない。
//! - config 無し（PARALLELGUARD_CONFIG が存在しないファイルを指す）でも、HOME 配下の既定パスでも
//!   `show` は成功し、ファイルを作らない（読むだけで副作用なし）。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod pgconfig_common;
use pgconfig_common::*;

/// show の 1 行から値の数値トークンを取り出す（キー名の後ろの最初の数値）。
fn value_in_line(line: &str, key: &str) -> f64 {
    let rest = &line[key_pos(line, key).unwrap() + key.len()..];
    rest.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .find(|t| t.chars().any(|c| c.is_ascii_digit()))
        .unwrap_or_else(|| panic!("no number after {key}: {line}"))
        .parse::<f64>()
        .unwrap()
}

#[test]
fn show_without_config_reports_current_constants_with_default_source() {
    let fx = Fx::new();
    assert!(fx.cfg_text().is_none());
    let o = fx.config(&["show"]);
    assert_eq!(o.status.code(), Some(0), "{o:?} {}", err(&o));
    let text = out(&o);
    for (i, k) in KEYS.iter().enumerate() {
        let line = text
            .lines()
            .find(|l| key_pos(l, k).is_some())
            .unwrap_or_else(|| panic!("show must list {k}: {text}"));
        assert_eq!(value_in_line(line, k), DEFAULTS[i], "{k}: {line}");
        assert!(line.contains("default"), "{k} source: {line}");
        assert!(
            !line.contains("config)") && !line.contains("source=config"),
            "{line}"
        );
    }
    assert!(!text.contains("LOOSENED"), "{text}");
    assert!(!text.contains("config: ERROR"), "{text}");
    // show は読むだけ: ファイルも history も作らない。
    assert!(fx.cfg_text().is_none(), "show must not create the config");
    assert!(!fx.history_path().exists(), "show must not write history");
}

#[test]
fn show_with_default_home_path_and_no_override_also_reports_defaults() {
    let fx = Fx::new();
    let o = std::process::Command::new(BIN)
        .args(["config", "show"])
        .env("HOME", &fx.home)
        .env_remove("PARALLELGUARD_CONFIG")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    let text = out(&o);
    for (i, k) in KEYS.iter().enumerate() {
        let line = text.lines().find(|l| key_pos(l, k).is_some()).unwrap();
        assert_eq!(value_in_line(line, k), DEFAULTS[i], "{line}");
    }
    assert!(
        !fx.home.join(".parallelguard").join("config.toml").exists(),
        "show must not create $HOME/.parallelguard/config.toml"
    );
}

#[test]
fn gate_without_config_keeps_current_thresholds() {
    let fx = Fx::new();
    // 現行: PSI 59.99 は allow、60 ちょうどは deny。MemAvailable 1GiB ちょうどは allow。
    fx.proc(59.99, 0.0, 0.0, KIB_PER_GIB);
    assert!(is_allow(&fx.gate()));
    fx.proc(60.0, 0.0, 0.0, KIB_PER_GIB);
    assert!(deny_reason(&fx.gate()).is_some());
    fx.proc(0.0, 0.0, 0.0, KIB_PER_GIB - 1);
    assert!(deny_reason(&fx.gate()).is_some());
}
