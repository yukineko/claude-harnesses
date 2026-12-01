//! relink (リンクの張り替えで書き込み先が変わるコマンド) の事実 (relink-migrate, spec §4)。
//!
//! 型だけを置く。抽出は呼び出し点 (`detect/relink.rs`。同じ行の別コマンドが target や
//! その親を張り替えるとき、実際の着地先を求める場所モデル) が行い、「着地先を確定できたか」
//! だけを語として載せる。着地先を確定できたときの Deny は、着地先を従来の綴りとして
//! 他の family が判定し直した結果であり、ここでは持たない。
//! ここは事実を持つだけで、遮断・確認などの結論は持たない。結論は `rules/relink.toml`。

/// `site` に載る語 (どの経路の着地判定か)。
pub mod site {
    /// リダイレクト (`>` / `>>`) の書き込み先。
    pub const REDIRECT: &str = "redirect";
    /// コマンドの target オペランド (`cp` / `mv` / `rm` / `tee` / `touch` …)。
    pub const OPERAND: &str = "operand";
}

/// `landing` に載る語。
pub mod landing {
    /// 着地先を確定できた (張り替えられていない場合を含む)。
    pub const DETERMINED: &str = "determined";
    /// 着地先を確定できなかった (どのファイルに届くか分からない)。
    pub const UNDETERMINED: &str = "undetermined";
}

/// 1 つの着地判定の事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelinkFacts {
    /// [`site`] の語。
    pub site: String,
    /// [`landing`] の語。
    pub landing: String,
    /// 確定できなかったときの理由文 (対象・原因を含む。確定したときは空)。
    pub detail: String,
}
