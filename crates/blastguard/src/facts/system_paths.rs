//! system_paths の事実 (syspaths-migrate, spec §4)。
//!
//! 型だけを置く。抽出は呼び出し点 (`detect/system_paths.rs`。コマンド語ごとに「そのコマンドが
//! 変更・削除するファイル」を列挙し、場所モデル `Ctx` で 1 つずつ分類する) が行い、
//! 分類の結果をそのまま語として載せる。
//! ここは事実を持つだけで、遮断・確認などの結論は持たない。結論は `rules/system_paths.toml`。

/// `classes` に載る語。1 つの facts には、全オペランドを従来の優先順で見た最終結果の語が
/// ちょうど 1 つだけ載る (system / home が最優先、次に unresolved、無ければ elsewhere)。
pub mod class {
    /// 変更されるファイルがシステムディレクトリ (またはルート) の中にある。
    pub const SYSTEM: &str = "system";
    /// (rsync のみ) ホームディレクトリ自体、または復元不能な home 直下の資産。
    pub const HOME: &str = "home";
    /// 変更されるファイルのパスが、解決できない展開に依存している (どこに着くか判定不能)。
    pub const UNRESOLVED: &str = "unresolved";
    /// `adb pull` の host 側の書き込み先が判定不能 (未知のグローバルオプション / cwd 不明)。
    /// `unresolved` と別語にして専用の rule id (`syspaths-adb-unresolved-ask`) を持たせ、mission が
    /// 理由文ではなく id で Deny に保つ。
    pub const ADB_UNRESOLVED: &str = "adb_unresolved";
    /// どのオペランドもシステム側ではない (または配置できる理由が展開以外)。
    pub const ELSEWHERE: &str = "elsewhere";
    /// この呼び出しは名前付きファイルを変更しない (`sed` の `-i` 無し、`rsync` の削除フラグ無し 等)。
    pub const NO_TARGET: &str = "no_target";
}

/// 1 つの mutator コマンド呼び出し (1 リーディング) の事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemPathsFacts {
    /// コマンド語 (`unlink` / `mv` / `chmod` …)。
    pub cmd: String,
    /// 判定を決めた語 ([`class`])。ちょうど 1 つ。
    pub classes: Vec<String>,
    /// 判定を決めた対象についての理由文 (コマンド・対象パス名を含む)。ルールの reason の
    /// `{syspaths.detail}` に入る。system / home の語では `SYSTEM_HARM_MARK` を含む。
    pub detail: String,
}
