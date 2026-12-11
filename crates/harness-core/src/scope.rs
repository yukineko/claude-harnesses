//! (user, repo) スコープの決定論的解決（spec harness-wave1 R1）。
//!
//! - repo: [`crate::projkey::main_worktree_root`] を基準にするので、main worktree と
//!   linked worktree は同じ [`RepoKey`] になる。git work tree の外など解決できなければ
//!   Undetermined（空や既定値には潰さない）。
//! - user: 既定 source は実 UID。Linux は `/proc/self/status` の `Uid:` 行の第 1 値、
//!   macOS は `getuid(2)`。それ以外の OS・読めない・パース不能はすべて Undetermined。
//! - [`scoped_dir`] は `<base>/<user>/<repo-key>` を返す。

use std::path::{Path, PathBuf};

use crate::verdict::Determination;

/// ユーザー識別子（既定 source では数値 UID の文字列）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UserId(String);

impl UserId {
    #[must_use]
    pub fn new(id: &str) -> Self {
        UserId(id.to_string())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// repo 識別子（main worktree root の [`crate::projkey::project_key`]）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RepoKey(String);

impl RepoKey {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 解決済みの (user, repo)。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Scope {
    user: UserId,
    repo: RepoKey,
}

impl Scope {
    #[must_use]
    pub fn user(&self) -> &UserId {
        &self.user
    }

    #[must_use]
    pub fn repo(&self) -> &RepoKey {
        &self.repo
    }
}

/// `/proc/self/status` 全文から `Uid:` 行の第 1 値（実 UID）を取り出す。
/// 行が無い・値が無い・数字でない場合は Undetermined（空 UID を作らない）。
#[track_caller]
pub fn parse_uid_line(status_text: &str) -> Determination<UserId> {
    let Some(line) = status_text.lines().find(|l| l.starts_with("Uid:")) else {
        return Determination::undetermined("scope: no `Uid:` line in /proc/self/status");
    };
    match line["Uid:".len()..].split_whitespace().next() {
        Some(v) if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) => {
            Determination::Known(UserId::new(v))
        }
        _ => Determination::undetermined(format!("scope: unparsable `Uid:` line: {line:?}")),
    }
}

/// 既定の user source（実 UID）。Linux は `/proc/self/status`、macOS は `getuid(2)`。
#[track_caller]
fn default_user() -> Determination<UserId> {
    // macOS には `/proc` が無い。`getuid` は失敗しない（POSIX）ので判定不能の枝は無い。
    #[cfg(target_os = "macos")]
    {
        // SAFETY: 引数も前提条件も無く、常に成功する。
        let uid = unsafe { libc::getuid() };
        Determination::Known(UserId(uid.to_string()))
    }
    #[cfg(not(target_os = "macos"))]
    default_user_from_proc()
}

#[cfg(not(target_os = "macos"))]
#[track_caller]
fn default_user_from_proc() -> Determination<UserId> {
    if !cfg!(target_os = "linux") {
        return Determination::undetermined("scope: no user source on this OS");
    }
    match crate::boundary::read_to_string(Path::new("/proc/self/status")) {
        Determination::Known(Some(text)) => parse_uid_line(&text),
        Determination::Known(None) => {
            Determination::undetermined("scope: /proc/self/status does not exist")
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// `cwd` から (user, repo) を解決する。user は既定 source。
#[track_caller]
pub fn resolve(cwd: &Path) -> Determination<Scope> {
    resolve_with(default_user, cwd)
}

/// user source を注入して解決する。user source か repo のどちらかが解決不能なら Undetermined。
#[track_caller]
pub fn resolve_with<F>(user_source: F, cwd: &Path) -> Determination<Scope>
where
    F: FnOnce() -> Determination<UserId>,
{
    let user = match user_source() {
        Determination::Known(u) => u,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    // `main_worktree_root` は git 管理外の cwd を `Known(cwd)` で返す（run-state 用の
    // 既存契約）。scope では「repo が決まった」ことを意味しなければならないので、
    // cwd から辿った先に `.git` が実在することを先に確認し、無ければ Undetermined にする。
    if !cwd.is_dir() {
        return Determination::undetermined(format!(
            "scope: cwd {} is not an existing directory",
            cwd.display()
        ));
    }
    let top = crate::projkey::repo_root(cwd);
    if std::fs::symlink_metadata(top.join(".git")).is_err() {
        return Determination::undetermined(format!(
            "scope: {} is not inside a git work tree (no `.git` found in it or its ancestors)",
            cwd.display()
        ));
    }
    let root = match crate::projkey::main_worktree_root(cwd) {
        Determination::Known(r) => r,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let repo = RepoKey(crate::projkey::project_key(&root));
    Determination::Known(Scope { user, repo })
}

/// `<base>/<user>/<repo-key>`。
#[must_use]
pub fn scoped_dir(base: &Path, scope: &Scope) -> PathBuf {
    base.join(path_segment(scope.user.as_str()))
        .join(path_segment(scope.repo.as_str()))
}

/// One path segment for `raw`, injective and never leaving its parent: a
/// string of only `[A-Za-z0-9_-]` and `.` that is not `.`/`..`/empty and does
/// not start with `%` is used as-is (so a numeric uid and a project key keep
/// their plain form); anything else is `%` followed by the hex of its bytes.
/// Plain segments never start with `%`, so the two forms cannot collide.
fn path_segment(raw: &str) -> String {
    let plain = !raw.is_empty()
        && raw != "."
        && raw != ".."
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if plain {
        raw.to_string()
    } else {
        let mut out = String::from("%");
        for b in raw.bytes() {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }
}
