//! 書き出されたスクリプトファイルの事実 (script-file-migrate, spec §4)。
//!
//! `cat` / `tee` が here-string を書く先、`echo` / `printf` / Python here-document が書く
//! ファイルのうち、同じコマンド内の別の部分が実行しうるものが対象。型と語だけを置く。
//! 抽出は呼び出し点 (`detect/here_string_file.rs` / `detect/echo_script_file.rs`) が行い、
//! 書き込み先の分類 (データファイル / 非シェルのコード / 後続が inert) と、書かれた本文の
//! 再解析の結果を語にして載せる。ここは事実を持つだけで、結論は `rules/script_file.toml`。

/// `tool` の語: `cat` / `tee` が here-string を書く。
pub const TOOL_HERE_STRING: &str = "here_string";
/// `tool` の語: `echo` / `printf` / Python here-document が書く。
pub const TOOL_ECHO: &str = "echo";

/// `classes` に載る語。1 つの facts には 1 つだけ載る。
pub mod class {
    /// 書き込み先がすべてデータファイル (または `/dev/null`)。本文は判定対象にならない。
    pub const DATA_TARGET: &str = "data_target";
    /// 書き込み先がすべて非シェルのコード / Python / データで、他のセグメントは
    /// 何も実行しない (inert) と確定した。
    pub const CODE_INERT: &str = "code_inert";
    /// 書かれる本文が読めない (展開される・引用が解けない・リテラルでない)。
    pub const UNREADABLE: &str = "unreadable";
    /// 書かれる本文が空。
    pub const EMPTY: &str = "empty";
    /// 本文を再解析した結果が何も制限しなかった。
    pub const PAYLOAD_CLEAR: &str = "payload_clear";
    /// 本文を再解析した結果が確認 (または判定不能) に解決した。
    pub const PAYLOAD_ASK: &str = "payload_ask";
    /// 本文を再解析した結果が拒否に解決した。
    pub const PAYLOAD_DENY: &str = "payload_deny";
    /// 本文をシェルスクリプトとして再解析した結果が確認 (または判定不能) に解決した。
    /// 書き込みの形の説明は `shape` に載り、理由文は `{script.shape}: {script.detail}`。
    pub const PAYLOAD_SHELL_ASK: &str = "payload_shell_ask";
}

/// 1 つの書き込み (here-string のスパン 1 つ / 書かれたファイルの本文の読み 1 つ) の事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptFileFacts {
    /// 書き手の種別 ([`TOOL_HERE_STRING`] / [`TOOL_ECHO`])。
    pub tool: &'static str,
    /// 語 ([`class`])。ちょうど 1 つ。
    pub classes: Vec<String>,
    /// 理由文用: `unreadable` なら読めない理由を含む形、`payload_ask` / `payload_deny` なら
    /// 再解析が出した理由文 (書き込みの形の説明が付く場合は付いたまま)。
    pub detail: String,
    /// 理由文用 (`{script.shape}`): 書き込みの形の説明。`payload_shell_ask` でだけ使う
    /// (それ以外は空)。
    pub shape: String,
}
