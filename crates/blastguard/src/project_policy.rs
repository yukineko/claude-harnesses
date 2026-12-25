//! Three user rulings of 2026-12-08 that ADD Denies on top of the mission filter
//! (docs/specs/blastguard-policy.md, section 7). Called from [`crate::mission::apply`] on a
//! command the filter resolved to Allow.
//!
//! 1. **Project settings deny** -- 「settingsとかでdenyするコマンドは追加できるようにしたい。
//!    自分のrepoとかprojectの範囲で」. The `permissions.deny` `Bash(...)` rows of
//!    `<repo root>/.claude/settings.json` and `settings.local.json` (the repo of the hook cwd; a
//!    linked worktree and its main checkout are one repo) are matched, with blastguard's own
//!    parser, against every simple command (through `sudo` / `env` / `timeout` / `nice` ...
//!    wrappers, `&&` `;` `|`, subshells and `sh -c`). Add-only: nothing here removes a built-in
//!    Deny. A missing, unreadable or malformed settings file is ignored (verbatim:
//!    「読めない設定は無視」), so Bash is never stopped by a settings problem.
//! 2. **Undetermined variable at a target path** -- 「変数は認めたくないけど」, answer 「対象パスの
//!    位置だけ Deny」. In a target position (an `rm` operand, a write / truncate target, the
//!    destination of `mv` / `cp` / `install` / `ln`, a `>` / `>>` redirect, a `tee` argument)
//!    a `$X` / `${X}` / `$(..)` / backtick word whose value the line does not determine is Deny.
//!    A determined one (`$HOME`, `X=/tmp/a && rm -rf "$X"`) is expanded by the evaluator and judged
//!    by the ordinary rules. A variable anywhere else (`echo $X`, `cargo test $ARGS`) is Allow.
//!    This is an explicit, bounded exception to "undeterminable is Allow".
//! 3. **Unquoted glob** -- 「あとglobはすべて禁止したい」 was WITHDRAWN on 2026-12-11
//!    (docs/specs/blastguard-policy.md section 0: 「引用符なしの glob の一律 Deny は取りやめ」).
//!    What remains: an unquoted glob word is Deny only when it stands in a target position of a
//!    writing / destroying command (`target_words`, the `TARGET_ROWS` table) AND it can reach a
//!    system directory, `.git`, a protected gate / config or a shell init file
//!    (`glob_reaches_protected`; ruling 2026-12-11 option 2). A glob anywhere else -- a read
//!    (`ls /etc/*`, `cat ~/.ssh/*`), or a target that reaches none of those (`rm build/*.o`,
//!    `rm -rf /tmp/x/*`, `rm -rf ~/work/*`, `rm ../x/*`) -- is Allow here.
//!    Whether a word is a glob is the parser's word node (`WordVal::Complex(Glob)`), never a text
//!    heuristic: a quoted `'*.rs'` is a plain string. Brace expansion keeps its existing handling.
//!
//! A line the parser cannot read is Allow for rules 2 and 3 (undeterminable is Allow); rule 1
//! then falls back to matching the whole line as one command.

use crate::detect::expand::{policy_commands, Complexity, HookEnv, PolicyCmd, WordVal};
use std::path::{Path, PathBuf};

/// Leading words a wrapper consumes before the real command: `(name, options that take a value,
/// positional words after the options)`. `env` additionally consumes `NAME=value` words.
const WRAPPERS: &[(&str, &[&str], usize)] = &[
    (
        "sudo",
        &[
            "-u", "-g", "-h", "-p", "-C", "-D", "-R", "-T", "-U", "-r", "-t",
        ],
        0,
    ),
    ("doas", &["-u", "-C"], 0),
    ("env", &["-u", "-C", "-S", "--unset", "--chdir"], 0),
    ("timeout", &["-s", "-k", "--signal", "--kill-after"], 1),
    ("nice", &["-n", "--adjustment"], 0),
    ("nohup", &[], 0),
    ("command", &[], 0),
    ("exec", &["-a"], 0),
    ("time", &[], 0),
    ("setsid", &[], 0),
    (
        "xargs",
        &[
            "-I",
            "-n",
            "-P",
            "-L",
            "-d",
            "-E",
            "-s",
            "-a",
            "-J",
            "--max-args",
            "--max-procs",
            "--max-lines",
            "--delimiter",
            "--eof",
            "--max-chars",
            "--arg-file",
            "--replace",
        ],
        0,
    ),
    ("caffeinate", &["-t", "-w"], 0),
];

/// Which operands of a command are target paths.
#[derive(Clone, Copy)]
enum Pos {
    /// Every operand (`rm a b`, `truncate -s 0 f`, `tee f`).
    All,
    /// The destination: `-t DIR` / `--target-directory DIR`, else the last operand.
    Dest,
    /// The last operand, `-t` being an ordinary flag (`rsync -t src dst`).
    Last,
    /// Every operand after the first: the mode / owner / group comes first (`chmod 600 f`,
    /// `chown u:g f`). A dash word that is no option letter of those commands is that first
    /// operand (`chmod -w f`).
    Rest,
    /// A target spelled as a keyed word (`dd of=PATH`, `sort --output=PATH`, `curl -oPATH`) or as
    /// a flag followed by the target (`sort -o PATH`, `tar -C DIR`). The keys; a key ending in
    /// `=` is a word prefix, any other is a flag.
    Keyed(&'static [&'static str]),
    /// The files of an in-place edit (`sed -i SCRIPT FILE..`, `perl -pi -e SCRIPT FILE..`): none
    /// unless an in-place flag is present; the first operand is the script unless `-e`/`-f` gave it.
    InPlace,
}

/// `(command, positions, options that take a value)`.
const TARGET_ROWS: &[(&str, Pos, &[&str])] = &[
    ("rm", Pos::All, &[]),
    ("rmdir", Pos::All, &[]),
    ("unlink", Pos::All, &[]),
    ("shred", Pos::All, &["-n", "-s", "--iterations", "--size"]),
    ("truncate", Pos::All, &["-s", "-r", "--size", "--reference"]),
    (
        "touch",
        Pos::All,
        &["-d", "-t", "-r", "--date", "--reference"],
    ),
    ("mkdir", Pos::All, &["-m", "--mode"]),
    ("tee", Pos::All, &[]),
    ("cp", Pos::Dest, &["-S", "--suffix"]),
    ("mv", Pos::Dest, &["-S", "--suffix"]),
    (
        "install",
        Pos::Dest,
        &["-m", "-o", "-g", "-S", "--mode", "--owner", "--group"],
    ),
    ("ln", Pos::Dest, &["-S", "--suffix"]),
    // 2026-12-08 follow-up: commands that take a write target as an argument and were Allow
    // with a variable there (docs/specs/blastguard-policy.md section 7 item 2).
    ("chmod", Pos::Rest, &[]),
    ("chown", Pos::Rest, &[]),
    ("chgrp", Pos::Rest, &[]),
    (
        "rsync",
        Pos::Last,
        &[
            "-e",
            "--rsh",
            "--exclude",
            "--include",
            "--filter",
            "-f",
            "--exclude-from",
            "--include-from",
            "--files-from",
        ],
    ),
    ("dd", Pos::Keyed(&["of="]), &[]),
    ("sort", Pos::Keyed(&["-o", "--output=", "--output"]), &[]),
    (
        "tar",
        Pos::Keyed(&["-C", "--directory=", "--directory"]),
        &[],
    ),
    ("curl", Pos::Keyed(&["-o", "--output"]), &[]),
    (
        "wget",
        Pos::Keyed(&["-O", "--output-document=", "--output-document"]),
        &[],
    ),
    ("sed", Pos::InPlace, &[]),
    ("perl", Pos::InPlace, &[]),
];

pub(crate) const MAX_SHELL_C_DEPTH: usize = 3;

/// The reason of an added Deny, `None` when none of the three rulings applies (or the command
/// cannot be read: undeterminable is Allow).
pub fn extra_deny(cmd: &str, cwd: &str) -> Option<String> {
    let rows = settings_rows(cwd);
    let env = hook_env(cwd);
    extra_deny_in(cmd, &env, &rows, 0)
}

/// The marker piece that stands for the simple commands past the cap.
pub const PIECES_OVERFLOW: &str = "\u{0}overflow";

/// The simple commands of `cmd` as the shell parser reads them, each as its words' source text
/// joined by a space (a quoted word keeps its quotes; redirections and heredoc bodies are not part
/// of it). Duplicates are dropped and the list is capped. Empty when the line cannot be read.
pub fn simple_command_texts(cmd: &str, cwd: &str) -> Vec<String> {
    let mut out = Vec::new();
    collect_command_texts(cmd, &hook_env(cwd), 0, false, &mut out);
    out
}

/// [`simple_command_texts`] for judging each piece on its own: a piece the line runs after a
/// literal `cd` is prefixed with that `cd` (`cd '/a/b' && rm -rf build`), so a relative operand
/// is placed where the shell runs it, not at the hook's cwd.
pub fn judgeable_command_texts(cmd: &str, cwd: &str) -> Vec<String> {
    let mut out = Vec::new();
    collect_command_texts(cmd, &hook_env(cwd), 0, true, &mut out);
    out
}

/// The pieces of `cmd`, and (to a bounded depth) those of every literal `sh -c '...'` script it
/// runs, so the redirections and quoting inside are read by the same parser.
fn collect_command_texts(
    cmd: &str,
    env: &HookEnv,
    depth: usize,
    with_cd: bool,
    out: &mut Vec<String>,
) {
    const CAP: usize = 64;
    let Ok(cmds) = policy_commands(cmd, env) else {
        return;
    };
    for c in &cmds {
        if c.argv_raw.is_empty() {
            continue;
        }
        if out.len() >= CAP {
            if !out.iter().any(|p| p == PIECES_OVERFLOW) {
                out.push(PIECES_OVERFLOW.to_string());
            }
            break;
        }
        let mut text = c.argv_raw.join(" ");
        // Undetermined cwd (no literal `cd`, or one the text cannot place): the piece keeps the
        // hook's cwd, which is where the line-level judgement already placed it.
        if let harness_core::verdict::Determination::Known(dir) = &c.cwd {
            if with_cd
                && depth == 0
                && dir.starts_with('/')
                && !dir.contains(['\'', '\n'])
                && Some(dir.as_str()) != env.cwd.as_deref()
            {
                text = format!("cd '{dir}' && {text}");
            }
        }
        if !out.contains(&text) {
            out.push(text);
        }
        if depth < MAX_SHELL_C_DEPTH {
            if let Some(script) = shell_c_script(&c.argv) {
                collect_command_texts(&script, env, depth + 1, with_cd, out);
            }
        }
    }
}

pub(crate) fn hook_env(cwd: &str) -> HookEnv {
    HookEnv {
        home: std::env::var("HOME").ok(),
        tmpdir: std::env::var("TMPDIR").ok(),
        cwd: Some(cwd.to_string()),
        cdpath: std::env::var("CDPATH").ok(),
    }
}

fn extra_deny_in(cmd: &str, env: &HookEnv, rows: &[Row], depth: usize) -> Option<String> {
    let Ok(cmds) = policy_commands(cmd, env) else {
        // Unreadable line: the settings rows still see it as one command (add-only Deny).
        return rows.iter().find_map(|r| r.matches_text(cmd.trim()));
    };
    // The own-worktree lift of the glob-reach check applies only to a line made of plain,
    // non-linking verbs at the top level (see [`line_is_plain`]); a nested `sh -c` script never
    // gets it. `None` = no lift = the restrictive answer.
    let own = if depth == 0 && line_is_plain(&cmds) {
        env.cwd.as_deref().and_then(own_linked_worktree)
    } else {
        None
    };
    for c in &cmds {
        if let Some(r) = check_command(c, env, rows, depth, own.as_deref()) {
            return Some(r);
        }
    }
    None
}

fn check_command(
    c: &PolicyCmd,
    env: &HookEnv,
    rows: &[Row],
    depth: usize,
    own_wt: Option<&str>,
) -> Option<String> {
    let views = views(&c.argv);
    // 0. privilege elevation (user ruling 2026-12-08: sudo is a denylist word; the user runs it
    // through `!`). Whatever it wraps, `sudo -l` / `sudo -v` included.
    for v in &views {
        if let Some(w) = elevation_word(v) {
            return Some(format!(
                "blastguard: `{w}` raises privileges and is on the command denylist whatever it wraps \
                 (user ruling 2026-12-08: sudoはdenyにして、!で要望する). Show the user the `!` line below; \
                 do not run it yourself or rewrite around the Deny."
            ));
        }
    }
    // 0b. repointing git (user ruling 2026-12-08: 「4は環境変数を見る、あるいはrepoの環境変数の
    // 変更を禁止するとか」). `git -C dir` stays Allow: it only moves the cwd, which is judged.
    if let Some(what) = git_repoint(c, &views) {
        return Some(format!(
            "blastguard: {what} repoints git away from the repository found from the cwd, so whether \
             a command touches `main` can no longer be determined; setting it is on the command \
             denylist (user ruling 2026-12-08). Show the user the `!` line below."
        ));
    }
    if views.iter().any(|v| head_is_git(v))
        && crate::shape::git_env_redirected(|k| std::env::var_os(k))
    {
        return Some(
            "blastguard: the hook's inherited environment already sets a git-redirecting variable \
             (GIT_DIR / GIT_WORK_TREE / GIT_INDEX_FILE / GIT_CONFIG* ...), so which repository a git \
             command acts on -- and whether it is `main` -- cannot be determined; the Main principle \
             resolves to Deny (user ruling 2026-12-08)."
                .to_string(),
        );
    }
    // 1. project settings rows
    for v in &views {
        let text = render(v);
        for cand in candidates(&text) {
            if let Some(r) = rows.iter().find_map(|row| row.matches_text(&cand)) {
                return Some(r);
            }
        }
    }
    // `sh -c '...'` / `bash -c '...'`: the script is a command line of its own.
    if depth < MAX_SHELL_C_DEPTH {
        for v in &views {
            if let Some(script) = shell_c_script(v) {
                if let Some(r) = extra_deny_in(&script, env, rows, depth + 1) {
                    return Some(r);
                }
            }
        }
    }
    // 3. unquoted glob in the target position of a writing command that can reach what the policy
    // protects (user ruling 2026-12-11, option 2: 「システムや `.git` に届きうるときだけ」;
    // `/tmp/x/*`, `~/work/*`, `../x/*` are Allow). See [`glob_reaches_protected`].
    {
        let real = views.last().copied().unwrap_or(&c.argv[..]);
        let raws = raw_of(c, real);
        let targets = target_words(real, raws);
        // The glob is resolved against the cwd the command runs in (backlog 4c9b5b32 item 8:
        // `cd ~ && tee .zsh*` was resolved against the payload cwd and reached ~/.zshrc unseen).
        // A cwd changed by the line drops the own-worktree lift (item 7: the lift was observed for
        // the payload cwd only); a cwd the text cannot place resolves as unknown (restrictive).
        let (glob_env, glob_own) = cwd_env_for(c, env, own_wt);
        let hit = real.iter().enumerate().any(|(i, w)| {
            is_glob(w)
                && targets.iter().any(|t| std::ptr::eq(*t, w))
                && raws
                    .get(i)
                    .is_some_and(|r| glob_reaches_protected(r, &glob_env, glob_own))
        });
        if hit {
            let head = real.iter().find_map(known).unwrap_or("(command)");
            return Some(format!(
                "blastguard: an unquoted glob in the target of `{head} ...` reaches the system or a \
                 `.git` directory (user ruling 2026-12-11). Spell the path literally."
            ));
        }
    }
    // 2. undetermined variable at a target path
    let real = views.last().copied().unwrap_or(&c.argv[..]);
    // Every view that ends where the argv ends is a candidate real command: behind a wrapper
    // with no exact option table ([`unlisted_wrapper_views`]) the real command is one of several
    // views, not necessarily the last.
    let argv_end = c.argv.as_ptr_range().end;
    let target_vars = c.write_targets.iter().any(is_undetermined_var)
        || views
            .iter()
            .copied()
            .filter(|v| std::ptr::eq(v.as_ptr_range().end, argv_end))
            .chain(std::iter::once(real))
            .any(|v| view_has_undetermined_target(c, v));
    if target_vars {
        let head = real.iter().find_map(known).unwrap_or("(command)");
        return Some(format!(
            "blastguard: 対象パスに値が決まらない変数がある (`{head} ...`: a `$X` / `${{X}}` / `$(..)` / backtick \
             word whose value the line does not determine stands where a target path goes; user ruling \
             2026-12-08). Spell the path literally, or bind it on the same line (`X=/tmp/a && ...`)."
        ));
    }
    None
}

/// Whether `real`, a suffix view of `c.argv`, has an undetermined variable where a target goes.
fn view_has_undetermined_target(c: &PolicyCmd, real: &[WordVal]) -> bool {
    let raws = raw_of(c, real);
    sed_w_name_is_variable(real, raws)
        || target_words(real, raws).iter().any(|w| {
            is_undetermined_var(w)
                && !real
                    .iter()
                    .position(|x| std::ptr::eq(x, *w))
                    .and_then(|i| raws.get(i))
                    .is_some_and(|r| is_fresh_temp_operand(w, r))
        })
}

/// Whether the unquoted glob word `raw` (a write / destroy target) can expand onto something
/// docs/specs/blastguard-policy.md protects (section 0, ruling 2026-12-11 option 2). The glob's
/// fixed directory -- the text before its first glob character, cut at the last `/` -- is made
/// absolute (`~`, `$HOME` and `${HOME}` -- also double-quoted -- from HOME, relative from the cwd) and `..` resolved lexically; then it reaches:
/// * a section 2 system directory, `/` itself included ([`crate::deletion::is_system_path`]);
/// * a protected gate / config path ([`crate::exclude::is_protected_path`]);
/// * anything named `.git` (the raw text contains `.git`);
/// * a shell init file: the directory is HOME and the next component starts with `.`.
///
/// When HOME or the cwd needed for the resolution is unknown, or the word starts with `~user`,
/// the place cannot be determined and the answer is `true` (restrictive, CLAUDE.md section 3).
/// The environment a glob target of `c` is resolved in, and the own-worktree lift that still
/// applies:
/// * no `cd` applies (the evaluator's `HOOK_CWD` marker): the hook's env and lift, unchanged;
/// * a literal `cd` placed it at an absolute path: that path as the cwd, no lift unless it is the
///   hook's own cwd;
/// * anything else (a `cd` the text cannot place, a non-absolute result): cwd `None`, which
///   [`glob_reach`] answers as "reaches" (restrictive, CLAUDE.md section 3), and no lift.
fn cwd_env_for<'a>(
    c: &PolicyCmd,
    env: &HookEnv,
    own_wt: Option<&'a str>,
) -> (HookEnv, Option<&'a str>) {
    use harness_core::verdict::Determination;
    let mut e = env.clone();
    if c.cwd_is_hook_cwd() {
        return (e, own_wt);
    }
    match &c.cwd {
        Determination::Known(dir) if dir.starts_with('/') => {
            let same = env.cwd.as_deref() == Some(dir.as_str());
            e.cwd = Some(dir.clone());
            (e, if same { own_wt } else { None })
        }
        _ => {
            e.cwd = None;
            (e, None)
        }
    }
}

fn glob_reaches_protected(raw: &str, env: &HookEnv, own_wt: Option<&str>) -> bool {
    glob_reach(raw, env, false, own_wt)
}

/// Only the last bullet of [`glob_reaches_protected`] (backlog 5866c8af): the glob's fixed
/// directory is HOME and the next component starts with `.`, so it can match a shell init file
/// (`~/.*`, `~/.bash*`, `$HOME/.bash*`). Unresolvable HOME / cwd / `~user` is still `true`.
/// Used for redirect targets, where the system / protected / `.git` axes are judged elsewhere.
pub(crate) fn glob_reaches_home_dotfile(raw: &str, env: &HookEnv) -> bool {
    glob_reach(raw, env, true, None)
}

fn glob_reach(raw: &str, env: &HookEnv, home_dotfile_only: bool, own_wt: Option<&str>) -> bool {
    let r = raw.trim_matches(['"', '\'']);
    // `.git` anywhere in the word is a reach, except that a component spelled exactly
    // `.githooks` is only a protected-path question (judged below, with the own-worktree lift).
    let mut githooks_only = false;
    if !home_dotfile_only && r.contains(".git") {
        let only_githooks = r
            .split('/')
            .filter(|c| c.contains(".git"))
            .all(|c| c == ".githooks");
        if !only_githooks || own_wt.is_none() {
            return true;
        }
        githooks_only = true;
    }
    let meta = r.find(['*', '?', '[', '(']).unwrap_or(r.len());
    let (dir, component) = match r[..meta].rfind('/') {
        Some(i) => (&r[..=i], &r[i + 1..]),
        None => ("", r),
    };
    // `$HOME` / `${HOME}` (also as `"$HOME"/..`, whose closing quote survives the end trim) at the
    // start of the directory followed by `/` or the end is HOME, exactly like `~`.
    let home_var_rest = ["${HOME}\"", "$HOME\"", "${HOME}", "$HOME"]
        .iter()
        .find_map(|p| dir.strip_prefix(p))
        .filter(|rest| rest.is_empty() || rest.starts_with('/'));
    let absolute = if let Some(rest) = home_var_rest.or_else(|| dir.strip_prefix('~')) {
        let tilde = dir.starts_with('~');
        if tilde && !(rest.is_empty() || rest.starts_with('/')) {
            return true; // `~user/...`
        }
        match env.home.as_deref().filter(|h| !h.is_empty()) {
            Some(home) => format!("{home}/{rest}"),
            None => return true,
        }
    } else if dir.starts_with('/') {
        dir.to_string()
    } else {
        match &env.cwd {
            Some(cwd) => format!("{cwd}/{dir}"),
            None => return true,
        }
    };
    let resolved = lexical_absolute(&absolute);
    if let Some(root) = own_wt.filter(|_| !home_dotfile_only) {
        if strictly_inside_own_worktree(&resolved, root)
            && !crate::deletion::is_system_path(&resolved)
            && !crate::exclude::is_worktree_still_protected(&resolved)
            && !crate::exclude::is_worktree_still_protected(&format!("{resolved}/x"))
        {
            // The linked-worktree lift (user ruling 2026-10-03), as the literal spelling gets it.
            return false;
        }
        if githooks_only {
            return true;
        }
    }
    // The glob expands in the directory the kernel reaches, symlinks followed (backlog
    // 4c9b5b32 item 11: `cd homelnk && touch .z*` with `homelnk -> ~` reached ~/.zshrc
    // while the lexical spelling did not). An existing directory is judged both as
    // spelled and as resolved; a directory that does not exist matches nothing.
    let real = std::fs::canonicalize(&resolved)
        .ok()
        .and_then(|p| p.to_str().map(str::to_string));
    let places: Vec<&str> = std::iter::once(resolved.as_str())
        .chain(real.as_deref())
        .collect();
    if !home_dotfile_only
        && places
            .iter()
            .any(|p| crate::deletion::is_system_path(p) || crate::exclude::is_protected_path(p))
    {
        return true;
    }
    if !component.starts_with('.') {
        return false;
    }
    let home = env.home.as_deref().map(lexical_absolute);
    let real_home = home
        .as_deref()
        .and_then(|h| std::fs::canonicalize(h).ok())
        .and_then(|p| p.to_str().map(str::to_string));
    places
        .iter()
        .any(|p| home.as_deref() == Some(*p) || real_home.as_deref().is_some_and(|h| h == *p))
}

/// Whether every simple command of the line is a plain writer that neither links, moves, runs
/// another program nor binds a variable: the same precondition `detect`'s `checkout_exempt_eligible`
/// puts on the linked-worktree lift (a line that can change the tree before its own later write
/// runs -- `mv`/`ln -s` onto the main tree's `.githooks` -- defeats the placement observed now).
/// `cd` is allowed (the glob is resolved against the payload cwd, as before). Anything else,
/// including an empty or unknown head, is `false` (restrictive).
fn line_is_plain(cmds: &[PolicyCmd]) -> bool {
    const PLAIN: &[&str] = &[
        "cd", "echo", "printf", "cat", "tee", "truncate", "sort", "uniq", "touch", "chmod",
    ];
    !cmds.is_empty()
        && cmds.iter().all(|c| {
            c.assignment_names.is_empty()
                && c.argv
                    .first()
                    .and_then(known)
                    .is_some_and(|h| PLAIN.contains(&h))
        })
}

/// The root of the linked worktree checkout that contains `cwd` (its `.git` is a file naming a
/// different main checkout), canonicalised; `None` for the main checkout, a non-repo, or anything
/// unreadable (no lift).
fn own_linked_worktree(cwd: &str) -> Option<String> {
    let roots = repo_roots(cwd);
    if roots.len() < 2 {
        return None;
    }
    let real = std::fs::canonicalize(&roots[0]).ok()?;
    real.to_str().map(str::to_string)
}

/// `resolved` (absolute, lexical) is strictly below `root` (the canonical own linked worktree
/// root) and still is once its symlinks are resolved: the deepest existing ancestor is
/// canonicalised, so `<wt>/lnk/.githooks` with `lnk -> <main>` does not count.
fn strictly_inside_own_worktree(resolved: &str, root: &str) -> bool {
    let mut cur = PathBuf::from(resolved);
    let mut tail = PathBuf::new();
    let real = loop {
        if let Ok(r) = std::fs::canonicalize(&cur) {
            break r.join(&tail);
        }
        let Some(name) = cur.file_name().map(|n| n.to_os_string()) else {
            return false;
        };
        tail = Path::new(&name).join(&tail);
        if !cur.pop() {
            return false;
        }
    };
    real.starts_with(root) && real != Path::new(root)
}

/// `path` (absolute) with empty / `.` components dropped and `..` applied lexically; `..` above
/// the root stays at the root. Always starts with `/`, never ends with one unless it is `/`.
fn lexical_absolute(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("/{}", parts.join("/"))
}

fn head_is_git(v: &[WordVal]) -> bool {
    v.first()
        .and_then(known)
        .is_some_and(|h| basename(h) == "git")
}

fn is_git_redirect_name(n: &str) -> bool {
    crate::shape::GIT_REDIRECT_ENV.contains(&n)
        || n.starts_with("GIT_CONFIG_KEY_")
        || n.starts_with("GIT_CONFIG_VALUE_")
}

/// Words that set / export / unset a variable.
const ENV_SETTERS: &[&str] = &[
    "export", "declare", "typeset", "readonly", "local", "env", "unset",
];

/// A description of the git-repointing form this command uses, if any: a prefix assignment, an
/// `export` / `declare -x` / `env X=..` / `unset` of a git-redirecting variable, or a git option
/// (`--git-dir`, `--work-tree`, `--namespace`, `-c core.worktree=` / `core.bare=`).
fn git_repoint(c: &PolicyCmd, views: &[&[WordVal]]) -> Option<String> {
    if let Some(n) = c.assignment_names.iter().find(|n| is_git_redirect_name(n)) {
        return Some(format!("assigning `{n}`"));
    }
    for v in views {
        // The text of each word: its value when known, else its source text with the quotes
        // dropped. A word whose VALUE is undetermined (`--work-tree="$WT"`, `GIT_WORK_TREE=$U`)
        // still SPELLS the option or the variable name, and the denylist is about the spelling:
        // "undetermined" must not be weaker than a literal value (CLAUDE.md section 3).
        let raws = aligned_raw(c, v);
        let text = |i: usize| -> Option<String> {
            let w = v.get(i)?;
            match known(w) {
                Some(s) => Some(s.to_string()),
                None => raws
                    .and_then(|r| r.get(i))
                    .map(|r| r.replace(['"', '\'', '\\'], "")),
            }
        };
        let Some(head_text) = text(0) else { continue };
        let head = basename(&head_text);
        if ENV_SETTERS.contains(&head) {
            for i in 1..v.len() {
                let Some(w) = text(i) else { continue };
                let name = w.split('=').next().unwrap_or(&w);
                if is_git_redirect_name(name) {
                    return Some(format!("`{head} ... {name}`"));
                }
            }
        }
        // Builtins that bind a variable BY NAME (`printf -v NAME`, `read NAME`, `mapfile NAME`):
        // the same denylist, the name is spelled in the words.
        if NAME_BINDERS.contains(&head) {
            for i in 1..v.len() {
                let Some(w) = text(i) else { continue };
                // `printf -vNAME` binds NAME with the option attached to it.
                let name = w.strip_prefix("-v").filter(|n| !n.is_empty()).unwrap_or(&w);
                if is_git_redirect_name(name) {
                    return Some(format!("`{head} ... {name}`"));
                }
            }
        }
        if head == "git" {
            let mut i = 1;
            while let Some(t) = text(i) {
                let lower = t.to_ascii_lowercase();
                if ["--git-dir", "--work-tree", "--namespace"]
                    .iter()
                    .any(|o| t == *o || t.starts_with(&format!("{o}=")))
                {
                    return Some(format!("`git {t}`"));
                }
                if t == "-c" {
                    let cfg = text(i + 1).unwrap_or_default().to_ascii_lowercase();
                    if cfg.starts_with("core.worktree") || cfg.starts_with("core.bare") {
                        return Some(format!("`git -c {cfg}`"));
                    }
                    i += 2;
                } else if lower.starts_with("-c") && t.len() > 2 {
                    let cfg = lower[2..].to_string();
                    if cfg.starts_with("core.worktree") || cfg.starts_with("core.bare") {
                        return Some(format!("`git {t}`"));
                    }
                    i += 1;
                } else if t == "-C" {
                    i += 2;
                } else if t.starts_with('-') {
                    i += 1;
                } else {
                    break;
                }
            }
        }
    }
    None
}

/// Builtins that assign a variable named by one of their words.
const NAME_BINDERS: &[&str] = &["printf", "read", "mapfile", "readarray", "getopts"];

/// The source text of the words of `v` when `v` is a suffix of `c.argv` (a wrapper-stripped view),
/// parallel to `v`; `None` when `v` is not (a `find -exec` clause) and no text can be paired.
fn aligned_raw<'a>(c: &'a PolicyCmd, v: &[WordVal]) -> Option<&'a [String]> {
    let off = c.argv.len().checked_sub(v.len())?;
    let same = std::ptr::eq(v.as_ptr(), c.argv.get(off..)?.as_ptr());
    let raws = c.argv_raw.get(off..)?;
    (same && raws.len() == v.len()).then_some(raws)
}

/// `sudo` / `doas` / `pkexec` / `sudoedit`, and `su` when it runs a command (`-c`).
fn elevation_word(v: &[WordVal]) -> Option<String> {
    // The name is folded the way a case-insensitive volume resolves it: APFS runs `/usr/bin/SUDO`
    // and `/usr/bin/\u{17f}udo` as the real `sudo` (observed with `ls`), so the match is on the
    // folded basename, not the spelling.
    let folded = fold_command_name(basename(known(v.first()?)?));
    let name = folded.as_str();
    match name {
        "sudo" | "doas" | "pkexec" | "sudoedit" => Some(folded),
        "su" => v
            .iter()
            .skip(1)
            .filter_map(known)
            .any(|t| {
                t == "--command" || (t.starts_with('-') && !t.starts_with("--") && t.contains('c'))
            })
            .then_some(folded),
        _ => None,
    }
}

/// The command-name case fold of a case-insensitive Unicode volume: ASCII lowercase, plus the two
/// non-ASCII characters whose simple case fold is an ASCII letter (U+017F long s -> `s`, U+212A
/// Kelvin sign -> `k`). Any other non-ASCII character is kept, so the name stays unequal to every
/// listed command.
pub(crate) fn fold_command_name(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{17f}' => 's',
            '\u{212a}' => 'k',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

pub(crate) fn known(w: &WordVal) -> Option<&str> {
    match w {
        WordVal::Known(s) => Some(s.as_str()),
        _ => None,
    }
}

fn is_glob(w: &WordVal) -> bool {
    matches!(w, WordVal::Complex(Complexity::Glob))
}

/// A target word that is exactly one double-quoted variable (`"$x"`, `"${x}"`) whose value
/// is the fresh directory of `x=$(mktemp -d)` ([`crate::detect::expand::FRESH_TEMP_REASON`]): it is a
/// path that did not exist before, or empty (`rm -rf ""` removes nothing). The evaluator hands
/// that reason only to a word that is exactly the substitution or a plain copy of it, and the
/// raw text must be one plain variable: `"$x"/*`, `"$x/etc"` and `${x%/*}` keep their Deny.
fn is_fresh_temp_operand(w: &WordVal, raw: &str) -> bool {
    let WordVal::Undetermined(gap) = w else {
        return false;
    };
    if gap.reason() != crate::detect::expand::FRESH_TEMP_REASON {
        return false;
    }
    // Double-quoted only: an unquoted `$x` is word-split and globbed, and a TMPDIR with a space
    // in it would make `rm -rf $x` remove its first half.
    let Some(inner) = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')) else {
        return false;
    };
    let name = inner
        .strip_prefix("${")
        .and_then(|r| r.strip_suffix('}'))
        .or_else(|| inner.strip_prefix('$'));
    name.is_some_and(|n| {
        !n.is_empty()
            && !n.starts_with(|c: char| c.is_ascii_digit())
            && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// `sed "w $T" f`: the `w` / `W` command (or `s///w`) names a file, which is a target path
/// like a redirect's (review 14c F3, section 7 item 2). It is undetermined when the command
/// has a word the line does not determine AND a `w` file name in the script text holds a
/// `$` expansion. A wholly undetermined script (`sed "$S" f`) names no `w` file in its text and
/// is NOT this rule's (it needs a ruling); a variable bound on the line leaves the words
/// determined, so this stays quiet.
fn sed_w_name_is_variable(real: &[WordVal], raws: &[String]) -> bool {
    let Some(name) = real.first().and_then(known).map(basename) else {
        return false;
    };
    if !matches!(name, "sed" | "gsed") || !real.iter().skip(1).any(is_undetermined_var) {
        return false;
    }
    let args: Vec<&str> = raws.iter().skip(1).map(String::as_str).collect();
    crate::detect::w_names_use_variable(&args)
}

/// A word with no determined value that is not a glob / brace (those have their own rules).
fn is_undetermined_var(w: &WordVal) -> bool {
    match w {
        WordVal::Known(_) => false,
        WordVal::Complex(Complexity::Glob | Complexity::Brace) => false,
        WordVal::Complex(_) | WordVal::Undetermined(_) => true,
    }
}

/// `argv` and, one wrapper at a time, the same words with the leading wrapper removed.
pub(crate) fn views(argv: &[WordVal]) -> Vec<&[WordVal]> {
    let mut out = vec![argv];
    let mut cur = argv;
    loop {
        if let Some(next) = strip_wrapper(cur) {
            out.push(next);
            cur = next;
            continue;
        }
        let extra = unlisted_wrapper_views(cur);
        let Some(last) = extra.last().copied() else {
            break;
        };
        out.extend(extra);
        cur = last;
    }
    // `find ... -exec CMD ... ;` / `-execdir` / `-ok` / `-okdir` run CMD like a wrapper does: each
    // clause is a command of its own (and may itself be wrapped, `-exec sudo ls \;`).
    // `views(clause)` already expands the clause's own finds: only the views above are scanned here
    // (re-scanning the added ones was exponential in the nesting depth).
    let scanned = out.len();
    let mut i = 0;
    while i < scanned {
        let view = out[i];
        i += 1;
        if view.first().and_then(known).map(basename) != Some("find") {
            continue;
        }
        for clause in find_exec_clauses(view) {
            out.extend(views(clause));
        }
    }
    out
}

/// The command words of each `-exec` / `-execdir` / `-ok` / `-okdir` clause of a `find`, up to its
/// `;` or `+` terminator (an unterminated clause runs to the end).
pub(crate) fn find_exec_clauses(w: &[WordVal]) -> Vec<&[WordVal]> {
    let mut out = Vec::new();
    let mut i = 1;
    while i < w.len() {
        if matches!(known(&w[i]), Some("-exec" | "-execdir" | "-ok" | "-okdir")) {
            let start = i + 1;
            let mut end = start;
            while end < w.len() && !matches!(known(&w[end]), Some(";" | "+")) {
                end += 1;
            }
            if end > start {
                out.push(&w[start..end]);
            }
            i = end;
        }
        i += 1;
    }
    out
}

/// Views behind an exec-wrapper that [`WRAPPERS`] has no exact option table for (`taskset`,
/// `chrt`, `stdbuf`, `ionice`, `flock`, ...): one view per command-word candidate the
/// destructive-target layer's own wrapper reading (`words::wrapped_command_heads`, driven by
/// `words::is_exec_wrapper`, the single wrapper set) yields, so a `~` / `$HOME` operand behind
/// them is judged on the same command the target layer judges (review ee08 Q4). Ambiguity gives
/// more views, never fewer. A word with no determined text is a placeholder token: it can be a
/// candidate but never names a command.
fn unlisted_wrapper_views(w: &[WordVal]) -> Vec<&[WordVal]> {
    let tokens: Vec<&str> = w.iter().map(|x| known(x).unwrap_or("\u{1}")).collect();
    crate::detect::wrapped_command_heads(&tokens)
        .into_iter()
        .filter(|&i| i > 0 && i < w.len())
        .map(|i| &w[i..])
        .collect()
}

fn strip_wrapper(w: &[WordVal]) -> Option<&[WordVal]> {
    let name = basename(known(w.first()?)?);
    let (_, value_flags, positionals) = WRAPPERS.iter().find(|(n, _, _)| *n == name)?;
    let mut i = 1;
    while let Some(word) = w.get(i) {
        let Some(t) = known(word) else { break };
        if t == "--" {
            i += 1;
            break;
        }
        if t.starts_with('-') && t.len() > 1 {
            i += if value_flags.contains(&t) { 2 } else { 1 };
        } else if name == "env" && t.contains('=') {
            i += 1;
        } else {
            break;
        }
    }
    i += positionals;
    // `timeout 5 -- CMD`: the `--` after the positional ends the options and is no command.
    if *positionals > 0 && w.get(i).and_then(known) == Some("--") {
        i += 1;
    }
    (i < w.len()).then(|| &w[i..])
}

pub(crate) fn basename(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

/// The command line a view stands for, an undetermined word shown as `\u{1}` (so a prefix row
/// still sees the words before it and an exact row never matches it).
fn render(w: &[WordVal]) -> String {
    w.iter()
        .map(|x| known(x).unwrap_or("\u{1}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The line, and the line with a path-qualified command word reduced to its basename.
fn candidates(text: &str) -> Vec<String> {
    let mut out = vec![text.to_string()];
    let (head, rest) = text.split_once(' ').unwrap_or((text, ""));
    if head.contains('/') {
        let b = basename(head);
        out.push(if rest.is_empty() {
            b.to_string()
        } else {
            format!("{b} {rest}")
        });
    }
    out
}

/// `env -S STRING` / `--split-string STRING` (also `-SSTRING`, `--split-string=STRING`, bundled
/// `-iS…`): the command line env runs, as shell text — the operand split by env's own rules
/// ([`crate::detect::env_split_argv`]), each word quoted, then the words after the operand. Without
/// this the policy rows only see `env`'s `-S` as a value-taking option and never the split words
/// (`env -S 'sudo ls'` was not read as `sudo ls`, backlog 4c9b5b32 item 55). `None` when the call
/// has no `-S`, or when the operand or a later word is undetermined or does not split.
fn env_split_script(v: &[WordVal]) -> Option<String> {
    let quote = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
    let mut i = 1;
    while let Some(w) = v.get(i) {
        let t = known(w)?;
        if t == "--" || !t.starts_with('-') {
            if t != "--" && t.contains('=') {
                i += 1;
                continue;
            }
            return None;
        }
        if matches!(t, "-u" | "-C" | "-P" | "--unset" | "--chdir") {
            i += 2;
            continue;
        }
        let (operand, next) = if t == "--split-string" {
            (known(v.get(i + 1)?)?, i + 2)
        } else if let Some(inline) = t.strip_prefix("--split-string=") {
            (inline, i + 1)
        } else if !t.starts_with("--") && t.contains('S') {
            let at = t.find('S')?;
            // A value-taking letter before `S` swallows the rest of the token.
            if t[1..at].contains(['u', 'C', 'P']) {
                return None;
            }
            match &t[at + 1..] {
                "" => (known(v.get(i + 1)?)?, i + 2),
                inline => (inline, i + 1),
            }
        } else {
            i += 1;
            continue;
        };
        let mut words = crate::detect::env_split_argv(operand).ok()?;
        for rest in &v[next..] {
            words.push(known(rest)?.to_string());
        }
        return Some(words.iter().map(|w| quote(w)).collect::<Vec<_>>().join(" "));
    }
    None
}

pub(crate) fn shell_c_script(v: &[WordVal]) -> Option<String> {
    let name = basename(known(v.first()?)?);
    if name == "env" {
        return env_split_script(v);
    }
    if !matches!(name, "sh" | "bash" | "zsh" | "dash" | "ksh") {
        return None;
    }
    let mut i = 1;
    while let Some(w) = v.get(i) {
        let t = known(w)?;
        if t.starts_with('-') && !t.starts_with("--") && t.contains('c') {
            return known(v.get(i + 1)?).map(str::to_string);
        }
        if t.starts_with('-') {
            i += 1;
        } else {
            return None;
        }
    }
    None
}

/// The source text of the words of `real`, a suffix of `c.argv` (wrappers are stripped from the
/// front only).
fn raw_of<'a>(c: &'a PolicyCmd, real: &[WordVal]) -> &'a [String] {
    let off = c.argv.len().saturating_sub(real.len());
    c.argv_raw.get(off..).unwrap_or(&[])
}

/// The words of `real` (the command after wrappers) that stand where a target path goes. `raw` is
/// the source text of `real`'s words (parallel), for the keyed forms whose key is lost once the
/// value is undetermined (`of=$X`).
fn target_words<'a>(real: &'a [WordVal], raw: &[String]) -> Vec<&'a WordVal> {
    let Some(name) = real.first().and_then(known).map(basename) else {
        return Vec::new();
    };
    let args = &real[1..];
    let raw = raw.get(1..).unwrap_or(&[]);
    let Some((_, pos, value_flags)) = TARGET_ROWS.iter().find(|(n, _, _)| *n == name) else {
        return Vec::new();
    };
    match pos {
        Pos::Keyed(keys) => keyed_targets(args, raw, keys),
        Pos::InPlace => in_place_targets(name, args),
        _ => operand_targets(*pos, args, value_flags),
    }
}

fn keyed_targets<'a>(args: &'a [WordVal], raw: &[String], keys: &[&str]) -> Vec<&'a WordVal> {
    let mut out = Vec::new();
    for (i, w) in args.iter().enumerate() {
        let text = raw.get(i).map(String::as_str).unwrap_or("");
        let text = text.trim_start_matches(['"', '\'']);
        for key in keys {
            if key.ends_with('=') {
                if text.starts_with(key) {
                    out.push(w);
                }
            } else if known(w) == Some(*key) || text == *key {
                out.extend(args.get(i + 1));
            } else if key.len() == 2 && !text.starts_with("--") && text.starts_with(key) {
                // attached short form: `-o$X`
                out.push(w);
            }
        }
    }
    out
}

pub(crate) fn in_place_targets<'a>(name: &str, args: &'a [WordVal]) -> Vec<&'a WordVal> {
    // Letters of a short-option cluster that take the rest of the cluster / next word as a script.
    let script_letters: &[char] = if name == "perl" {
        &['e', 'E']
    } else {
        &['e', 'f']
    };
    let mut in_place = false;
    let mut script_given = false;
    let mut operands: Vec<&WordVal> = Vec::new();
    let mut flags_done = false;
    let mut i = 0;
    while i < args.len() {
        let w = &args[i];
        i += 1;
        let t = match known(w) {
            Some(t) if !flags_done && t == "--" => {
                flags_done = true;
                continue;
            }
            Some(t) if !flags_done && t.starts_with('-') && t.len() > 1 => t,
            _ => {
                operands.push(w);
                continue;
            }
        };
        if let Some(long) = t.strip_prefix("--") {
            let key = long.split('=').next().unwrap_or(long);
            match key {
                "in-place" => in_place = true,
                "expression" | "file" => {
                    script_given = true;
                    if !long.contains('=') {
                        i += 1;
                    }
                }
                _ => {}
            }
            continue;
        }
        let cluster = &t[1..];
        for (at, ch) in cluster.char_indices() {
            if ch == 'i' {
                in_place = true;
                // BSD `sed -i ''`: the empty word right after a bare `-i` is its
                // backup suffix, not an operand (else the script, no longer the
                // first operand, would be taken for a target: backlog fa345302).
                if name != "perl"
                    && cluster == "i"
                    && args.get(i).and_then(known).is_some_and(str::is_empty)
                {
                    i += 1;
                }
                break;
            }
            if script_letters.contains(&ch) {
                script_given = true;
                if cluster[at + ch.len_utf8()..].is_empty() {
                    i += 1;
                }
                break;
            }
        }
    }
    if !in_place {
        return Vec::new();
    }
    let skip = usize::from(!script_given);
    operands.into_iter().skip(skip).collect()
}

fn operand_targets<'a>(pos: Pos, args: &'a [WordVal], value_flags: &[&str]) -> Vec<&'a WordVal> {
    let mut out: Vec<&WordVal> = Vec::new();
    let mut operands: Vec<&WordVal> = Vec::new();
    let mut dir_flag: Option<&WordVal> = None;
    let mut i = 0;
    let mut flags_done = false;
    while i < args.len() {
        let w = &args[i];
        match known(w) {
            Some("--") if !flags_done => {
                flags_done = true;
            }
            Some(t) if !flags_done && t.starts_with('-') && t.len() > 1 => {
                if matches!(pos, Pos::Dest) && (t == "-t" || t == "--target-directory") {
                    dir_flag = args.get(i + 1);
                    i += 1;
                } else if matches!(pos, Pos::Rest)
                    && !t.starts_with("--")
                    && !t[1..].chars().all(|c| "RfHhLPvc".contains(c))
                {
                    // `chmod -w f`: a symbolic mode, the first operand.
                    operands.push(w);
                } else if value_flags.contains(&t) {
                    i += 1;
                }
            }
            _ => operands.push(w),
        }
        i += 1;
    }
    match pos {
        Pos::All => out.extend(operands),
        Pos::Rest => out.extend(operands.into_iter().skip(1)),
        Pos::Dest => {
            if let Some(d) = dir_flag {
                out.push(d);
            } else if let Some(last) = operands.last() {
                out.push(last);
            }
        }
        Pos::Last => out.extend(operands.last()),
        Pos::Keyed(_) | Pos::InPlace => {}
    }
    out
}

// ------------------------------------------------------------------ settings

/// One `permissions.deny` `Bash(...)` row.
struct Row {
    file: PathBuf,
    /// The row as written, e.g. `Bash(fdisk:*)`.
    raw: String,
    pattern: String,
}

impl Row {
    fn matches_text(&self, text: &str) -> Option<String> {
        pattern_matches(&self.pattern, text).then(|| {
            format!(
                "blastguard: this command matches the project's `permissions.deny` row {} in {} \
                 (user ruling 2026-12-08: settings may add Denies for the repo). Settings can only add \
                 Denies; blastguard never relaxes one.",
                self.raw,
                self.file.display()
            )
        })
    }
}

/// Claude Code's Bash rule syntax: `cmd:*` is a word-boundary prefix, `*` elsewhere is a
/// wildcard, anything else is an exact command.
fn pattern_matches(pattern: &str, text: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    if let Some(prefix) = pattern.strip_suffix(":*") {
        let prefix = prefix.trim_end();
        return !prefix.is_empty()
            && (text == prefix
                || (text.starts_with(prefix) && text[prefix.len()..].starts_with(' ')));
    }
    if pattern.contains('*') {
        return wildcard(pattern, text);
    }
    pattern == text
}

/// `*` matches any run of characters (including none).
fn wildcard(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let Some((first, rest)) = parts.split_first() else {
        return false;
    };
    let Some(mut tail) = text.strip_prefix(first) else {
        return false;
    };
    let Some((last, middle)) = rest.split_last() else {
        return tail.is_empty();
    };
    for m in middle {
        match tail.find(m) {
            Some(at) => tail = &tail[at + m.len()..],
            None => return false,
        }
    }
    tail.ends_with(last) && tail.len() >= last.len()
}

/// The repo roots of `cwd`: the checkout containing it and, for a linked worktree, the main
/// checkout (`<main>/.git/worktrees/<name>` -> `<main>`).
pub(crate) fn repo_roots(cwd: &str) -> Vec<PathBuf> {
    for dir in Path::new(cwd).ancestors() {
        let dot_git = dir.join(".git");
        let Ok(meta) = std::fs::symlink_metadata(&dot_git) else {
            continue;
        };
        let mut roots = vec![dir.to_path_buf()];
        if meta.is_file() {
            if let Some(main) = main_root_of_linked(dir, &dot_git) {
                if main != dir {
                    roots.push(main);
                }
            }
        }
        return roots;
    }
    Vec::new()
}

/// The file's text; `None` when it is absent OR unreadable. Ignoring an unreadable file is the
/// ruling for settings (「読めない設定は無視」) and, for a `.git` pointer, only loses the extra main
/// checkout root (the worktree's own root is still read). Goes through the harness boundary.
fn read_text(path: &Path) -> Option<String> {
    match harness_core::boundary::read_to_string(path) {
        harness_core::verdict::Determination::Known(text) => text,
        harness_core::verdict::Determination::Undetermined(why) => ignored_unreadable(path, &why),
    }
}

/// The declared, not silent, form of "unreadable settings are ignored" (user ruling 2026-12-08,
/// verbatim 「読めない設定は無視」): Bash is not stopped, the built-in verdict stands, and the
/// skipped file is named on stderr so the omission is visible to whoever reads the hook log.
fn ignored_unreadable(path: &Path, why: &dyn std::fmt::Display) -> Option<String> {
    eprintln!(
        "blastguard: ignoring unreadable settings file {} ({why}); built-in verdicts only",
        path.display()
    );
    None
}

fn main_root_of_linked(dir: &Path, dot_git: &Path) -> Option<PathBuf> {
    let text = read_text(dot_git)?;
    let gitdir = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
    let gitdir = if Path::new(gitdir).is_absolute() {
        PathBuf::from(gitdir)
    } else {
        dir.join(gitdir)
    };
    let worktrees = gitdir
        .ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "worktrees"))?;
    let common = worktrees.parent()?;
    common.parent().map(Path::to_path_buf)
}

fn settings_rows(cwd: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    for root in repo_roots(cwd) {
        for name in ["settings.json", "settings.local.json"] {
            let file = root.join(".claude").join(name);
            // Missing, unreadable or malformed: ignored (user ruling 2026-12-08).
            let Some(text) = read_text(&file) else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            let Some(deny) = v
                .get("permissions")
                .and_then(|p| p.get("deny"))
                .and_then(|d| d.as_array())
            else {
                continue;
            };
            for item in deny {
                let Some(raw) = item.as_str() else { continue };
                let raw = raw.trim();
                let Some(inner) = raw.strip_prefix("Bash(").and_then(|r| r.strip_suffix(')'))
                else {
                    continue;
                };
                if inner.trim().is_empty() {
                    continue;
                }
                rows.push(Row {
                    file: file.clone(),
                    raw: raw.to_string(),
                    pattern: inner.to_string(),
                });
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_wildcard_and_exact_patterns() {
        assert!(pattern_matches("fdisk:*", "fdisk"));
        assert!(pattern_matches("fdisk:*", "fdisk -l"));
        assert!(!pattern_matches("fdisk:*", "fdiskx"));
        assert!(pattern_matches("npm run deploy", "npm run deploy"));
        assert!(!pattern_matches("npm run deploy", "npm run deploy-docs"));
        assert!(pattern_matches("git push * main", "git push origin main"));
        assert!(!pattern_matches("git push * main", "git push origin dev"));
        assert!(pattern_matches("ls *", "ls -la"));
        assert!(!pattern_matches("", "x"));
    }
}
