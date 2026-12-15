//! pgconfig R6: `parallelguard config --help` が全キー・単位・許容範囲を説明し、README.md /
//! README.ja.md の記述が help と一致する。独立テスト作成者が書いた。実装者の自己検証ではない。
//!
//! # 実装者が合わせる契約（spec が書式を固定していないのでここで固定する）
//! - `config --help` は exit 0 で stdout に出す。サブコマンド `set` `get` `reset` `show` を含む。
//! - キーごとに 1 行（キー名 + 単位 + 許容範囲）。範囲の min と max は、桁区切りなしの 10 進数で
//!   その行に書く（例: `psi_deny_at  %  range [25.0, 80.0]` / `mem_available_min_kib  KiB  range [524288, 16777216]`）。
//!   数値トークンは f64 として読める形（A2 の min/max と等しい値）。
//! - 単位トークン（行に含める）: psi_deny_at / low_load_psi_below / trigger_io / calm_below は `%`、
//!   mem_available_min_kib / kib_per_agent / low_load_mem_available_min_kib は `KiB`、
//!   cores_per_agent は `cores`、consecutive は `samples`。
//! - README.md と README.ja.md の双方に、各キー名と同じ行で A2 の min と max が書かれていること。
//!   さらに、設定ファイルの場所（`config.toml`・`PARALLELGUARD_CONFIG`）、履歴（`config-history.jsonl`）、
//!   `LOOSENED`、fail-closed（`config: ERROR` と `config reset --all`）の説明があること。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod pgconfig_common;
use pgconfig_common::*;

const UNITS: [&str; 9] = ["%", "KiB", "cores", "KiB", "%", "KiB", "%", "%", "samples"];

fn numbers(line: &str) -> Vec<f64> {
    line.split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
        .filter_map(|t| t.trim_end_matches('.').parse::<f64>().ok())
        .collect()
}

fn has_range(text: &str, key: &str, lo: f64, hi: f64) -> bool {
    text.lines().any(|l| {
        key_pos(l, key).is_some() && {
            let n = numbers(&l[key_pos(l, key).unwrap() + key.len()..]);
            n.contains(&lo) && n.contains(&hi)
        }
    })
}

fn help_text() -> String {
    let fx = Fx::new();
    let o = fx.config(&["--help"]);
    assert_eq!(o.status.code(), Some(0), "{o:?} {}", err(&o));
    out(&o)
}

#[test]
fn help_lists_subcommands_keys_units_and_ranges() {
    let t = help_text();
    for sub in ["set", "get", "reset", "show"] {
        assert!(t.contains(sub), "help must mention {sub}: {t}");
    }
    for (i, k) in KEYS.iter().enumerate() {
        let line = key_line(&t, k).unwrap_or_else(|| panic!("help must list {k}: {t}"));
        assert!(
            line.contains(UNITS[i]),
            "{k}: unit {} missing: {line}",
            UNITS[i]
        );
        assert!(
            has_range(&t, k, RANGES[i].0, RANGES[i].1),
            "{k}: range {:?} missing: {line}",
            RANGES[i]
        );
    }
}

fn readme(name: &str) -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[test]
fn readmes_key_names_and_ranges_match_config_help() {
    let help = help_text();
    for name in ["README.md", "README.ja.md"] {
        let r = readme(name);
        for (i, k) in KEYS.iter().enumerate() {
            let (lo, hi) = RANGES[i];
            // help と README が同じ範囲を言っていること（両方が A2 に一致 = 相互に一致）。
            assert!(has_range(&help, k, lo, hi), "help: {k}");
            assert!(
                has_range(&r, k, lo, hi),
                "{name}: {k} range {lo}..{hi} not documented"
            );
        }
    }
}

#[test]
fn readmes_document_location_cli_history_and_fail_closed() {
    for name in ["README.md", "README.ja.md"] {
        let r = readme(name);
        for needle in [
            "config.toml",
            "PARALLELGUARD_CONFIG",
            "config-history.jsonl",
            "LOOSENED",
            "config: ERROR",
            "config reset --all",
            "config set",
            "config show",
        ] {
            assert!(r.contains(needle), "{name} must document {needle:?}");
        }
    }
}
