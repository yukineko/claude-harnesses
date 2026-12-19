//! `tee` の事実 (tee-migrate, spec §4)。
//!
//! 型だけを置く。抽出は呼び出し点 (`detect` のコマンド語分岐。ラッパー・シェル文字列の
//! 展開後に、そのセグメントの `Ctx` = 場所モデル・cwd を使って行う) が行い、
//! パスの分類 (protected / system / command-running config / 既存ファイル / glob の
//! 置き場所) は既存の分類器の結果をそのまま語として載せる。
//! ここは事実を持つだけで、遮断・確認などの結論は持たない。結論は `rules/tee.toml`。

/// `classes` に載る語 (全ターゲットの和集合。順序・重複に意味は無い)。
pub mod class {
    /// protected gate / config path、または GitHub Actions workflow への書き込み。
    pub const PROTECTED: &str = "protected";
    /// システムディレクトリへの書き込み (glob が全てシステムディレクトリに展開される形を含む)。
    pub const SYSTEM: &str = "system";
    /// システム側の場所だが、classifier が「確認」扱いにする書き込み
    /// (`~/Library/LaunchAgents` への新規 plist 等。ユーザー裁定 2026-11-07)。
    pub const SYSTEM_ASK: &str = "system_ask";
    /// 書き込み (追記 `-a` も切り詰めも) のターゲットが command-running configuration を指す、
    /// または置けない (backlog 4c9b5b32 item 2 で切り詰めにも拡張)。
    pub const COMMAND_CONFIG: &str = "command_config";
    /// ターゲットが main 作業ツリーの中にある (linked worktree から。ユーザー裁定 2026-12-08)。
    pub const MAIN_TREE: &str = "main_tree";
    /// 切り詰め (非追記) のターゲットが、存在の有無を確定できない。
    pub const EXISTING: &str = "existing";
    /// glob ターゲットが置けて、Scratch / OwnWorktree 以外の場所にある。
    pub const GLOB_PLACED: &str = "glob_placed";
    /// glob ターゲットが置けない (どのファイルに一致するか不明)。
    pub const GLOB_UNPLACED: &str = "glob_unplaced";
}

/// 1 つの `tee` 呼び出し (1 セグメント) の事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeeFacts {
    /// `-a` / `--append` がある。
    pub append: bool,
    /// 全ターゲットが Scratch / OwnWorktree の Literal で、command-running config を
    /// 指さないと既存の分類器が確定できた。`true` のとき `classes` は計算しない (空)。
    pub known_allow: bool,
    /// ファイルオペランドが 1 つも無い。
    pub no_targets: bool,
    /// ターゲット分類の和集合 ([`class`] の語)。`known_allow` のときは空。
    /// `command_config` は `append` のときだけ、`existing` / `glob_*` は非追記のときだけ計算する。
    pub classes: Vec<String>,
}
