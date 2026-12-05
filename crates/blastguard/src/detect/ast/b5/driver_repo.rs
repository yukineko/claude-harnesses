//! User ruling 2026-11-28 (「driverで repo スクリプトを許可」, backlog b6726716):
//! in a live `/flow` driver session, the repo's own committed, clean
//! `scripts/` files get no Table B.5 objection, like the plugin cache `bin/`
//! (backlog a50833d7). Every probe here is git, bounded, and an undecidable
//! answer is `false` (the Ask / driver Deny stands).

use harness_core::verdict::Determination;

use super::{
    git_tracked_clean, injects_beyond_system_path, literal, sets_var_where, FdTarget, RedirOp,
    RedirTarget, SimpleCommand, Value, Word, READ_ONLY,
};

/// One bounded (3 s) read-only git probe run in `dir`; must exit 0.
pub(super) fn git_probe(dir: &str, args: &[&str]) -> Determination<String> {
    let mut cmd = std::process::Command::new("git");
    harness_core::git_env::scrub(&mut cmd).arg("-C").arg(dir);
    cmd.args([
        "--no-optional-locks",
        "--literal-pathspecs",
        "-c",
        "core.fsmonitor=false",
    ]);
    cmd.args(args);
    match harness_core::boundary::run_with_timeout(&mut cmd, std::time::Duration::from_millis(3000))
    {
        Determination::Known(out) => out.stdout_allowing(&[0]),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// A canonical git path printed by `args` run in `dir`, or the undetermined
/// reason.
fn git_path(scope: &crate::scope::SafeRoots, dir: &str, args: &[&str]) -> Determination<String> {
    match git_probe(dir, args) {
        Determination::Known(t) => match scope.resolve(t.trim_end_matches('\n')) {
            Some(p) => Determination::Known(p),
            None => Determination::undetermined("git path does not resolve"),
        },
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// `real` (canonical) is a file under `scripts/` of a work tree (the
/// session's own or the main one) of the SAME repository as the hook's cwd
/// (equal git common dir), tracked and clean ([`git_tracked_clean`], asked
/// from the file's own work tree), in a driver session. Anything undecidable
/// is `false`.
pub(super) fn driver_repo_script(
    scope: &crate::scope::SafeRoots,
    hook_cwd: &str,
    real: &str,
) -> bool {
    if !scope.is_driver_session() {
        return false;
    }
    let Some((dir, _)) = real.rsplit_once('/') else {
        return false;
    };
    let Determination::Known(top) = git_path(scope, dir, &["rev-parse", "--show-toplevel"]) else {
        return false;
    };
    let Some(rel) = real.strip_prefix(&format!("{}/", top.trim_end_matches('/'))) else {
        return false;
    };
    if !rel.starts_with("scripts/") {
        return false;
    }
    let common_args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let Determination::Known(mine) = git_path(scope, hook_cwd, &common_args) else {
        return false;
    };
    let Determination::Known(theirs) = git_path(scope, dir, &common_args) else {
        return false;
    };
    mine == theirs && git_tracked_clean(scope, dir, real)
}

/// User ruling 2026-12-06 (「ここまでユーザに依頼した経路は実行できるように」,
/// route 1): `real` (canonical) is strictly inside a REAL linked worktree
/// checkout under the fixed container (`SafeRoots::classify_worktree_checkout`,
/// the same fact the protected-path lift uses),
/// is `scripts` or lies under `scripts/` of that checkout's own top level,
/// and — when it is a file — is tracked and clean ([`git_tracked_clean`],
/// asked from the file's own directory). Worktree-ness, tracked-ness or the
/// top level undetermined is `false` (the Deny stands). The main tree and any
/// other repository never match: they are not `Inside` a linked checkout.
fn linked_wt_scripts_operand(scope: &crate::scope::SafeRoots, real: &str) -> bool {
    let Determination::Known(crate::scope::Placement::Inside { root, .. }) =
        scope.classify_worktree_checkout(real, None)
    else {
        return false;
    };
    let is_dir = std::fs::symlink_metadata(real).is_ok_and(|m| m.is_dir());
    let dir = if is_dir {
        real
    } else {
        match real.rsplit_once('/') {
            Some((d, _)) => d,
            None => return false,
        }
    };
    let Determination::Known(top) = git_path(scope, dir, &["rev-parse", "--show-toplevel"]) else {
        return false;
    };
    let top = top.trim_end_matches('/');
    if top != root.trim_end_matches('/') {
        return false;
    }
    let Some(rel) = real.strip_prefix(&format!("{top}/")) else {
        return false;
    };
    if rel != "scripts" && !rel.starts_with("scripts/") {
        return false;
    }
    is_dir || git_tracked_clean(scope, dir, real)
}

/// Is the WHOLE work tree at `top` free of anything `python -m pytest` run
/// from `top` could import or read as configuration: `git status
/// --porcelain=v1 -z --untracked-files=all --ignored` must list nothing
/// (no staged / unstaged change, no untracked file, no ignored file such as a
/// `__pycache__/*.pyc`, a `conftest.py` or a pytest config), apart from the
/// two top-level directories `target/` and `.tdd/`. Those two are excluded
/// because they hold build output and run records only: neither is on
/// `sys.path[0]` (the cwd, `top`) nor in pytest's rootdir / config / conftest
/// search (cwd, its ancestors, and the directories of the operands under
/// `scripts/`). Any status entry other than exactly those two ignored
/// directories, a probe failure or a timeout is `false`.
fn worktree_clean(top: &str) -> bool {
    let Determination::Known(status) = git_probe(
        top,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignored=traditional",
            "--ignore-submodules=none",
        ],
    ) else {
        return false;
    };
    status
        .split('\0')
        .filter(|e| !e.is_empty())
        .all(|e| e == "!! target/" || e == "!! .tdd/")
}

/// Every file name pytest reads as configuration or as a conftest, per its
/// documented discovery (docs.pytest.org, "Configuration" > "Finding the
/// rootdir" and "Configuration file formats"; "Good Integration Practices" for
/// conftest): the ini-file candidates searched in the args' common ancestor and
/// then each ancestor in turn are `pytest.ini`, `.pytest.ini`, `pytest.toml`,
/// `.pytest.toml`, `pyproject.toml` (a `[tool.pytest]` table), `tox.ini` and
/// `setup.cfg` (a `[pytest]` / `[tool:pytest]` section); `conftest.py` is
/// loaded from every directory between the rootdir and a test file. Data, not a
/// per-shape check: add a name here to refuse another.
const PYTEST_CONFIG_NAMES: &[&str] = &[
    "pytest.ini",
    ".pytest.ini",
    "pytest.toml",
    ".pytest.toml",
    "tox.ini",
    "setup.cfg",
    "pyproject.toml",
    "conftest.py",
];

/// Does any ANCESTOR directory of `top` (up to `/`) hold one of
/// [`PYTEST_CONFIG_NAMES`]? Pytest walks up from its rootdir / operands
/// looking for these, so one above the work tree can add `-p` plugins or
/// `pythonpath`. Anything but a definite "absent" (an unreadable entry
/// included) answers `true`.
fn ancestor_config_present(top: &str) -> bool {
    let mut dir = std::path::Path::new(top);
    while let Some(parent) = dir.parent() {
        for name in PYTEST_CONFIG_NAMES {
            match std::fs::symlink_metadata(parent.join(name)) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                _ => return true,
            }
        }
        dir = parent;
    }
    false
}

/// Pytest options that take no operand and load no code. Anything else
/// (`-p`, `-c`, `--rootdir`, `-o`, `--confcutdir`, ...) is not trusted.
fn safe_pytest_flag(v: &str) -> bool {
    matches!(
        v,
        "-q" | "-qq" | "-v" | "-vv" | "-x" | "-s" | "-l" | "-ra" | "-rA" | "-rf" | "-rs"
    ) || v.starts_with("--tb=")
        || matches!(v, "--no-header" | "--maxfail=1" | "--color=no")
}

/// `python3 [-B] -m pytest [safe flags] [-p no:cacheprovider] [-k EXPR]
/// OPERAND...` (no other `-p` value is accepted) where every OPERAND
/// (a `::node` suffix allowed) is a `.py` file or a `scripts/` directory that
/// is EITHER a [`driver_repo_script`] in a live `/flow` driver session OR
/// inside a real linked worktree checkout ([`linked_wt_scripts_operand`], user
/// ruling 2026-12-06). For both, ALL of these must hold: the cwd after every
/// `cd` of the line is exactly the work-tree root (`python -m` puts the cwd on
/// `sys.path[0]`); the whole work tree is clean, ignored files included
/// ([`worktree_clean`], `target/` and `.tdd/` excepted); and no ancestor of the
/// root holds a pytest config or conftest ([`ancestor_config_present`]). The
/// rest of the line may not write anything (every other command is a
/// [`READ_ONLY`] name with no path redirect) and no injecting / `PYTEST_*`
/// variable may be set. Anything undecidable is `false`.
pub(super) fn driver_pytest_trusted(
    commands: &[SimpleCommand],
    run: usize,
    args: &[Word],
    scope: &crate::scope::SafeRoots,
) -> bool {
    // Trust comes from one of two places, decided per operand below: a live
    // driver session (the repo's own `scripts/` files), or a REAL linked
    // worktree checkout under the fixed container (user ruling 2026-12-06,
    // `linked_wt_scripts_operand`). Neither -> every operand fails.
    let driver = scope.is_driver_session();
    let Some(run_cmd) = commands.get(run) else {
        return false;
    };
    let Some(hook_cwd) = scope.session_cwd() else {
        return false;
    };
    if sets_var_where(commands, |n, v| {
        injects_beyond_system_path(n, v) || n.starts_with("PYTEST_")
    }) {
        return false;
    }
    for (j, c) in commands.iter().enumerate() {
        if c.redirects.iter().any(|r| {
            matches!(
                r.op,
                RedirOp::Out
                    | RedirOp::Append
                    | RedirOp::Clobber
                    | RedirOp::InOut
                    | RedirOp::OutErr
                    | RedirOp::AppendOutErr
                    | RedirOp::DupOut
            ) && !matches!(r.target, RedirTarget::Fd(FdTarget::Number(_)))
        }) {
            return false;
        }
        if j == run {
            continue;
        }
        let Some(name) = c.argv.first().and_then(|w| literal(w).ok()) else {
            return false;
        };
        if name.contains('/') || !READ_ONLY.contains(&name) {
            return false;
        }
    }
    // `python3 -B` (no .pyc written) may precede `-m`: it only stops python
    // writing bytecode, so it keeps the tree clean for the next run.
    let mut args = args;
    while let [first, tail @ ..] = args {
        if literal(first).ok() != Some("-B") {
            break;
        }
        args = tail;
    }
    let [m, pytest, rest @ ..] = args else {
        return false;
    };
    if literal(m).ok() != Some("-m") || literal(pytest).ok() != Some("pytest") {
        return false;
    }
    let mut files = 0;
    let mut words = rest.iter();
    while let Some(w) = words.next() {
        let Ok(v) = literal(w) else { return false };
        if v == "-p" {
            // `-p NAME` loads a plugin; the ONE value accepted is
            // `no:cacheprovider` (it DISABLES the cache plugin, so no
            // `.pytest_cache` is written). Every other `-p` loads code.
            if words.next().and_then(|e| literal(e).ok()) != Some("no:cacheprovider") {
                return false;
            }
            continue;
        }
        if v == "-k" {
            // `-k EXPR` only selects test names; its operand loads no code.
            // Both words must be literals (a `$` never reaches here as one).
            if words.next().and_then(|e| literal(e).ok()).is_none() {
                return false;
            }
            continue;
        }
        if v.starts_with('-') {
            if !safe_pytest_flag(v) {
                return false;
            }
            continue;
        }
        let file = v.split("::").next().unwrap_or(v);
        let resolved =
            super::super::eval::resolve_at(&run_cmd.cwd, Value::Literal(file.to_string()));
        let Value::Literal(p) = resolved else {
            return false;
        };
        let Determination::Known(lex) = scope.lexical_absolute(&p, Some(hook_cwd)) else {
            return false;
        };
        let Some(real) = scope.resolve(&lex) else {
            return false;
        };
        let is_dir = std::fs::symlink_metadata(&real).is_ok_and(|m| m.is_dir());
        let trusted = if is_dir {
            // A directory operand (linked-worktree mode only): its files are
            // vouched for by `worktree_clean` below (no untracked, modified
            // or ignored file anywhere in the work tree).
            linked_wt_scripts_operand(scope, &real)
        } else {
            real.ends_with(".py")
                && ((driver && driver_repo_script(scope, hook_cwd, &real))
                    || linked_wt_scripts_operand(scope, &real))
        };
        if !trusted {
            return false;
        }
        let Some((parent, _)) = real.rsplit_once('/') else {
            return false;
        };
        let dir = if is_dir { real.as_str() } else { parent };
        let Determination::Known(top) = git_path(scope, dir, &["rev-parse", "--show-toplevel"])
        else {
            return false;
        };
        // `python -m` puts the cwd at sys.path[0] and pytest looks for its
        // config from there: the command must run with the cwd EXACTLY the
        // work-tree root (Known, after every `cd` of the line), the whole
        // work tree must be clean (nothing untracked / modified / ignored to
        // import or read as config) and no ancestor of the root may hold a
        // pytest config or conftest. Any `Undetermined` is `false`.
        // No `cd` on the path: the command runs in the hook's cwd, which the
        // text does not name but the session knows (`HOOK_CWD` is the one
        // `Undetermined` reason that means exactly that).
        let run_cwd: &str = match &run_cmd.cwd {
            Value::Literal(c) => c,
            Value::Undetermined(r) if r == super::super::eval::HOOK_CWD => hook_cwd,
            Value::Undetermined(_) => return false,
        };
        let Determination::Known(cwd_lex) = scope.lexical_absolute(run_cwd, Some(hook_cwd)) else {
            return false;
        };
        let Some(cwd_real) = scope.resolve(&cwd_lex) else {
            return false;
        };
        if cwd_real.trim_end_matches('/') != top.trim_end_matches('/') {
            return false;
        }
        if !worktree_clean(&top) || ancestor_config_present(&top) {
            return false;
        }
        files += 1;
    }
    files > 0
}
