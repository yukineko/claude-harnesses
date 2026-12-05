//! 権限昇格・alias・`.git` 偽造・zsh 専用構文など「形そのものを丸ごと禁じる」族の事実
//! (privilege-migrate, カタログ C1, spec §4)。
//!
//! 型と語彙だけを置く。抽出は呼び出し点 (`detect/privilege_call.rs`。コマンド語の正規化・
//! ラッパー越しの候補位置・構文の事前走査を使ってセグメントごとに行う) が行い、
//! 観測した形がどの種類かを語として載せる。ここは事実を持つだけで、遮断・確認などの
//! 結論は持たない。結論は `rules/privilege.toml`。

/// `classes` に載る語。1 つの facts には、観測した形の語がちょうど 1 つだけ載る。
pub mod class {
    /// `sudo` の呼び出し (どの位置・どの引数でも)。
    pub const SUDO: &str = "sudo";
    /// `su` の呼び出し。
    pub const SU: &str = "su";
    /// `doas` の呼び出し。
    pub const DOAS: &str = "doas";
    /// 実コマンド位置にある `alias` / `unalias`。
    pub const ALIAS: &str = "alias";
    /// `perl` (版付きの `perl5.36` を含む) の呼び出し。どの位置・どの引数でも (裁定 2026-12-05)。
    pub const PERL: &str = "perl";
    /// 基本名に非 ASCII 文字を含むコマンド語 (APFS は Unicode で大文字小文字を畳むので
    /// `ſh` は sh、`ﬁnd` は find を起動する。静的に解決できない)。
    pub const NON_ASCII_COMMAND: &str = "non_ascii_command";
    /// `env` の `-S` / `--split-string` 形 (束ね書き `-iS…` と `--split-string=…` を含む)。
    pub const ENV_SPLIT_STRING: &str = "env_split_string";
    /// 最終パス成分が `.git` の宛先への cp / mv / ln / install / rsync / ditto / tee。
    pub const DOTGIT_FORGE: &str = "dotgit_forge";
    /// `git worktree repair`。
    pub const WORKTREE_REPAIR: &str = "worktree_repair";
    /// `git config` の `core.worktree` / `core.bare` (読み取り形 `--get*` / `--list` を除く)。
    pub const CORE_WORKTREE_KEY: &str = "core_worktree_key";
    /// どの位置でも現れる zsh 専用構文。
    pub const ZSH_ONLY: &str = "zsh_only";
    /// `=NAME` で始まる語がコマンド語位置または書き込み・削除対象位置にある。
    pub const EQUALS_WORD: &str = "equals_word";
}

/// `what` に載る、`=` 語の位置の呼び名 (理由文の `{privilege.what}` に入る)。
pub mod position {
    /// コマンド語の位置。
    pub const COMMAND_WORD: &str = "command word";
    /// 書き込み・削除対象の位置。
    pub const WRITE_DELETE_TARGET: &str = "write/delete target";
}

/// 1 つの観測した形の facts。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivilegeFacts {
    /// 観測した形の語 ([`class`])。ちょうど 1 つ。
    pub classes: Vec<String>,
    /// 形を決めた語 (正規化したコマンド名 / `=` 付きの語 / zsh 専用構文の名前)。
    /// ルールの reason の `{privilege.name}` に入る。
    pub name: String,
    /// `=` 語の位置の呼び名 ([`position`])。それ以外の語では空。
    /// ルールの reason の `{privilege.what}` に入る。
    pub what: String,
}
