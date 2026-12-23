//! The git probes fde makes: "which git work tree top-level contains this
//! directory?" ([`show_toplevel`]), and the target HEAD provenance probes recorded with a ratification and
//! with every evidence record: "which commit is HEAD?" ([`head`]), "does the
//! work tree differ from it?" ([`is_dirty`]) and "is commit A an ancestor of,
//! or equal to, commit B?" ([`is_ancestor`]).
//!
//! Each probe runs git with `current_dir(dir)` and
//! every inherited repo-relocating `GIT_*` variable removed
//! (`harness_core::git_env::scrub`: `GIT_DIR`, `GIT_WORK_TREE`,
//! `GIT_INDEX_FILE`, `GIT_COMMON_DIR`, `GIT_CEILING_DIRECTORIES`, …), so the
//! repository is discovered from `dir` alone and never from a `GIT_DIR` that a
//! git hook or the user's shell exported.
//!
//! The answer is decided by the subprocess **exit status** first: a spawn
//! failure, a timeout, a non-zero exit (e.g. "not a git repository"), an
//! unreadable stdout, or an exit-0 answer that is empty or not an absolute
//! path are all `Undetermined`. There is no fallback to `dir` itself. The
//! provenance probes follow the same rule (their exact answers are documented
//! on each function); [`is_ancestor`] is the only probe for which a non-zero
//! exit is an answer (exit 1 = "not an ancestor"), and every other non-zero
//! exit of it is still `Undetermined`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use harness_core::boundary;
use harness_core::verdict::Determination;

/// Upper bound on each probe. Every probe here is local and read-only; a git
/// that has not answered by then is undetermined.
const GIT_TIMEOUT: Duration = Duration::from_secs(10);

/// How a probe obtains its `git` [`Command`]. A plain function pointer, passed
/// as a parameter (never a global): [`path_git`] is the historical behaviour
/// (`git` from PATH); `push-grant --delegated` passes its trusted-git spawner
/// (absolute root-owned git, cleared environment). `Err` means git cannot be
/// spawned safely, which every probe turns into `Undetermined`.
pub type GitCmd = fn() -> Result<Command, String>;

/// Plain `git` resolved through PATH (every command except the delegated
/// push-grant flow).
pub fn path_git() -> Result<Command, String> {
    Ok(Command::new("git"))
}

/// The git work tree top-level containing `dir`, exactly as git reports it
/// (not yet canonicalized; the caller canonicalizes).
///
/// `Known(path)` only when git exited 0 and printed a non-empty absolute path.
/// Everything else is `Undetermined` with the reason.
pub fn show_toplevel(dir: &Path) -> Determination<PathBuf> {
    show_toplevel_with(dir, path_git)
}

/// [`show_toplevel`] with an explicit git spawner.
pub fn show_toplevel_with(dir: &Path, mk: GitCmd) -> Determination<PathBuf> {
    let mut cmd = match mk() {
        Ok(c) => c,
        Err(why) => return Determination::undetermined(why),
    };
    harness_core::git_env::scrub(&mut cmd);
    cmd.current_dir(dir)
        .args(["rev-parse", "--show-toplevel"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let out = match boundary::run_with_timeout(&mut cmd, GIT_TIMEOUT) {
        Determination::Known(out) => out,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    // `stdout_on_success` answers `Undetermined` for every non-zero exit: a
    // directory outside any work tree is a refusal, not an empty answer.
    let text = match out.stdout_on_success() {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    // git terminates the path with exactly one newline; strip only that, so a
    // path is never shortened beyond what git printed.
    let line = match text.strip_suffix('\n') {
        Some(l) => l,
        None => text.as_str(),
    };
    if line.is_empty() {
        return Determination::undetermined(format!(
            "`git rev-parse --show-toplevel` in {} exited 0 but printed no top-level",
            dir.display()
        ));
    }
    let top = PathBuf::from(line);
    if !top.is_absolute() {
        return Determination::undetermined(format!(
            "`git rev-parse --show-toplevel` in {} printed a non-absolute path: {line:?}",
            dir.display()
        ));
    }
    Determination::known(top)
}

/// The canonical git common dir of the repository containing `dir`: the
/// identity of "which repo" (all linked worktrees of one repo share it).
/// Everything git or canonicalization cannot answer is `Undetermined`.
pub fn common_dir(dir: &Path) -> Determination<PathBuf> {
    common_dir_with(dir, path_git)
}

/// [`common_dir`] with an explicit git spawner.
pub fn common_dir_with(dir: &Path, mk: GitCmd) -> Determination<PathBuf> {
    let mut cmd = match mk() {
        Ok(c) => c,
        Err(why) => return Determination::undetermined(why),
    };
    harness_core::git_env::scrub(&mut cmd);
    cmd.current_dir(dir)
        .args(["rev-parse", "--git-common-dir"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = match boundary::run_with_timeout(&mut cmd, GIT_TIMEOUT) {
        Determination::Known(out) => out,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let text = match out.stdout_on_success() {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let line = text.strip_suffix('\n').unwrap_or(text.as_str());
    if line.is_empty() {
        return Determination::undetermined(format!(
            "`git rev-parse --git-common-dir` in {} exited 0 but printed nothing",
            dir.display()
        ));
    }
    match dir.join(line).canonicalize() {
        Ok(p) => Determination::known(p),
        Err(e) => Determination::undetermined(format!(
            "cannot canonicalize git common dir {line:?} of {}: {e}",
            dir.display()
        )),
    }
}

/// A git command run at `dir` with the repo-relocating `GIT_*` variables
/// removed, stdin null and both output pipes captured.
fn git_at(dir: &Path, args: &[&str], mk: GitCmd) -> Result<Command, String> {
    let mut cmd = mk()?;
    harness_core::git_env::scrub(&mut cmd);
    cmd.current_dir(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok(cmd)
}

/// The names of the regular files (blobs) directly under the root of
/// `commit`'s tree (`git ls-tree -z COMMIT`), read from the object database:
/// neither the work tree nor the current HEAD is consulted. `Known` only when
/// git exited 0 and every entry parsed; an id that is not a full commit id, a
/// spawn failure, a timeout, a non-zero exit or an unparsable entry is
/// `Undetermined` (never an empty list).
pub fn root_blob_names(dir: &Path, commit: &str) -> Determination<Vec<String>> {
    if !is_commit_id(commit) {
        return Determination::undetermined(format!(
            "{commit:?} is not a 40-digit lowercase hex commit id, so its tree cannot be listed"
        ));
    }
    let mut cmd = match git_at(dir, &["ls-tree", "-z", commit], path_git) {
        Ok(c) => c,
        Err(why) => return Determination::undetermined(why),
    };
    let out = match boundary::run_with_timeout(&mut cmd, GIT_TIMEOUT) {
        Determination::Known(out) => out,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let text = match out.stdout_on_success() {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let mut names = Vec::new();
    for entry in text.split('\0').filter(|e| !e.is_empty()) {
        // `<mode> SP <type> SP <object> TAB <name>`
        let Some((meta, name)) = entry.split_once('\t') else {
            return Determination::undetermined(format!(
                "`git ls-tree -z {commit}` printed an unparsable entry {entry:?}"
            ));
        };
        if meta.split(' ').nth(1) == Some("blob") {
            names.push(name.to_owned());
        }
    }
    Determination::known(names)
}

/// A full commit id as fde records it: exactly 40 lowercase hex digits (a
/// SHA-1 object name). Anything else — including a SHA-256 repository's
/// 64-digit ids — is not one.
pub fn is_commit_id(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The commit HEAD of the repository at `dir` resolves to, as printed by
/// `git rev-parse --verify HEAD`.
///
/// `Known(id)` only when git exited 0 and printed exactly one 40-digit
/// lowercase hex id (plus one trailing newline). A spawn failure, a timeout, a
/// non-zero exit (e.g. an unborn HEAD in a repository without commits, which
/// `--verify` refuses), or any other output is `Undetermined`.
pub fn head(dir: &Path) -> Determination<String> {
    head_with(dir, path_git)
}

/// [`head`] with an explicit git spawner.
pub fn head_with(dir: &Path, mk: GitCmd) -> Determination<String> {
    let mut cmd = match git_at(dir, &["rev-parse", "--verify", "HEAD"], mk) {
        Ok(c) => c,
        Err(why) => return Determination::undetermined(why),
    };
    let out = match boundary::run_with_timeout(&mut cmd, GIT_TIMEOUT) {
        Determination::Known(out) => out,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let text = match out.stdout_on_success() {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let line = match text.strip_suffix('\n') {
        Some(l) => l,
        None => text.as_str(),
    };
    if !is_commit_id(line) {
        return Determination::undetermined(format!(
            "`git rev-parse --verify HEAD` in {} printed {line:?}, not a 40-digit lowercase \
             hex commit id",
            dir.display()
        ));
    }
    Determination::known(line.to_owned())
}

/// Whether the work tree at `dir` differs from HEAD: `true` when
/// `git --no-optional-locks status --porcelain --untracked-files=normal
/// --ignored=no` printed anything.
///
/// Modified, staged, deleted and untracked (not ignored) files make the tree
/// dirty; files ignored by `.gitignore` / `info/exclude` /
/// `core.excludesFile` do not. The untracked and ignored modes are passed
/// explicitly so a `status.showUntrackedFiles` setting cannot hide untracked
/// files. `--no-optional-locks` keeps the observation from refreshing
/// (writing) the index, so probing does not modify the repository. `Known`
/// only when git exited 0; a spawn failure, timeout or non-zero exit is
/// `Undetermined`.
pub fn is_dirty(dir: &Path) -> Determination<bool> {
    let mut cmd = match git_at(
        dir,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain",
            "--untracked-files=normal",
            "--ignored=no",
        ],
        path_git,
    ) {
        Ok(c) => c,
        Err(why) => return Determination::undetermined(why),
    };
    let out = match boundary::run_with_timeout(&mut cmd, GIT_TIMEOUT) {
        Determination::Known(out) => out,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    match out.stdout_on_success() {
        Determination::Known(t) => Determination::known(!t.is_empty()),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// The untracked files (relative to `dir`) when they are the only thing that
/// makes the work tree dirty; `None` when any other kind of change exists.
pub fn untracked_only(dir: &Path) -> Determination<Option<Vec<String>>> {
    let mut cmd = match git_at(
        dir,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--ignored=no",
        ],
        path_git,
    ) {
        Ok(c) => c,
        Err(why) => return Determination::undetermined(why),
    };
    let out = match boundary::run_with_timeout(&mut cmd, GIT_TIMEOUT) {
        Determination::Known(out) => out,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    match out.stdout_on_success() {
        Determination::Known(t) => Determination::known(
            t.split('\0')
                .filter(|e| !e.is_empty())
                .map(|e| e.strip_prefix("?? ").map(str::to_owned))
                .collect(),
        ),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// Whether commit `ancestor` is an ancestor of, or equal to, commit
/// `descendant` in the repository at `dir`, by
/// `git merge-base --is-ancestor <ancestor> <descendant>`.
///
/// * `Known(true)` — git exited 0.
/// * `Known(false)` — git exited 1 (determined: not an ancestor, e.g. after a
///   reset, a branch switch, rewritten or unrelated history).
/// * `Undetermined` — either argument is not a 40-digit lowercase hex id
///   (checked before git runs, so neither can be read as an option), or git
///   could not be run, timed out, or exited with any other code (e.g. 128 for
///   a commit unknown to the repository).
pub fn is_ancestor(ancestor: &str, descendant: &str, dir: &Path) -> Determination<bool> {
    is_ancestor_with(ancestor, descendant, dir, path_git)
}

/// [`is_ancestor`] with an explicit git spawner.
pub fn is_ancestor_with(
    ancestor: &str,
    descendant: &str,
    dir: &Path,
    mk: GitCmd,
) -> Determination<bool> {
    for id in [ancestor, descendant] {
        if !is_commit_id(id) {
            return Determination::undetermined(format!(
                "cannot compare commits in {}: {id:?} is not a 40-digit lowercase hex commit id",
                dir.display()
            ));
        }
    }
    let mut cmd = match git_at(
        dir,
        &["merge-base", "--is-ancestor", ancestor, descendant],
        mk,
    ) {
        Ok(c) => c,
        Err(why) => return Determination::undetermined(why),
    };
    let out = match boundary::run_with_timeout(&mut cmd, GIT_TIMEOUT) {
        Determination::Known(out) => out,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    match out.code() {
        0 => Determination::known(true),
        1 => Determination::known(false),
        code => {
            let tail: String = out.stderr().chars().take(400).collect();
            Determination::undetermined(format!(
                "`git merge-base --is-ancestor {ancestor} {descendant}` in {} exited {code}; \
                 the commits could not be compared. stderr: {}",
                dir.display(),
                if tail.is_empty() { "<empty>" } else { &tail }
            ))
        }
    }
}
