//! scratch-place の事実 (blast-migrate, spec §4)。
//!
//! 型だけを置く。抽出は呼び出し点 (`detect/scratch_tree.rs`。`git clone` / `cp -r` の着地点を
//! 場所モデルで分類する) が行い、分類の結果を語として載せる。
//! ここは事実を持つだけで、結論は持たない。結論は `rules/scratch_place.toml`。

/// `classes` に載る語。1 つの facts にはちょうど 1 つ載る。
pub mod class {
    /// 着地点が管理された場所 (scratchpad / temp roots / worktree / project) の中にある。
    pub const MANAGED: &str = "managed";
    /// 着地点が管理された場所の外にある。
    pub const OUTSIDE: &str = "outside";
    /// 着地点がどこか判定できない (リテラルでない / 基準が無い / `..` など)。
    pub const UNDETERMINED: &str = "undetermined";
    /// このエントリには場所モデルが無く、着地点が管理された場所かを示せない。
    pub const NO_MODEL: &str = "no_model";
    /// 引数の解析を完了できない (未知のオプション・オペランド過多)。
    pub const UNPARSED: &str = "unparsed";
}

/// 1 つの tree 作成 (`git clone` / `cp -r`) の事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScratchPlaceFacts {
    /// 着地点を分類した語 ([`class`])。ちょうど 1 つ。
    pub classes: Vec<String>,
    /// 分類した対象についての理由文 (動詞・着地点を含む)。ルールの reason の
    /// `{scratch.detail}` に入る。
    pub detail: String,
}
