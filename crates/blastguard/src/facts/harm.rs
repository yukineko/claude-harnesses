//! system harm マーク判定の事実 (mig-c11-system-harm-mark, カタログ C11, spec §4)。
//!
//! 型だけを置く。抽出は呼び出し点 (`detect/harm_mark.rs`。shape Deny を出したコマンドの
//! 対象の読み取りと、system / home そのものへの着地の判定) が行う。ここは事実を持つだけで、
//! 印を付けるかどうかの結論は持たない。結論は `rules/system_harm_mark.toml`。

/// 1 つの shape Deny (印を付ける前の素の Deny) についての事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarmFacts {
    /// 対象のどれかが system ディレクトリ / home ディレクトリそのものに着地すると
    /// 確定できたか。置けない対象 (展開・クォート語・基準の無い相対パス) は `true` に
    /// しない。
    pub system_target: bool,
    /// 元の shape Deny の理由文。ルールの reason の `{harm.reason}` に入る。
    pub reason: String,
}
