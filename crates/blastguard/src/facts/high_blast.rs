//! high-blast 階層の事実 (blast-migrate, spec §4)。
//!
//! 型だけを置く。抽出は呼び出し点 (`detect/blast_tier.rs`) が行い、観測した形を語として載せる。
//! ここは事実を持つだけで、結論は持たない。結論は `rules/high_blast.toml`。

/// `classes` に載る語。1 つの facts にはちょうど 1 つ載る。
pub mod class {
    /// `curl` / `wget` が、`://` を含まない URL へローカルファイルの内容を送る形。
    pub const SCHEMELESS_UPLOAD: &str = "schemeless_upload";
    /// 単一オペランドの非再帰 `rm` / `unlink` が、先行する `cd` なしに `../` でツリーの外へ出る。
    pub const OUTSIDE_TREE_RM: &str = "outside_tree_rm";
}

/// 1 つの高 blast 形の事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighBlastFacts {
    /// 観測した形の語 ([`class`])。ちょうど 1 つ。
    pub classes: Vec<String>,
    /// 観測した対象についての理由文 (コマンド・オペランドを含む)。ルールの reason の
    /// `{hb.detail}` に入る。
    pub detail: String,
}
