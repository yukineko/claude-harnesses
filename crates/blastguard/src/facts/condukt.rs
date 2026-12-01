//! `condukt` 呼び出しの事実 (condukt-migrate, spec §4)。
//!
//! 型と語だけを置く。抽出は呼び出し点 (`detect/condukt_call.rs`。ラッパー展開後の
//! セグメントの先頭トークン列と argv から) が行う。ここは事実を持つだけで、遮断・確認などの
//! 結論は持たない。結論は `rules/condukt.toml`。

/// `classes` に載る語。1 つの facts にはちょうど 1 つだけ載る (従来の確認順で最初に当たったもの)。
pub mod class {
    /// 自律モードの env 代入 (`HARNESS_AUTONOMOUS` / `CONDUKT_AUTONOMOUS`) が、
    /// リテラルな偽の値でも空でもない値で condukt 呼び出しの前に付いている。
    pub const ENV_GRANT: &str = "env_grant";
    /// サブコマンド語がリテラル文字列ではない (展開・glob を含む)。
    pub const SUBCOMMAND_UNRESOLVED: &str = "subcommand_unresolved";
    /// `condukt state` の action 語がリテラル文字列ではない。
    pub const ACTION_UNRESOLVED: &str = "action_unresolved";
    /// `condukt state autonomy-set` が、リテラルな `off` 1 語でも `--help` / `-h` のみでもない形。
    pub const AUTONOMY_SET: &str = "autonomy_set";
    /// 自律モードに関わる形が無い。
    pub const NONE: &str = "none";
}

/// 全ての理由文が含む句。`rule_id` がこの句で `autonomy-self-grant` を同定するので、
/// `rules/condukt.toml` の全ての ask の reason にこの文字列が入っていなければならない。
pub const AUTONOMY_SELF_GRANT: &str = "switching autonomy on is a human-only decision";

/// 1 つの `condukt` 呼び出しの facts。
#[derive(Debug, Clone)]
pub struct CondukFacts {
    /// 語 ([`class`])。ちょうど 1 つ。
    pub classes: Vec<String>,
    /// 語を決めた断片 (env 代入のトークン / サブコマンド語 / action 語 / モード列)。
    /// ルールの reason の `{condukt.detail}` に入る。
    pub detail: String,
}
