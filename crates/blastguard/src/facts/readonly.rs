//! readonly family の事実抽出 (docs/specs/blastguard-declarative-rules.md §4 / §10)。
//!
//! 旧 `detect/readonly.rs` が持っていた「未知の動詞 x 保護パスのオペランド」の判定の
//! 入力になる事実だけをここで定義する。コマンドをどう扱うか (遮断・確認・許可) は
//! `rules/readonly.toml` が決める。
//!
//! 事実の取り出し自体は、検出器が各セグメントの判定点 (ラッパ・シェル文字列を展開した後)
//! で行う: そこでしか `cmd` / 先行する代入語 / 引数が確定しないため。トップレベルの
//! コマンド文字列 1 本から取り出すのは [`extract`] (影の合成用) で、ラッパやシェル文字列に
//! 包まれた形は扱わない (`Known(None)`)。それらは判定点側が評価する。

use harness_core::verdict::Determination;

/// 1 つのコマンド語についての事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadonlyFacts {
    /// 正規化済みのコマンド語。
    pub cmd: String,
    /// 読むだけのコマンド表 (`READ_ONLY_COMMANDS`) の行か。
    pub read_only: bool,
    /// 実行を伴うフラグ (`rg --pre` / `ag|ack --pager` の略記を含む) を引数に持つか。
    pub exec_flag: bool,
    /// ページャ環境変数 (`ACK_PAGER` / `ACK_PAGER_COLOR`) を、空値の代入を除いて
    /// 設定しているか。同じセグメントの接頭辞、または先行セグメントの宣言
    /// (`export ACK_PAGER=sh; ack ...`) による。
    pub pager_env: bool,
    /// シェル / コードインタプリタ / `eval` `exec` `source` `.` か
    /// (ペイロードは別経路で再解析される)。
    pub exempt_head: bool,
    /// `backlog` で、オペランドのパスに書き込むサブコマンド (`merge-driver`) を含まないか。
    pub backlog_safe: bool,
    /// 保護された gate / config パスに触れる最初のオペランド (無ければ `None`)。
    /// グロブはリテラル接頭辞で判定する。
    pub protected_operand: Option<String>,
    /// コマンド語が実行時にしか値が決まらない展開か。
    pub head_expansion: bool,
}

/// トップレベルのコマンド文字列から facts を取り出す (影の合成用)。
///
/// 読むだけのコマンド語を持つセグメントだけを対象にする。そうでないセグメントと、
/// ラッパ / シェル文字列に包まれた形は `Known(None)` (スコープ外) で、判定点側の評価に
/// 任される。複数セグメントのうち保護パスに触れるものがあればそれを返す。
pub fn extract(command: &str) -> Determination<Option<ReadonlyFacts>> {
    Determination::known(crate::detect::readonly_top_level_facts(command))
}
