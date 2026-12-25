//! fileops (`cp` / `mv` / `install` / `ln` / `unlink` / `rmdir` / `touch` / `mkdir` /
//! `truncate` / `chmod` / `chown` / `chgrp` / `dd`) の事実 (fileops-migrate, spec §4)。
//!
//! 型だけを置く。抽出は呼び出し点 (`detect/fileops_call.rs`。ラッパー・シェル文字列の展開後に、
//! そのセグメントの `Ctx` = 場所モデル・cwd を使って行う) が行い、パスの分類 (protected /
//! system / home asset / 場所モデルの confined など) は既存の分類器の結果をそのまま語として載せる。
//! ここは事実を持つだけで、遮断・確認などの結論は持たない。結論は `rules/fileops.toml`。
//!
//! 語の付け方: 分類器が「異議なし」を返したら [`class::CLEAN`]、異議を返したら
//! 「どの分類器か」+「分類器が返した重さ」(`_deny` / `_ask`) を 1 語にする。重さは分類器の
//! 出力 (観測された事実) であり、それをどの結論にするかはルールが決める。

/// `classes` に載る語。1 つの facts には「判定を決めた段階」の語がちょうど 1 つだけ載る
/// (従来の優先順で既存の分類器を当てた最初の確定結果)。
pub mod class {
    /// どの分類器も異議を返さなかった。
    pub const CLEAN: &str = "clean";
    /// 新レイヤーが全ターゲットを Scratch / OwnWorktree と確定できた (command-running config は無し)。
    pub const KNOWN_ALLOW: &str = "known_allow";
    /// システムディレクトリ / ホームへの変更・削除 (`system_paths`)。重さ: deny / ask。
    pub const SYSTEM_DENY: &str = "system_deny";
    /// 同上。システム側のパスを展開越しに指しているが解決できない。
    pub const SYSTEM_ASK: &str = "system_ask";
    /// cp / mv / install / ln のオペランド分割が確定できない。
    pub const ARGS_UNDETERMINED: &str = "args_undetermined";
    /// cp / mv / install / ln の宛先 (または mv の移動元) の protected / system 分類。
    pub const DEST_DENY: &str = "dest_deny";
    pub const DEST_ASK: &str = "dest_ask";
    /// GitHub Actions の workflow ファイル (`.github/workflows/`) の書き込み・移動・削除
    /// (`protected_write::workflow_deny` が観測する)。
    pub const WORKFLOW_FILE: &str = "workflow_file";
    /// 再帰 `cp` の着地点が管理された場所と確定できない (場所モデル)。
    pub const LANDING_DENY: &str = "landing_deny";
    pub const LANDING_ASK: &str = "landing_ask";
    /// 宛先が展開越しで、解決できない。
    pub const EXPANSION_UNRESOLVED: &str = "expansion_unresolved";
    /// protected の無効化 (hook を実行不能にする等) を指すオペランド。
    pub const PROTECTED_DISARM_DENY: &str = "protected_disarm_deny";
    pub const PROTECTED_DISARM_ASK: &str = "protected_disarm_ask";
    /// protected を抱えるコンテナ (`.claude` 等) を指すオペランド。
    pub const PROTECTED_TREE_DENY: &str = "protected_tree_deny";
    pub const PROTECTED_TREE_ASK: &str = "protected_tree_ask";
    /// protected を指しうる glob オペランド。
    pub const PROTECTED_GLOB_DENY: &str = "protected_glob_deny";
    pub const PROTECTED_GLOB_ASK: &str = "protected_glob_ask";
    /// `$HOME` 直下の取り戻せない資産 (認証情報 / ホーム直下の設定)。
    pub const HOME_ASSET_DENY: &str = "home_asset_deny";
    pub const HOME_ASSET_ASK: &str = "home_asset_ask";
    /// touch / mkdir の作成先の分類。
    pub const CREATE_DENY: &str = "create_deny";
    pub const CREATE_ASK: &str = "create_ask";
    /// chown / chgrp の再所有 (protected オペランド。非再帰)。
    pub const REOWN_DENY: &str = "reown_deny";
    pub const REOWN_ASK: &str = "reown_ask";
    /// 形だけが問題で、全ターゲットが安全な root の内側と確定できた (truncate / chmod -R / chown -R)。
    pub const SHAPE_CONFINED: &str = "shape_confined";
    /// 形だけが問題で、閉じた場所に置けなかった。
    pub const SHAPE_UNCONFINED: &str = "shape_unconfined";
    /// `dd` が `of=` を持つ (または `of=` になりうる語を持つ)。
    pub const DD_OF_WRITE: &str = "dd_of_write";
    /// `dd of=` が command-running config (hook 配線等) を上書きする (backlog 4c9b5b32 item 14)。
    pub const DD_COMMAND_CONFIG: &str = "dd_command_config";
    /// git の書き込み先 (`tool = "git"`): 書き込み先の値そのものが無い。
    pub const GIT_WRITE_NO_VALUE: &str = "git_write_no_value";
    /// git の書き込み先: 値が実行時にしか決まらない (展開を含む)。
    pub const GIT_WRITE_RUNTIME_PATH: &str = "git_write_runtime_path";
    /// git の書き込み先: 相対パスで、git の動くディレクトリを場所モデルに置けなかった。
    pub const GIT_WRITE_UNPLACED_RELATIVE: &str = "git_write_unplaced_relative";
    /// git の書き込み先: コマンド行を確実には読めず (推測の読み)、その先が protected / system。
    pub const GIT_WRITE_GUESS_PROTECTED: &str = "git_write_guess_protected";
    /// git の書き込み先: 名指しされたパスの実体 (symlink 解決後) を確定できない。
    pub const GIT_WRITE_UNRESOLVED_REAL: &str = "git_write_unresolved_real";
    /// git の書き込み先: 名指しされたディレクトリの下で git が書く追跡ファイルを列挙できない。
    pub const GIT_WRITE_SUBTREE_UNDETERMINED: &str = "git_write_subtree_undetermined";
}

/// 1 つの fileops 呼び出し (1 セグメント / 1 リーディング) の事実。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileopsFacts {
    /// 正規化済みの動詞 (`cp` / `mv` / `chmod` ...)。
    pub tool: String,
    /// `-R` / `-r` / `--recursive` 相当 (束ねた短いフラグを含む)。chmod / chown / chgrp / cp。
    pub recursive: bool,
    /// 判定を決めた段階の語 ([`class`])。ちょうど 1 つ。
    pub classes: Vec<String>,
    /// 判定を決めた分類器の理由文 (対象パス名を含む)。ルールの reason の `{fileops.detail}` に入る。
    /// system harm の語では分類器の理由が `SYSTEM_HARM_MARK` を持つ。
    pub detail: String,
    /// git の書き込み先の分類語 (`GIT_WRITE_*`) で、書き込み先を名指しする語。ルールの reason の
    /// `{fileops.action}` (「どの git 動作の対象か」) / `{fileops.path}` (対象パスの綴り) /
    /// `{fileops.why}` (場所モデルが置けなかった理由の語)。文は持たない — 文は
    /// `rules/fileops.toml` のルールが持つ。他の分類語では空。
    pub action: String,
    pub path: String,
    pub why: String,
}
