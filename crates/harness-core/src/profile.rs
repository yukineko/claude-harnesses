//! Profile layers (spec harness-wave1 R3): baseline / user / repo の 3 層を
//! **deny の和集合**として合成する。
//!
//! 層ファイルは TOML で、キーは `deny = ["secrets", ...]` と `[egress] allow = [...]`
//! （B3。複数層は積集合）と `[deps] lockfile_only = true|false`（B5。どの層かが true なら有効、
//! false は緩めない）だけ。トップレベル `allow` を含む未知キー・未知カテゴリ・不正 TOML・読めないファイルは **Undetermined** で、
//! 1 層でも Undetermined なら [`compose`] 全体が Undetermined になる
//! （層を黙って空扱いにすると deny が消える = fail-open なので、CLAUDE.md §3 に従い
//! 制限側に倒す）。存在しないファイルだけが [`LayerRead::Absent`]（空層）。
//!
//! 合成は和集合のみなので、層を足しても deny は減らない（単調）。パス解決
//! （HOME が決まらない等）は呼び出し側の責務で、この module は与えられた path を読むだけ。

use std::collections::BTreeSet;
use std::path::Path;

use serde::Deserialize;

use crate::verdict::{Determination, Undet};

/// deny できるカテゴリ。TOML 上の綴りは snake_case 小文字のみ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Secrets,
    Egress,
    ProdDestructive,
    DependencyInstall,
}

/// 1 層の TOML。`deny_unknown_fields` により `allow` 等は parse error になる。
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLayer {
    #[serde(default)]
    deny: Vec<Category>,
    /// B3 egress allowlist (`[egress] allow = [...]`). Absent = not set by this layer.
    egress: Option<RawEgress>,
    /// B5 `[deps] lockfile_only = true|false`. Absent = not set by this layer.
    deps: Option<RawDeps>,
}

/// `[deps]` テーブル（B5）。`lockfile_only` は必須（キー無し・非 bool は parse error =
/// Undetermined）。
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDeps {
    lockfile_only: bool,
}

/// `[egress]` テーブル。`allow` は必須（キー無しの `[egress]` は parse error = Undetermined）。
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEgress {
    allow: Vec<String>,
}

/// 正常に parse できた 1 層。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    /// この層の `deny = [...]`。
    pub denies: BTreeSet<Category>,
    /// この層の `[egress] allow = [...]`。`None` = この層は allowlist を設定していない
    /// （`Some(vec![])` = 設定済みだが空 = 全ホスト deny）。
    pub egress_allow: Option<Vec<String>>,
    /// この層の `[deps] lockfile_only`。`None` = この層は設定していない。
    pub deps_lockfile_only: Option<bool>,
}

/// 1 層を読んだ結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerRead {
    /// ファイルが存在しない（空層として合成される）。
    Absent,
    /// 正常に parse できた。
    Known(Layer),
    /// 読めない / parse できない。合成を Undetermined にする。
    Undetermined(Undet),
}

/// 合成済み profile。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    denies: BTreeSet<Category>,
    egress_allow: Vec<Vec<String>>,
    deps_lockfile_only: bool,
}

impl Profile {
    /// B5: いずれかの層が `[deps] lockfile_only = true` を設定していれば true。
    /// 締める方向のみ — 後の層の `false` は緩めない。
    #[must_use]
    pub fn deps_lockfile_only(&self) -> bool {
        self.deps_lockfile_only
    }

    /// deny されているカテゴリの集合。
    #[must_use]
    pub fn denies(&self) -> BTreeSet<Category> {
        self.denies.clone()
    }

    /// `[egress] allow` を設定した各層のリスト（層ごとに 1 要素）。ホストが許可されるのは
    /// **全リストに**合致するときだけ（積集合。層を足すと許可は減る一方で、repo 層は
    /// baseline を広げられない）。空 Vec = どの層も設定していない。`deny = ["egress"]` との
    /// 関係は呼び出し側（blastguard B3）が決める: そちらが優先して全 deny。
    #[must_use]
    pub fn egress_allow_layers(&self) -> Vec<Vec<String>> {
        self.egress_allow.clone()
    }
}

/// `path` の層ファイルを読む。
#[must_use]
#[track_caller]
pub fn load_layer(path: &Path) -> LayerRead {
    let text = match crate::boundary::read_to_string(path) {
        Determination::Known(Some(t)) => t,
        Determination::Known(None) => return LayerRead::Absent,
        Determination::Undetermined(why) => return LayerRead::Undetermined(why),
    };
    match toml::from_str::<RawLayer>(&text) {
        Ok(raw) => LayerRead::Known(Layer {
            denies: raw.deny.into_iter().collect(),
            egress_allow: raw.egress.map(|e| e.allow),
            deps_lockfile_only: raw.deps.map(|d| d.lockfile_only),
        }),
        Err(e) => {
            match Determination::<LayerRead>::undetermined(format!(
                "profile: cannot parse {}: {e}",
                path.display()
            )) {
                Determination::Undetermined(why) => LayerRead::Undetermined(why),
                // 構築上は来ない分岐。値をそのまま返すだけで、deny を消す方向には働かない。
                Determination::Known(layer) => layer,
            }
        }
    }
}

/// baseline / user / repo を和集合で合成する。どれか 1 層でも Undetermined なら Undetermined。
#[track_caller]
pub fn compose(baseline: &LayerRead, user: &LayerRead, repo: &LayerRead) -> Determination<Profile> {
    let mut denies = BTreeSet::new();
    let mut egress_allow = Vec::new();
    let mut deps_lockfile_only = false;
    for layer in [baseline, user, repo] {
        match layer {
            LayerRead::Absent => {}
            LayerRead::Known(l) => {
                denies.extend(l.denies.iter().copied());
                if let Some(a) = &l.egress_allow {
                    egress_allow.push(a.clone());
                }
                deps_lockfile_only |= l.deps_lockfile_only == Some(true);
            }
            LayerRead::Undetermined(why) => {
                return Determination::undetermined(format!(
                    "profile: a layer is undetermined: {}",
                    why.as_str()
                ))
            }
        }
    }
    Determination::Known(Profile {
        denies,
        egress_allow,
        deps_lockfile_only,
    })
}
