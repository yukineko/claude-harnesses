//! 閾値の設定ファイル（`$HOME/.parallelguard/config.toml`、または絶対パスの
//! `PARALLELGUARD_CONFIG`）と `parallelguard config` CLI。
//!
//! 9 つの閾値（[`KEYS`]）を平坦な TOML キーで上書きできる。hook 呼び出しごと・monitor の
//! tick ごとに読み直す（キャッシュしない）。ファイルが無ければ [`Thresholds::default`]（現行定数）。
//!
//! # fail-closed
//! 読めない・parse できない・未知のキー・型違い・範囲外（nan / inf / 負値 / 範囲外 / 整数の桁あふれ）・
//! 関係違反（`low_load_psi_below < psi_deny_at`、`calm_below < trigger_io`）は `Err`。
//! **既定値へ黙って戻さない**。gate は `config: ERROR` で deny する（修復用の狭い例外は
//! `main.rs` の gate 側）。範囲は clamp せず拒否する（床なし clamp は「常に合格」になる）。
//! monitor だけは壊れた config のとき既定値で測定・減速を続ける（kill / freeze の閾値は対象外）。
//!
//! # 変更の可視化
//! `set` / `reset` は 1 変更 1 行を `config-history.jsonl`（config と同じディレクトリ）へ
//! 追記する。追記できなければ `set` は失敗しファイルは変わらない（証跡なしに緩めない）。
//! `reset` は復元を実行し history の失敗を stderr に報告する。既定より緩いキーは
//! `show` / `status` に `LOOSENED <key>` で出る。

use std::path::{Path, PathBuf};

use harness_core::verdict::Determination;

/// 既定値（現行定数）。`Thresholds::default()` と `load` / `monitor` の定数の単一の出所。
pub(crate) const DEFAULT_PSI_DENY_AT: f64 = 60.0;
pub(crate) const DEFAULT_MEM_AVAILABLE_MIN_KIB: u64 = 1_048_576;

/// 実効閾値。9 キー。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thresholds {
    /// cpu / memory / io の PSI `some avg10` がこれ以上なら gate は過負荷（%）。
    pub psi_deny_at: f64,
    /// MemAvailable がこれ未満なら gate は過負荷（KiB）。
    pub mem_available_min_kib: u64,
    /// subagent 1 本あたりに見込むコア数。
    pub cores_per_agent: u32,
    /// subagent 1 本あたりに見込む MemAvailable（KiB）。
    pub kib_per_agent: u64,
    /// 低負荷とみなす PSI の上限（未満、%）。
    pub low_load_psi_below: f64,
    /// 低負荷とみなす MemAvailable の下限（以上、KiB）。
    pub low_load_mem_available_min_kib: u64,
    /// monitor: io PSI がこれ以上で disk 発火の候補（%）。
    pub trigger_io: f64,
    /// monitor: 平穏とみなす PSI の上限（未満、%）。
    pub calm_below: f64,
    /// monitor: 発火 / 再開に必要な連続サンプル数。
    pub consecutive: u32,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds {
            psi_deny_at: DEFAULT_PSI_DENY_AT,
            mem_available_min_kib: DEFAULT_MEM_AVAILABLE_MIN_KIB,
            cores_per_agent: crate::load::CORES_PER_AGENT,
            kib_per_agent: crate::load::KIB_PER_AGENT,
            low_load_psi_below: crate::load::LOW_LOAD_PSI_BELOW,
            low_load_mem_available_min_kib: crate::load::LOW_LOAD_MEM_AVAILABLE_MIN_KIB,
            trigger_io: crate::monitor::TRIGGER_IO,
            calm_below: crate::monitor::CALM_BELOW,
            consecutive: crate::monitor::CONSECUTIVE,
        }
    }
}

/// キーの定義（名前・単位・許容範囲・緩い方向・説明）。
pub struct KeySpec {
    pub name: &'static str,
    pub unit: &'static str,
    pub min: f64,
    pub max: f64,
    /// 整数キーか（小数は拒否）。
    pub int: bool,
    /// true: 値が大きいほど緩い。false: 小さいほど緩い。
    pub loose_up: bool,
    pub about: &'static str,
}

/// 9 キー（`Thresholds` のフィールド順）。範囲は試行値で、広げるのは人間の裁定だけ。
pub const KEYS: [KeySpec; 9] = [
    KeySpec {
        name: "psi_deny_at",
        unit: "%",
        min: 25.0,
        max: 80.0,
        int: false,
        loose_up: true,
        about: "gate denies when any PSI some avg10 is at or above this",
    },
    KeySpec {
        name: "mem_available_min_kib",
        unit: "KiB",
        min: 524_288.0,
        max: 16_777_216.0,
        int: true,
        loose_up: false,
        about: "gate denies when MemAvailable is below this",
    },
    KeySpec {
        name: "cores_per_agent",
        unit: "cores",
        min: 2.0,
        max: 16.0,
        int: true,
        loose_up: false,
        about: "cores budgeted per subagent (admission limit)",
    },
    KeySpec {
        name: "kib_per_agent",
        unit: "KiB",
        min: 1_048_576.0,
        max: 16_777_216.0,
        int: true,
        loose_up: false,
        about: "MemAvailable budgeted per subagent (admission limit)",
    },
    KeySpec {
        name: "low_load_psi_below",
        unit: "%",
        min: 1.0,
        max: 50.0,
        int: false,
        loose_up: true,
        about:
            "low load needs every PSI below this; must stay below the gate threshold (psi_deny_at)",
    },
    KeySpec {
        name: "low_load_mem_available_min_kib",
        unit: "KiB",
        min: 2_097_152.0,
        max: 67_108_864.0,
        int: true,
        loose_up: false,
        about: "low load needs MemAvailable at or above this",
    },
    KeySpec {
        name: "trigger_io",
        unit: "%",
        min: 25.0,
        max: 80.0,
        int: false,
        loose_up: true,
        about: "monitor: io PSI at or above this counts as a disk-hot sample",
    },
    KeySpec {
        name: "calm_below",
        unit: "%",
        min: 1.0,
        max: 50.0,
        int: false,
        loose_up: true,
        about:
            "monitor: PSI below this counts as calm; must stay below the io trigger (trigger_io)",
    },
    KeySpec {
        name: "consecutive",
        unit: "samples",
        min: 1.0,
        max: 20.0,
        int: true,
        loose_up: true,
        about: "monitor: consecutive samples needed to trigger or resume",
    },
];

impl Thresholds {
    /// `KEYS` と同じ順の値。
    #[must_use]
    pub fn to_array(&self) -> [f64; 9] {
        [
            self.psi_deny_at,
            self.mem_available_min_kib as f64,
            f64::from(self.cores_per_agent),
            self.kib_per_agent as f64,
            self.low_load_psi_below,
            self.low_load_mem_available_min_kib as f64,
            self.trigger_io,
            self.calm_below,
            f64::from(self.consecutive),
        ]
    }

    /// 範囲検証済みの配列から作る（整数キーは検証で整数と確認済み）。
    fn from_validated(a: [f64; 9]) -> Thresholds {
        Thresholds {
            psi_deny_at: a[0],
            mem_available_min_kib: a[1] as u64,
            cores_per_agent: a[2] as u32,
            kib_per_agent: a[3] as u64,
            low_load_psi_below: a[4],
            low_load_mem_available_min_kib: a[5] as u64,
            trigger_io: a[6],
            calm_below: a[7],
            consecutive: a[8] as u32,
        }
    }
}

/// 読み込み結果。
#[derive(Debug, Clone)]
pub struct Loaded {
    pub thresholds: Thresholds,
    /// ファイルに明示されたキー（`KEYS` 順）。
    pub explicit: [bool; 9],
    pub path: PathBuf,
}

fn key_index(name: &str) -> Option<usize> {
    KEYS.iter().position(|k| k.name == name)
}

fn check_range(idx: usize, v: f64) -> Result<(), String> {
    let k = &KEYS[idx];
    if !v.is_finite() {
        return Err(format!("{}: 有限な数値ではない（{v}）", k.name));
    }
    if v < k.min || v > k.max {
        return Err(format!(
            "{}: {v} は許容範囲外（{} .. {} {}）",
            k.name, k.min, k.max, k.unit
        ));
    }
    if k.int && v.fract() != 0.0 {
        return Err(format!("{}: 整数でなければならない（{v}）", k.name));
    }
    Ok(())
}

/// 範囲は個別に検証済みの前提で、キー間の関係を検証する。
fn check_relations(a: &[f64; 9]) -> Result<(), String> {
    if a[4] >= a[0] {
        return Err(format!(
            "low_load_psi_below（{}）は psi_deny_at（{}）未満でなければならない",
            a[4], a[0]
        ));
    }
    if a[7] >= a[6] {
        return Err(format!(
            "calm_below（{}）は trigger_io（{}）未満でなければならない",
            a[7], a[6]
        ));
    }
    Ok(())
}

/// config の本文を厳密に解釈する。空文字列は「全キー既定」。
pub fn parse_text(text: &str) -> Result<([f64; 9], [bool; 9]), String> {
    let doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| format!("TOML を parse できない: {e}"))?;
    let mut vals = Thresholds::default().to_array();
    let mut explicit = [false; 9];
    for (name, item) in doc.iter() {
        let idx = key_index(name).ok_or_else(|| format!("未知のキー: {name}"))?;
        let v = match item.as_value() {
            Some(toml_edit::Value::Float(f)) if !KEYS[idx].int => *f.value(),
            Some(toml_edit::Value::Integer(i)) => *i.value() as f64,
            _ => {
                return Err(format!(
                    "{name}: 型が違う（{}でなければならない）",
                    if KEYS[idx].int { "整数" } else { "数値" }
                ))
            }
        };
        check_range(idx, v)?;
        vals[idx] = v;
        explicit[idx] = true;
    }
    check_relations(&vals)?;
    Ok((vals, explicit))
}

/// config ファイルのパス。非空の絶対 `PARALLELGUARD_CONFIG`、無ければ
/// `$HOME/.parallelguard/config.toml`（HOME が無ければ state dir と同じく相対）。
/// 非空だが相対の `PARALLELGUARD_CONFIG` は `Err`（黙って既定パスへ倒さない）。
pub fn config_path() -> Result<PathBuf, String> {
    if let Some(raw) = std::env::var_os("PARALLELGUARD_CONFIG").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(raw);
        if p.is_absolute() {
            return Ok(p);
        }
        return Err(format!(
            "PARALLELGUARD_CONFIG は絶対パスでなければならない（{}）",
            p.display()
        ));
    }
    let base = match std::env::var("HOME") {
        Ok(h) if !h.is_empty() => PathBuf::from(h).join(".parallelguard"),
        _ => PathBuf::from(".parallelguard"),
    };
    Ok(base.join("config.toml"))
}

/// 履歴ファイル（config と同じディレクトリ）。
fn history_path(cfg: &Path) -> PathBuf {
    cfg.parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
        .join("config-history.jsonl")
}

fn read_text(path: &Path) -> Result<Option<String>, String> {
    match harness_core::boundary::read_to_string(path) {
        Determination::Known(t) => Ok(t),
        Determination::Undetermined(u) => Err(format!(
            "{} を読めない: {}",
            path.display(),
            u.reason().as_str()
        )),
    }
}

/// 毎回ファイルから読む（キャッシュ禁止）。壊れていれば `Err(原因)`。
pub fn load() -> Result<Loaded, String> {
    load_from(&config_path()?)
}

pub fn load_from(path: &Path) -> Result<Loaded, String> {
    let text = read_text(path)?.unwrap_or_default();
    let (vals, explicit) = parse_text(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Loaded {
        thresholds: Thresholds::from_validated(vals),
        explicit,
        path: path.to_path_buf(),
    })
}

/// 既定より緩いキー（値の出所は問わない）。
#[must_use]
pub fn loosened_keys(t: &Thresholds) -> Vec<&'static str> {
    let d = Thresholds::default().to_array();
    let v = t.to_array();
    KEYS.iter()
        .enumerate()
        .filter(|(i, k)| {
            if k.loose_up {
                v[*i] > d[*i]
            } else {
                v[*i] < d[*i]
            }
        })
        .map(|(_, k)| k.name)
        .collect()
}

fn fmt_value(idx: usize, v: f64) -> String {
    if KEYS[idx].int {
        format!("{}", v as u64)
    } else {
        format!("{v:?}")
    }
}

/// 値の表示（`show` の 1 行に使う）。
#[must_use]
pub fn show_lines(l: &Loaded) -> Vec<String> {
    let v = l.thresholds.to_array();
    let d = Thresholds::default().to_array();
    let loose = loosened_keys(&l.thresholds);
    KEYS.iter()
        .enumerate()
        .map(|(i, k)| {
            let mut s = format!(
                "{:<32} {:<10} {}",
                k.name,
                fmt_value(i, v[i]),
                if l.explicit[i] { "config" } else { "default" }
            );
            if l.explicit[i] {
                s.push_str(&format!("  (default {})", fmt_value(i, d[i])));
            }
            if loose.contains(&k.name) {
                s.push_str(&format!("  LOOSENED {}", k.name));
            }
            s
        })
        .collect()
}

/// `config --help` の本文。
#[must_use]
pub fn help_text() -> String {
    let mut s = String::from(
        "parallelguard config - thresholds of the load gate\n\n\
         usage:\n  \
         parallelguard config set <key> <value>\n  \
         parallelguard config get <key>\n  \
         parallelguard config reset <key>|--all\n  \
         parallelguard config show\n  \
         parallelguard config --help\n\n\
         Changes take effect at the next hook call / monitor tick (no restart).\n\
         Every set / reset appends one line to config-history.jsonl next to the config file.\n\n\
         keys (name, unit, allowed range; values outside the range are rejected, never clamped):\n",
    );
    let d = Thresholds::default().to_array();
    for (i, k) in KEYS.iter().enumerate() {
        s.push_str(&format!(
            "  {:<32} {:<8} range [{}, {}]  default {}  - {}\n",
            k.name,
            k.unit,
            fmt_value(i, k.min),
            fmt_value(i, k.max),
            fmt_value(i, d[i]),
            k.about
        ));
    }
    s.push_str(
        "\nrelations: the low-load PSI limit must be below the gate threshold, and the calm limit\n\
         must be below the io trigger. A broken config makes the gate deny with `config: ERROR`;\n\
         repair it with `config reset --all`.\n",
    );
    s
}

// ------------------------------------------------------------------ CLI

fn session_id() -> String {
    std::env::var("CLAUDE_CODE_SESSION_ID")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn json_num(idx: usize, v: f64) -> serde_json::Value {
    if KEYS[idx].int {
        serde_json::json!(v as u64)
    } else {
        serde_json::json!(v)
    }
}

fn append_history(
    cfg: &Path,
    key: &str,
    old: serde_json::Value,
    new: serde_json::Value,
) -> std::io::Result<()> {
    let rec = serde_json::json!({
        "time": now_secs(),
        "key": key,
        "old": old,
        "new": new,
        "session_id": session_id(),
    });
    harness_core::append::append_line(&history_path(cfg), &rec.to_string())
}

/// 同じディレクトリへ一時ファイルを書いて rename する。
fn atomic_write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let name = path.file_name().map_or_else(
        || "config.toml".into(),
        |n| n.to_string_lossy().into_owned(),
    );
    let tmp = path.with_file_name(format!(".{name}.tmp{}", std::process::id()));
    let res = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

fn parse_value(idx: usize, raw: &str) -> Result<f64, String> {
    let k = &KEYS[idx];
    let v = if k.int {
        raw.trim()
            .parse::<u64>()
            .map_err(|e| format!("{}: 整数として読めない（{raw:?}: {e}）", k.name))? as f64
    } else {
        raw.trim()
            .parse::<f64>()
            .map_err(|e| format!("{}: 数値として読めない（{raw:?}: {e}）", k.name))?
    };
    check_range(idx, v)?;
    Ok(v)
}

const REPAIR: &str =
    "修復するには `parallelguard config reset --all`（config を削除して既定に戻す）";

/// `parallelguard config ...`。終了コードを返す。
#[must_use]
pub fn run_cli(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["--help" | "-h" | "help"] => {
            print!("{}", help_text());
            0
        }
        ["show"] => cmd_show(),
        ["get", key] => cmd_get(key),
        ["set", key, value] => cmd_set(key, value),
        ["reset", "--all"] => cmd_reset_all(),
        ["reset", key] => cmd_reset_key(key),
        _ => {
            eprint!("parallelguard config: 引数が正しくない\n\n{}", help_text());
            2
        }
    }
}

fn cmd_show() -> i32 {
    match load() {
        Ok(l) => {
            println!("config file: {}", l.path.display());
            for line in show_lines(&l) {
                println!("{line}");
            }
            0
        }
        Err(e) => {
            println!("config: ERROR {e}");
            eprintln!("parallelguard config: {REPAIR}");
            1
        }
    }
}

fn cmd_get(key: &str) -> i32 {
    let Some(idx) = key_index(key) else {
        eprintln!("parallelguard config: 未知のキー: {key}");
        return 1;
    };
    match load() {
        Ok(l) => {
            println!("{}", fmt_value(idx, l.thresholds.to_array()[idx]));
            0
        }
        Err(e) => {
            println!("config: ERROR {e}");
            eprintln!("parallelguard config: {REPAIR}");
            1
        }
    }
}

fn cmd_set(key: &str, raw: &str) -> i32 {
    let Some(idx) = key_index(key) else {
        eprintln!("parallelguard config: 未知のキー: {key}");
        return 1;
    };
    let v = match parse_value(idx, raw) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("parallelguard config: 拒否: {e}");
            return 1;
        }
    };
    let path = match config_path() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("parallelguard config: config: ERROR {e}");
            return 1;
        }
    };
    let old_text = match read_text(&path) {
        Ok(t) => t.unwrap_or_default(),
        Err(e) => {
            eprintln!("parallelguard config: config: ERROR {e}");
            return 1;
        }
    };
    let old_eff = parse_text(&old_text).ok().map(|(vals, _)| vals[idx]);
    let mut doc: toml_edit::DocumentMut = match old_text.parse() {
        Ok(d) => d,
        Err(e) => {
            eprintln!(
                "parallelguard config: config: ERROR {} を parse できない: {e}\n{REPAIR}。",
                path.display()
            );
            return 1;
        }
    };
    doc[key] = if KEYS[idx].int {
        toml_edit::value(v as i64)
    } else {
        toml_edit::value(v)
    };
    let new_text = doc.to_string();
    if let Err(e) = parse_text(&new_text) {
        eprintln!("parallelguard config: 拒否（ファイルは変更していない）: {e}\n{REPAIR}（他のキーが壊れている場合）。");
        return 1;
    }
    // 証跡が先。追記できなければ緩めない（config は変更しない）。
    let old_json = old_eff.map_or(serde_json::Value::Null, |o| json_num(idx, o));
    if let Err(e) = append_history(&path, key, old_json, json_num(idx, v)) {
        eprintln!(
            "parallelguard config: history に追記できないため set を中止した（config は変更していない）: {e}"
        );
        return 1;
    }
    if let Err(e) = atomic_write(&path, &new_text) {
        eprintln!(
            "parallelguard config: {} を書けない: {e}（history には記録済みだが config は変更されていない）",
            path.display()
        );
        return 1;
    }
    println!("set {key} = {}", fmt_value(idx, v));
    0
}

fn history_failed(e: &std::io::Error) {
    eprintln!("parallelguard config: history に追記できなかった（復元は実行する）: {e}");
}

fn cmd_reset_key(key: &str) -> i32 {
    let Some(idx) = key_index(key) else {
        eprintln!("parallelguard config: 未知のキー: {key}");
        return 1;
    };
    let path = match config_path() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("parallelguard config: config: ERROR {e}");
            return 1;
        }
    };
    let text = match read_text(&path) {
        Ok(Some(t)) => t,
        Ok(None) => {
            println!("reset {key}: config ファイルが無い（既定のまま）");
            return 0;
        }
        Err(e) => {
            eprintln!("parallelguard config: config: ERROR {e}\n{REPAIR}。");
            return 1;
        }
    };
    let mut doc: toml_edit::DocumentMut = match text.parse() {
        Ok(d) => d,
        Err(e) => {
            eprintln!(
                "parallelguard config: config: ERROR {} を parse できない: {e}\n{REPAIR}。",
                path.display()
            );
            return 1;
        }
    };
    if doc.remove(key).is_none() {
        println!("reset {key}: 設定されていない（既定のまま）");
        return 0;
    }
    let old_json = parse_text(&text)
        .ok()
        .map_or(serde_json::Value::Null, |(v, _)| json_num(idx, v[idx]));
    let def = Thresholds::default().to_array()[idx];
    if let Err(e) = append_history(&path, key, old_json, json_num(idx, def)) {
        history_failed(&e);
    }
    if let Err(e) = atomic_write(&path, &doc.to_string()) {
        eprintln!("parallelguard config: {} を書けない: {e}", path.display());
        return 1;
    }
    println!("reset {key} = {}", fmt_value(idx, def));
    0
}

fn cmd_reset_all() -> i32 {
    let path = match config_path() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("parallelguard config: config: ERROR {e}");
            return 1;
        }
    };
    // 読めない・parse できない場合も削除は試みる（壊れた config の修復口）。
    // 履歴は読めた範囲で 1 変更 1 行（読めなければ `--all` の 1 行）。
    let note_all = |path: &Path| {
        if let Err(e) = append_history(
            path,
            "--all",
            serde_json::Value::Null,
            serde_json::Value::Null,
        ) {
            history_failed(&e);
        }
    };
    match read_text(&path) {
        Ok(None) => {}
        Ok(Some(t)) => match parse_text(&t) {
            Ok((vals, explicit)) => {
                let d = Thresholds::default().to_array();
                for (i, k) in KEYS.iter().enumerate().filter(|(i, _)| explicit[*i]) {
                    if let Err(e) =
                        append_history(&path, k.name, json_num(i, vals[i]), json_num(i, d[i]))
                    {
                        history_failed(&e);
                    }
                }
            }
            Err(_) => note_all(&path),
        },
        Err(_) => note_all(&path),
    }
    match std::fs::remove_file(&path) {
        Ok(()) => {
            println!("reset --all: {} を削除した（全キー既定）", path.display());
            0
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("reset --all: config ファイルが無い（全キー既定）");
            0
        }
        Err(e) => {
            eprintln!(
                "parallelguard config: {} を削除できない: {e}",
                path.display()
            );
            1
        }
    }
}
