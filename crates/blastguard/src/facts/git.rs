//! `git` の事実抽出 (git-migrate, spec §4 / §10)。
//!
//! この層は**事実だけ**を返す。何を Ask / Deny にするかは `rules/git.toml` が持つ。
//! 事実は 2 種類。
//! - argv だけで決まる語: `git.sub` (正規化したサブコマンド) / `git.push`
//!   (`git push` の force・delete・`+refspec` の分類語) / `git.refspec` (理由文用)。
//!   抽出は `crate::detect` の `git` 呼び出し点 ([`crate::detect::git_argv_facts`]) と同じ
//!   関数が行う (ラッパー・シェル文字列の剥離後のセグメントごと)。
//! - 状態・パス分類器の結果 `git.probe` / `git.seen` (+ `git.op` / `git.dir` /
//!   `git.what` / `git.why`): 作業ツリーの状態・リポジトリ状態・保護パス・worktree
//!   を読む既存の分類器 (`detect/git.rs` の `git_state_probe`) が**何を観測したか**
//!   の語 ([`seen_class`])。重さと理由文は `rules/git.toml` の固定 id ルールが持つ。
//!   分類器が確定できないときも観測の語で表し、Allow へは倒さない。
//!
//! [`extract`] はコマンド全文が単一の素の `git push ...` で、`git.push` が空でない
//! ときだけ事実を返す (shadow 合成の観測用)。それ以外 (複合・ラッパー・解析不能・
//! push 系の語なし) は `Known(None)` (= この観測のスコープ外)。その場合の git の
//! 判定は `detect` が各セグメントで `probe` 付きの facts を作って engine に渡す。

use super::kill::{is_assignment, split};
use harness_core::verdict::Determination;

/// `git.push` の分類語。
pub mod push_class {
    /// `--force` / `-f` / `--force-with-lease[=…]`。
    pub const FORCE: &str = "force";
    /// `--delete` / `-d` / 空のソース側を持つ refspec (`:branch`)。
    pub const DELETE: &str = "delete";
    /// ソース側が `+` で始まる refspec (`+main`)。
    pub const PLUS_REFSPEC: &str = "plus_refspec";
}

/// `git.probe` の語。
pub mod probe {
    /// 状態・パス分類器が許可と確定した。
    pub const ALLOW: &str = "allow";
    /// 分類器が何かを観測した (`git.seen` に語、`git.op` / `git.dir` / `git.what` /
    /// `git.why` に動的な部分)。重さと理由文は `rules/git.toml` が持つ。
    pub const SEEN: &str = "seen";
    /// 分類器を通していない観測 (argv だけ)。
    pub const UNPROBED: &str = "unprobed";
}

/// `git.seen` の語彙 (r1-relay part A)。分類器が**何を観測したか**を表す語だけで、
/// 重さ (deny / ask) も理由文もここには無い。固定 id のルールが `rules/git.toml` にある。
pub mod seen_class {
    /// `git checkout -- <path>` の path に未コミット変更があるか確定できなかった。
    pub const CHECKOUT_PATHSPEC_UNDETERMINED: &str = "checkout_pathspec_undetermined";
    /// 存在しない path に HEAD と異なる staged 版がある。
    pub const CHECKOUT_ABSENT_STAGED: &str = "checkout_absent_staged";
    /// `git checkout -- <path>` の path に未コミット変更がある。
    pub const CHECKOUT_DIRTY: &str = "checkout_dirty";
    /// `git restore` が working tree を捨てる形で、内容がコミットにあると言えない。
    pub const RESTORE_REFUSED: &str = "restore_refused";
    /// `git restore` の対象内容がどのコミットにも無い。
    pub const RESTORE_NOT_IN_COMMIT: &str = "restore_not_in_commit";
    /// サブコマンドまでの語に brace 展開があり、サブコマンドを確定できない。
    pub const HEAD_BRACE: &str = "head_brace";
    /// 任意のコマンドを実行しうる git の形。
    pub const EXEC_BAN: &str = "exec_ban";
    /// `core.hooksPath` を書き換える形。
    pub const HOOKSPATH: &str = "hookspath";
    /// `git config` が credential.* を書き換える・消す形、または `--edit` (docs/specs/push-grant.md §3b-1)。
    pub const CREDENTIAL_CONFIG: &str = "credential_config";
    /// `!` で始まる alias (shell を実行する)。
    pub const ALIAS_SHELL: &str = "alias_shell";
    /// alias を確定できなかった。
    pub const ALIAS_UNSETTLED: &str = "alias_unsettled";
    /// `git gc --prune=now`。
    pub const GC_PRUNE: &str = "gc_prune";
    /// `git reflog expire --expire=now`。
    pub const REFLOG_EXPIRE: &str = "reflog_expire";
    /// `git filter-branch` / `filter-repo`。
    pub const HISTORY_REWRITE: &str = "history_rewrite";
    /// `git clean` の `-C` / `--work-tree` の dir を置けなかった。
    pub const CLEAN_UNPLACED_DIR: &str = "clean_unplaced_dir";
    /// `git clean -f` と `-d` / `-x`。
    pub const CLEAN_DIRS: &str = "clean_dirs";
    /// `git clean -f`。
    pub const CLEAN_FORCE: &str = "clean_force";
    /// `git reset --hard`。
    pub const RESET_HARD: &str = "reset_hard";
    /// `git checkout --force`。
    pub const CHECKOUT_FORCE: &str = "checkout_force";
    /// `git checkout -- .`。
    pub const CHECKOUT_DASHDASH_DOT: &str = "checkout_dashdash_dot";
    /// `git checkout .`。
    pub const CHECKOUT_DOT: &str = "checkout_dot";
    /// `git checkout -- <path>` で global option が repo 基点を動かしている。
    pub const CHECKOUT_GLOBAL_OPT: &str = "checkout_global_opt";
    /// `git switch --force` / `--discard-changes`。
    pub const SWITCH_FORCE: &str = "switch_force";
    /// `git stash -u` / `-a`。
    pub const STASH_SWEEP: &str = "stash_sweep";
    /// `git stash` の引数に brace 展開があり -u/-a を除外できない。
    pub const STASH_BRACE: &str = "stash_brace";
    /// `git stash` の引数語を読めず -u/-a を除外できない。
    pub const STASH_UNREADABLE: &str = "stash_unreadable";
    /// `git apply` の option を確定できなかった。
    pub const APPLY_OPTION_UNDETERMINED: &str = "apply_option_undetermined";
    /// `git apply` の cwd を置けなかった。
    pub const APPLY_CWD_UNPLACED: &str = "apply_cwd_unplaced";
    /// `git apply --directory` に値が無い。
    pub const APPLY_DIRECTORY_NO_VALUE: &str = "apply_directory_no_value";
    /// `git apply --directory=<dir>` の dir を置けなかった。
    pub const APPLY_DIRECTORY_UNPLACED: &str = "apply_directory_unplaced";
    /// `git apply --unsafe-paths`。
    pub const APPLY_UNSAFE_PATHS: &str = "apply_unsafe_paths";
    /// `git rm -r` の cwd を置けなかった。
    pub const RM_CWD_UNPLACED: &str = "rm_cwd_unplaced";
    /// main tree での `git rm -r`。
    pub const RM_MAIN_TREE: &str = "rm_main_tree";
    /// work tree が redirect された linked worktree での discard。
    pub const REDIRECTED_WORKTREE: &str = "redirected_worktree";
    /// 別 worktree の discard で、git が未コミット変更を報告している。
    pub const OTHER_WORKTREE_DIRTY: &str = "other_worktree_dirty";
    /// 別 worktree の discard で、未コミット変更の有無を確定できなかった。
    pub const OTHER_WORKTREE_UNDETERMINED: &str = "other_worktree_undetermined";
}

/// What a git state / path classifier observed at one site: the class word
/// ([`seen_class`]) and the dynamic parts of the sentence. Nothing here says how
/// heavy the observation is; the fixed-id rule for the class in `rules/git.toml`
/// owns that and the wording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    /// One of the [`seen_class`] words.
    pub class: &'static str,
    /// The operand / operation the sentence names.
    pub op: String,
    /// A directory the sentence names.
    pub dir: String,
    /// What was found (examples, a forwarded sentence, ...).
    pub what: String,
    /// Why the classifier could not settle it (or the specific cause).
    pub why: String,
}

impl Seen {
    /// An observation of `class` with no dynamic parts yet.
    pub fn new(class: &'static str) -> Self {
        Self {
            class,
            op: String::new(),
            dir: String::new(),
            what: String::new(),
            why: String::new(),
        }
    }

    /// Sets `git.op`.
    #[must_use]
    pub fn op(mut self, v: impl Into<String>) -> Self {
        self.op = v.into();
        self
    }

    /// Sets `git.dir`.
    #[must_use]
    pub fn dir(mut self, v: impl Into<String>) -> Self {
        self.dir = v.into();
        self
    }

    /// Sets `git.what`.
    #[must_use]
    pub fn what(mut self, v: impl Into<String>) -> Self {
        self.what = v.into();
        self
    }

    /// Sets `git.why`.
    #[must_use]
    pub fn why(mut self, v: impl Into<String>) -> Self {
        self.why = v.into();
        self
    }
}

/// 1 つの `git` 呼び出し (1 セグメント) の事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFacts {
    /// 正規化したサブコマンド。無ければ `None`。
    pub sub: Option<String>,
    /// `git push` の分類語 ([`push_class`])。push 以外は空。
    pub push: Vec<String>,
    /// ソース側が `+` の refspec (`git.push` に `plus_refspec` があるとき)。
    pub refspec: Option<String>,
    /// 状態・パス分類器の結果の語 ([`probe`])。
    pub probe: String,
    /// `probe` が `seen` のとき、分類器が観測した語 ([`seen_class`])。それ以外は空。
    pub seen: Vec<String>,
    /// `git.op` (`seen` の語に付く動的な部分)。
    pub op: String,
    /// `git.dir`。
    pub dir: String,
    /// `git.what`。
    pub what: String,
    /// `git.why`。
    pub why: String,
    /// git 隣接分類器 (add/commit の全ツリー stage・branch/worktree の未マージ消失・
    /// `git apply` の patch 読み取り) が観測した語 ([`adj_class`])。無ければ空。
    pub adj: Vec<String>,
    /// `adj` の語に付く分類器の理由 (逐語。固定文のものは空)。
    pub adj_reason: String,
}

impl GitFacts {
    /// A rule's reason text with this record's `{git.*}` values inserted verbatim
    /// in ONE pass (a value that itself contains a placeholder is not
    /// re-expanded). Only the names in the table are placeholders; any other brace
    /// (a literal `{stash,push}` in a reason) is kept as written.
    pub fn expand_reason(&self, reason: &str) -> String {
        let table: [(&str, &str); 7] = [
            ("{git.sub}", self.sub.as_deref().unwrap_or("")),
            ("{git.refspec}", self.refspec.as_deref().unwrap_or("")),
            ("{git.adj_reason}", &self.adj_reason),
            ("{git.op}", &self.op),
            ("{git.dir}", &self.dir),
            ("{git.what}", &self.what),
            ("{git.why}", &self.why),
        ];
        let mut out = String::with_capacity(reason.len());
        let mut rest = reason;
        while let Some(c) = rest.chars().next() {
            match table.iter().find(|(name, _)| rest.starts_with(name)) {
                Some((name, value)) => {
                    out.push_str(value);
                    rest = &rest[name.len()..];
                }
                None => {
                    out.push(c);
                    rest = &rest[c.len_utf8()..];
                }
            }
        }
        out
    }
}

/// `git.adj` の語彙。語だけで、重大度はここに無い (`rules/git.toml` が持つ)。
pub mod adj_class {
    /// 全ツリー stage が確定した (`git add -A` / `.` / `git commit -a`)。
    pub const STAGE_SWEEP: &str = "stage_sweep";
    /// add / commit の argv から全ツリー stage かを確定できなかった。
    pub const STAGE_UNDETERMINED: &str = "stage_undetermined";
    /// branch / worktree の強制削除で未マージ・未保存の作業が失われうる、
    /// または失われないと確定できなかった。
    pub const UNMERGED: &str = "unmerged";
    /// 上と同じ強制削除だが、作業が失われるかを確定できなかった
    /// (別 rule `git-unmerged-undetermined`。main セッションの offer-Allow 対象外)。
    pub const UNMERGED_UNDETERMINED: &str = "unmerged_undetermined";
    /// `git worktree remove [--force]` of a LINKED worktree root (ruling 2026-12-08:
    /// always Allow, whatever the worktree holds).
    pub const LINKED_WORKTREE_REMOVE: &str = "linked_worktree_remove";
    /// `git apply` / `git am` が patch を読む形で、その本文を確定できなかった。
    pub const PATCH_REFUSAL: &str = "patch_refusal";
}

/// What a git-adjacent fact producer (`git_stage`, `git_unmerged`) observed:
/// the class word ([`adj_class`]) and the observer's wording (empty when the
/// rule's own text applies). Nothing observed is `None` at the producer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adj {
    /// One of the [`adj_class`] words.
    pub class: &'static str,
    /// The observer's wording, verbatim.
    pub reason: String,
}

impl Adj {
    /// An observation of `class` with `reason`.
    pub fn new(class: &'static str, reason: impl Into<String>) -> Self {
        Self {
            class,
            reason: reason.into(),
        }
    }
}

/// コマンド全文が単一の素の `git ...` 呼び出しで、`git.push` が空でないときの facts。
pub fn extract(command: &str) -> Determination<Option<GitFacts>> {
    let Ok(segments) = split(command) else {
        return Determination::Known(None);
    };
    let [seg] = segments.as_slice() else {
        return Determination::Known(None);
    };
    let start = seg
        .iter()
        .position(|w| !is_assignment(&w.text))
        .unwrap_or(seg.len());
    let Some(first) = seg.get(start) else {
        return Determination::Known(None);
    };
    if first.expanded || first.text.rsplit('/').next() != Some("git") {
        return Determination::Known(None);
    }
    let rest = &seg[start + 1..];
    if rest.iter().any(|w| w.expanded) {
        return Determination::Known(None);
    }
    let words: Vec<&str> = rest.iter().map(|w| w.text.as_str()).collect();
    let facts = crate::detect::git_argv_facts(&words);
    if facts.push.is_empty() {
        return Determination::Known(None);
    }
    Determination::Known(Some(facts))
}
