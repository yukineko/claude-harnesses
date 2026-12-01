//! `git` の事実抽出 (git-migrate, spec §4 / §10)。
//!
//! この層は**事実だけ**を返す。何を Ask / Deny にするかは `rules/git.toml` が持つ。
//! 事実は 2 種類。
//! - argv だけで決まる語: `git.sub` (正規化したサブコマンド) / `git.push`
//!   (`git push` の force・delete・`+refspec` の分類語) / `git.refspec` (理由文用)。
//!   抽出は `crate::detect` の `git` 呼び出し点 ([`crate::detect::git_argv_facts`]) と同じ
//!   関数が行う (ラッパー・シェル文字列の剥離後のセグメントごと)。
//! - 状態・パス分類器の結果 `git.probe` / `git.probe_reason`: 作業ツリーの状態・
//!   リポジトリ状態・保護パス・worktree を読む既存の分類器
//!   (`detect/git.rs` の `git_state_probe`) が出した重大度の語。**分類器が確定
//!   できないときは ask に解決する** (Allow へは倒さない)。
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
    /// 分類器が Ask とした (判定不能を含む)。
    pub const ASK: &str = "ask";
    /// 分類器が Deny とした。
    pub const DENY: &str = "deny";
    /// 分類器を通していない観測 (argv だけ)。
    pub const UNPROBED: &str = "unprobed";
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
    /// 状態・パス分類器の重大度の語 ([`probe`])。
    pub probe: String,
    /// `probe` が `allow` 以外のときの分類器の理由 (逐語)。
    pub probe_reason: String,
    /// git 隣接分類器 (add/commit の全ツリー stage・branch/worktree の未マージ消失・
    /// `git apply` の patch 読み取り) が観測した語 ([`adj_class`])。無ければ空。
    pub adj: Vec<String>,
    /// `adj` の語に付く分類器の理由 (逐語。固定文のものは空)。
    pub adj_reason: String,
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
