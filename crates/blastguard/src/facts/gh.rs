//! `gh` の事実抽出 (gh-migrate, spec §4 / §10)。
//!
//! この層は**事実だけ**を返す。read / mutate / GitHub Actions の分類と Ask の文言は
//! `rules/gh.toml` が持ち、ここは語の位置 (グループ・サブコマンド・`gh api` の
//! 実効メソッド) を取り出すだけ。読めない形 (実行時展開・glob を含む位置、
//! 未知のグローバルフラグ、値の無い `-R`、`gh api` の未知フラグ・エンドポイント無し)
//! は空や既定値に潰さず [`Determination::Undetermined`] にする。
//!
//! 入口は 2 つ。
//! - [`extract_args`]: ラッパー・シェル文字列の剥離後に呼び出し側 (`detect`) が
//!   `gh` の引数列を渡す。**判定の本体はこちら** (旧判定と同じ呼び出し点で、
//!   セグメントごとに評価される)。
//! - [`extract`]: コマンド全文が単一の素の `gh` 呼び出しのときだけ事実を返し、
//!   それ以外 (複合・ラッパー・解析不能) は `Known(None)` (= この family のスコープ外)。
//!   shadow 合成の観測用であり、ラッパー経由の gh は `extract_args` 側が判定する。

use super::kill::{is_assignment, split};
use harness_core::verdict::Determination;

/// `gh` の 1 語。`norm` は引用符・パス修飾を外した語 (グループ / サブコマンド用)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhTok {
    pub raw: String,
    pub norm: String,
    /// `$x` / `$(..)` / バッククオートなど、実行時にしか値が決まらない。
    pub expanded: bool,
    /// 上に加えて glob・括弧・波括弧を含む (グループ / サブコマンドの位置で読めない)。
    pub unreadable: bool,
}

/// `gh` 1 回分の事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhFacts {
    /// 先頭のグローバルフラグが `--version` / `--help` / `-h`。
    pub global_read: bool,
    /// 第 1 語 (`pr` / `api` / ...)。無ければ `None`。
    pub group: Option<String>,
    /// 第 2 語 (`list` / `merge` / ...)。`-R/--repo <v>` と他のフラグを飛ばした最初の語。
    pub sub: Option<String>,
    /// `gh api` の実効 HTTP メソッド (大文字)。明示が無ければフィールドフラグがあれば
    /// `POST`、無ければ `GET`。`gh api` 以外は `None`。
    pub method: Option<String>,
    /// `gh api` のエンドポイントが `/actions/` 配下または `/actions` で終わるか。
    pub actions: bool,
    /// `gh api` のエンドポイント (理由の文言用)。
    pub endpoint: Option<String>,
}

fn empty() -> GhFacts {
    GhFacts {
        global_read: false,
        group: None,
        sub: None,
        method: None,
        actions: false,
        endpoint: None,
    }
}

/// コマンド全文が単一の素の `gh` 呼び出しなら、その事実を返す。
/// それ以外は `Known(None)`。
pub fn extract(command: &str) -> Determination<Option<GhFacts>> {
    let Ok(segments) = split(command) else {
        return Determination::Known(None);
    };
    let [seg] = segments.as_slice() else {
        return Determination::Known(None);
    };
    let start = seg
        .iter()
        .position(|w| !is_assignment(&w.text))
        .unwrap_or(seg.len());
    let Some(first) = seg.get(start) else {
        return Determination::Known(None);
    };
    if first.expanded || first.text.rsplit('/').next() != Some("gh") {
        return Determination::Known(None);
    }
    let toks: Vec<GhTok> = seg[start + 1..]
        .iter()
        .map(|w| GhTok {
            raw: w.text.clone(),
            norm: w.text.clone(),
            expanded: w.expanded,
            unreadable: w.expanded,
        })
        .collect();
    match extract_args(&toks) {
        Determination::Known(f) => Determination::Known(Some(f)),
        // This top-level view re-tokenises the raw string with a splitter that drops
        // redirections (`gh api 2>&1` loses its operand), so it can see a shape the
        // per-segment judgment does not. It is observation only: when it cannot
        // determine the facts it stays out of scope (`NotCovered`) and the
        // authoritative per-segment judgment in `detect` (which is fail-closed on its
        // own Undetermined) decides. It must not turn an unreadable top-level view
        // into a verdict.
        Determination::Undetermined(_) => Determination::Known(None),
    }
}

fn undet_api(why: &str) -> Determination<GhFacts> {
    Determination::undetermined(format!(
        "gh api: {why} — blastguard cannot tell whether this reads or changes GitHub"
    ))
}

/// `gh` の引数列 (`gh` 自身を除く) から事実を抽出する。
pub fn extract_args(rest: &[GhTok]) -> Determination<GhFacts> {
    let mut i = 0;
    while i < rest.len() {
        let t = rest[i].raw.as_str();
        if t == "-R" || t == "--repo" {
            if i + 1 >= rest.len() || rest[i + 1].unreadable {
                return Determination::undetermined("gh: -R/--repo value is missing or unreadable");
            }
            i += 2;
        } else if t.starts_with("--repo=") {
            i += 1;
        } else if t == "--version" || t == "--help" || t == "-h" {
            return Determination::Known(GhFacts {
                global_read: true,
                ..empty()
            });
        } else if t.starts_with('-') {
            return Determination::undetermined(format!(
                "gh {t}: unrecognised global flag — blastguard cannot tell what this does"
            ));
        } else {
            break;
        }
    }
    let Some(group_tok) = rest.get(i) else {
        return Determination::Known(empty());
    };
    if group_tok.unreadable {
        return Determination::undetermined(format!(
            "gh {}: the subcommand is not literal text — blastguard cannot tell what this would do",
            group_tok.raw
        ));
    }
    let group = group_tok.norm.clone();
    let tail = &rest[i + 1..];
    if group == "api" {
        return extract_api(tail);
    }
    let mut sub_tok: Option<&GhTok> = None;
    let mut j = 0;
    while j < tail.len() {
        let t = tail[j].raw.as_str();
        if t == "-R" || t == "--repo" {
            j += 2;
        } else if t.starts_with('-') {
            j += 1;
        } else {
            sub_tok = Some(&tail[j]);
            break;
        }
    }
    if let Some(t) = sub_tok {
        if t.unreadable {
            return Determination::undetermined(format!(
                "gh {group} {}: the subcommand is not literal text — blastguard cannot tell what this would do",
                t.raw
            ));
        }
    }
    Determination::Known(GhFacts {
        group: Some(group),
        sub: sub_tok.map(|t| t.norm.clone()),
        ..empty()
    })
}

fn extract_api(args: &[GhTok]) -> Determination<GhFacts> {
    // (long, short, effect): effect 0 = method, 1 = field, 2 = ignored value.
    const VALUE_FLAGS: &[(&str, &str, u8)] = &[
        ("--method", "-X", 0),
        ("--field", "-F", 1),
        ("--raw-field", "-f", 1),
        ("--input", "", 1),
        ("--header", "-H", 2),
        ("--jq", "-q", 2),
        ("--template", "-t", 2),
        ("--hostname", "", 2),
        ("--cache", "", 2),
        ("--preview", "-p", 2),
    ];
    let mut method: Option<String> = None;
    let mut fields = false;
    let mut endpoint: Option<&GhTok> = None;
    let mut i = 0;
    while i < args.len() {
        let tok = &args[i];
        let t = tok.raw.as_str();
        if tok.expanded && (t.starts_with('-') || endpoint.is_some()) {
            return undet_api("an argument is not literal text");
        }
        let mut matched = false;
        for &(long, short, effect) in VALUE_FLAGS {
            let (value, value_expanded, used): (Option<String>, bool, usize) =
                if t == long || (!short.is_empty() && t == short) {
                    let v = args.get(i + 1);
                    (v.map(|v| v.raw.clone()), v.is_some_and(|v| v.expanded), 2)
                } else if let Some(v) = t.strip_prefix(&format!("{long}=")) {
                    (Some(v.to_string()), false, 1)
                } else if !short.is_empty() && t.starts_with(short) && t.len() > short.len() {
                    (Some(t[short.len()..].to_string()), false, 1)
                } else {
                    continue;
                };
            let Some(value) = value else {
                return undet_api(&format!("{t} has no value"));
            };
            match effect {
                0 => {
                    if value_expanded || value_unresolvable(&value) {
                        return undet_api("the method is not literal text");
                    }
                    method = Some(value.trim_matches(['"', '\'']).to_uppercase());
                }
                1 => fields = true,
                _ => {}
            }
            i += used;
            matched = true;
            break;
        }
        if matched {
            continue;
        }
        if matches!(
            t,
            "--paginate" | "--slurp" | "-i" | "--include" | "--silent" | "--verbose"
        ) {
            i += 1;
            continue;
        }
        if t.starts_with('-') {
            return undet_api(&format!("unrecognised flag {t}"));
        }
        if endpoint.is_none() {
            endpoint = Some(tok);
        }
        i += 1;
    }
    let Some(endpoint) = endpoint else {
        return undet_api("no endpoint given");
    };
    let effective = match (&method, fields) {
        (Some(m), _) => m.clone(),
        (None, true) => "POST".to_string(),
        (None, false) => "GET".to_string(),
    };
    let ep = endpoint.raw.as_str();
    Determination::Known(GhFacts {
        group: Some("api".to_string()),
        method: Some(effective),
        actions: ep.contains("/actions/") || ep.ends_with("/actions"),
        endpoint: Some(ep.to_string()),
        ..empty()
    })
}

/// 値に `$` / バッククオートがあるか (`--method=$M` / `-X$M` の連結形)。
/// 直前のバックスラッシュでエスケープされたものは字面。
pub(crate) fn value_unresolvable(v: &str) -> bool {
    let mut escaped = false;
    for c in v.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '$' | '`' => return true,
            _ => {}
        }
    }
    false
}
