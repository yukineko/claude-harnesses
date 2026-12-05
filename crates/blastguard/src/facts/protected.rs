//! protected / system パス判定と Write・Edit ツール判定の事実 (protected-migrate, spec §4)。
//!
//! 型だけを置く。抽出は呼び出し点 (`detect/protected_call.rs` と `detect/file_tool_call.rs`。
//! 場所モデル `Ctx`・シンボリックリンク解決・ワークツリー判定を使って 1 つの判定点ごとに行う) が
//! 行い、判定点がどの種類の事実を観測したかを語として載せる。
//! ここは事実を持つだけで、遮断・確認などの結論は持たない。結論は `rules/protected.toml`。

/// `classes` に載る語。1 つの facts には、その判定点が観測した事実の語がちょうど 1 つだけ載る。
pub mod class {
    /// 対象が GitHub Actions のワークフローファイル。
    pub const WORKFLOW_FILE: &str = "workflow_file";
    /// 対象が protected な gate / config パス (ワークツリー checkout の外)。
    pub const PROTECTED_PATH: &str = "protected_path";
    /// 対象のシンボリックリンク解決が決まらず、protected / ワークフローに着くか判定できない。
    pub const PROTECTED_UNRESOLVED: &str = "protected_unresolved";
    /// 対象のシンボリックリンク解決が決まらず、システムディレクトリに着くか判定できない。
    pub const SYSTEM_UNRESOLVED: &str = "system_unresolved";
    /// ディレクトリ成分の glob が、全て実在のシステムディレクトリに展開される。
    pub const SYSTEM_GLOB: &str = "system_glob";
    /// システムディレクトリ (または生ディスク) の中に新しいファイルを書く。
    pub const SYSTEM_NEW_FILE: &str = "system_new_file";
    /// 個人用 `Library/LaunchAgents` に新しいファイルを作る (または存在確認ができない)。
    pub const LAUNCH_AGENTS: &str = "launch_agents";
    /// 対象が HOME の `.claude/projects/` 以下 (セッション transcript。S6-1(d) / S6-2 の証明の根)。
    pub const TRANSCRIPT_TREE: &str = "transcript_tree";
    /// protected パスを書かずに無効化するオペランド。
    pub const DISARM: &str = "disarm";
    /// protected パスを抱えるディレクトリツリーを破壊するオペランド。
    pub const TREE: &str = "tree";
    /// worktree の保存ルート / リンク済み worktree を動かす `mv`。
    pub const WORKTREE_MOVE: &str = "worktree_move";
    /// worktree を指す名前だが場所を確定できない `mv`。
    pub const WORKTREE_MOVE_UNPLACED: &str = "worktree_move_unplaced";
    /// protected パスの所有者を変える操作。
    pub const REOWN: &str = "reown";
    /// protected パスを抱えるディレクトリへ木ごと着地させる操作。
    pub const LANDING_TREE: &str = "landing_tree";
    /// `~/.claude` の祖先ディレクトリで、書き込み先がパッチ内に隠れる操作。
    pub const ANCESTOR_LANDING: &str = "ancestor_landing";
    /// protected ツリーの中へ展開されるワイルドカード。
    pub const GLOB_PROTECTED: &str = "glob_protected";
    /// (ファイルツール) 対象が main の作業ツリーを指す。
    pub const MAIN_TREE_REFUSAL: &str = "main_tree_refusal";
    /// (ファイルツール) 対象が `.git` 内部。
    pub const GIT_INTERNAL: &str = "git_internal";
    /// (ファイルツール) 空の内容で既存ファイルを置き換える。
    pub const EMPTY_CONTENT: &str = "empty_content";
    /// (ファイルツール) 対象パスが payload から読めない。
    pub const UNREADABLE_OPERAND: &str = "unreadable_operand";
    /// (ファイルツール) 設定ファイルで、protected / system の異議が無かった。
    pub const CONFIG_FILE: &str = "config_file";
    /// (ファイルツール) どの分類器も異議を返さなかった。
    pub const CLEAN: &str = "clean";
}

/// 1 つの判定点 (protected / system パス分類器の 1 回の呼び出し、または Write / Edit 1 回) の事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtectedFacts {
    /// 動作の名前 (`Write` / `Edit` / `rm` / `cp` / `tee target` …)。
    pub action: String,
    /// 観測した事実の語 ([`class`])。ちょうど 1 つ。
    pub classes: Vec<String>,
    /// 観測した対象についての理由文 (動作・対象パス名を含む)。ルールの reason の
    /// `{protected.detail}` に入る。システム破壊の語では `SYSTEM_HARM_MARK` を含む。
    pub detail: String,
}
