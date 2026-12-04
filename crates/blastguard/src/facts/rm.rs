//! `rm` の事実 (rm-migrate, spec §4)。
//!
//! 型だけを置く。抽出は呼び出し点 (`detect/rm.rs` のコマンド語分岐。ラッパー・シェル文字列・
//! AST 展開の後に、そのセグメント / リーディングの `Ctx` = 場所モデル・cwd を使って行う) が行い、
//! パスの分類 (protected / system / scratch / worktree / home asset / 未配置 glob など) は
//! 既存の分類器の結果をそのまま語として載せる。
//! ここは事実を持つだけで、遮断・確認などの結論は持たない。結論は `rules/rm.toml`。

/// `classes` に載る語。1 つの facts には「そのコマンドの判定を決めた段階」の語が 1 つだけ載る
/// (既存の分類器を従来の優先順で当てた最初の確定結果)。
pub mod class {
    /// main ツリーの保護 (`crate::main_tree`)。
    pub const MAIN_TREE: &str = "main_tree";
    /// 新レイヤーが全ターゲットを Scratch / OwnWorktree と確定できた。
    pub const KNOWN_ALLOW: &str = "known_allow";
    /// 引用符付き glob の展開先が protected tree に当たる。
    pub const QUOTED_GLOB_PROTECTED: &str = "quoted_glob_protected";
    /// gate / config を無効化するパス (protected) を消す。
    pub const PROTECTED_DISARM: &str = "protected_disarm";
    /// 親ディレクトリが NotFound 以外の理由で解決できず、protected を消すか判定不能 (Ask)。
    pub const PROTECTED_UNDETERMINED: &str = "protected_undetermined";
    /// protected を抱えるコンテナ (`.claude` 等) を `-r` / `-d` で消す。
    pub const PROTECTED_TREE: &str = "protected_tree";
    /// システムディレクトリ等 (system harm。理由に SYSTEM_HARM_MARK を含む)。
    pub const SYSTEM_HARM: &str = "system_harm";
    /// `.git` へのリンク経由の削除 (非再帰)。
    pub const NONREC_DOTGIT_LINK: &str = "dotgit_link";
    /// home asset (非再帰の unlink)。
    pub const HOME_ASSET: &str = "home_asset";
    /// 非再帰で、上のどれにも当たらない通常の削除。
    pub const NONREC_PLAIN: &str = "nonrec_plain";
    /// 再帰で、全オペランドが worktree 内に閉じる。
    pub const WORKTREE_CONFINED: &str = "worktree_confined";
    /// 全オペランドが config ファイル (glob 無し)。
    pub const CONFIG_FILE: &str = "config_file";
    /// `deletion` のクラス表が Allow と確定。
    pub const DELETION_ALLOW: &str = "deletion_allow";
    /// `deletion` のクラス表が Deny と確定 (理由に SYSTEM_HARM_MARK を含みうる)。
    pub const DELETION_DENY: &str = "deletion_deny";
    /// /tmp・worktree 内の glob が範囲内に閉じる。
    pub const TMP_GLOB_CONFINED: &str = "tmp_glob_confined";
    /// 閉じた場所に置けるが再帰 / glob のため確認する対象。
    pub const CONFINED: &str = "confined";
    /// 閉じた場所の再帰 rm のうち、システムディレクトリを消す形 (system harm)。
    pub const SYSTEM_DIR_REFUSAL: &str = "system_dir_refusal";
    /// どの段階でも閉じると確定できなかった再帰 / glob。
    pub const UNCONFINED: &str = "unconfined";
}

/// 1 つの `rm` 呼び出し (1 リーディング) の事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RmFacts {
    /// `-r` / `-R` / `--recursive` 相当 (束ねた短いフラグを含む)。
    pub recursive: bool,
    /// `-d` / `--dir` (空ディレクトリ削除)。
    pub dir: bool,
    /// glob を含むオペランドがあり、実際に展開されうる形 (再帰 / `-d` / 引用符なし glob)。
    pub wildcard: bool,
    /// リテラルのオペランドに、システム側かどうか配置できないものがある
    /// (他のルールが Allow にするなら確認に倒す)。
    pub unplaced: bool,
    /// 判定を決めた段階の語 ([`class`])。ちょうど 1 つ。
    pub classes: Vec<String>,
    /// 判定を決めた分類器の理由文 (対象パス名を含む)。ルールの reason の `{rm.detail}` に入る。
    /// system harm の語では `SYSTEM_HARM_MARK` を含む。
    pub detail: String,
}
