//! The mission filter (user ruling 2026-12-08, verbatim): "blastguardのミッションは
//! システムを破壊しない、repoはmainを破壊しないことで、他は許可するし、他のことは
//! しない。" / "判定できる範囲で破壊であるなら止めてもいいが、そうでないなら許可する
//! しユーザの指示で削除するならallowにする" / "PermissionのAskは根絶が目標".
//!
//! The detector pipeline still produces `Deny` / `Ask` for many reasons. Right
//! before the verdict is emitted, [`apply`] resolves every such verdict: it stays
//! `Deny` only when the rule that produced it is in [`KEEP`] (a destruction of the
//! system, of protected gate/config files, or of `main`); everything else becomes
//! `Allow` -- including an `Ask`, an unreadable payload and an analysis limit whose
//! rule is not in [`KEEP`]. An `Ask` or analysis limit whose rule IS in [`KEEP`]
//! stays `Deny`: e.g. the two undetermined git-alias rules
//! (`analysis-limit-git-config-alias`, `git-alias-unsettled-ask`), since an alias
//! of undetermined value may be a `!shell` alias.
//! One exception is by reason, not by rule id: a main-tree refusal carrying
//! [`crate::main_tree::UNRECOVERABLE_MARK`] (delete/overwrite of an existing untracked
//! file of the main checkout from a linked worktree; ruling 2026-12-15) stays `Deny`
//! whichever rule rendered it. Tracked main-tree files stay `Allow` (history restores them).
//! The unbounded / untracked-destination unknown writers of `detect::main_writer` (b5cf75f6) carry it too.
//! The hook's OWN failure (internal error, unreadable payload, panic,
//! unloadable rules) is a refusal ([`Principle::Internal`]), not a pass.

use crate::mission_line::LineCtx;
use crate::model::Decision;
use crate::ruleengine::{ask_rule_entries, ask_rule_ids_for, deny_rule_entries};

/// Why a rule is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Principle {
    /// Destroys the system (devices, host, system paths, user home assets).
    System,
    /// Disarms the protected gate/config files (the guard's own tripwires).
    Protected,
    /// Destroys `main` (conditional: see [`keep_rule`]).
    Main,
    /// The hook itself is broken (internal error, rules unloadable): refuse.
    Internal,
}

/// The ONLY places a `Deny` survives. One place, one list.
pub const KEEP: &[(&str, Principle)] = &[
    // ---- system: destructive_device.toml (device-shred-confined excluded) ----
    ("device-fork-bomb", Principle::System),
    ("device-mkfs", Principle::System),
    ("device-format", Principle::System),
    ("device-wipefs", Principle::System),
    ("device-blkdiscard", Principle::System),
    ("device-sgdisk-zap", Principle::System),
    ("device-disk-label", Principle::System),
    ("device-nvme-format", Principle::System),
    ("device-cryptsetup-erase", Principle::System),
    ("device-lvm-remove", Principle::System),
    ("device-hdparm-erase", Principle::System),
    ("device-badblocks-write", Principle::System),
    ("device-crontab-remove", Principle::System),
    ("device-chattr-immutable", Principle::System),
    ("device-host-power-off", Principle::System),
    ("device-shred", Principle::System),
    // device tiers (user rulings 2026-12-10)
    ("device-os-or-undetermined", Principle::System),
    ("device-dd-device", Principle::System),
    ("device-hdparm-sector", Principle::System),
    ("device-nvme-sanitize", Principle::System),
    ("device-flashrom-write", Principle::System),
    ("kill-all", Principle::System),
    ("syspaths-system", Principle::System),
    ("syspaths-home", Principle::System),
    ("harm-mark-system-target", Principle::System),
    ("fileops-system-harm", Principle::System),
    ("fileops-system-ask", Principle::System),
    ("fileops-home-asset", Principle::System),
    ("rm-system-harm", Principle::System),
    ("rm-home-asset", Principle::System),
    ("rm-system-dir-refusal", Principle::System),
    ("redirect-system-path", Principle::System),
    ("tee-system-path", Principle::System),
    ("tee-system-ask", Principle::System),
    ("find-delete-system-harm", Principle::System),
    ("find-output-file-system-harm", Principle::System),
    ("xargs-feed-system", Principle::System),
    ("interpreter-system-path-call", Principle::System),
    ("interpreter-literal-system-target", Principle::System),
    ("analysis-limit-too-complex-system-harm", Principle::System),
    // an alias whose value is undetermined may be a `!shell` alias, so what it runs is
    // undetermined (ruling-20261211-complex-deny item 2, backlog 737636b5)
    ("analysis-limit-git-config-alias", Principle::System),
    ("git-alias-unsettled-ask", Principle::System),
    // ---- protected: the gate/config files that make the guards run ----
    ("fileops-protected-disarm", Principle::Protected),
    ("fileops-protected-tree", Principle::Protected),
    ("fileops-protected-glob", Principle::Protected),
    ("rm-protected-disarm", Principle::Protected),
    ("rm-protected-tree", Principle::Protected),
    ("rm-quoted-glob-protected", Principle::Protected),
    ("rm-dotgit-link", Principle::Protected),
    ("redirect-protected-path", Principle::Protected),
    ("redirect-command-config", Principle::Protected),
    ("tee-protected-path", Principle::Protected),
    ("protected-system-glob", Principle::Protected),
    ("protected-system-new-file", Principle::Protected),
    ("protected-system-unresolved", Principle::Protected),
    ("protected-disarm", Principle::Protected),
    ("protected-tree", Principle::Protected),
    ("protected-glob", Principle::Protected),
    ("protected-path", Principle::Protected),
    // The Write / Edit tool onto the session transcript tree (`<mem>/../x.jsonl`
    // spelling included): kept as a deny, otherwise the mission filter resolved it
    // to Allow (transcript forgery hole found by the memgate test author 2026-12-13).
    ("protected-transcript-tree", Principle::Protected),
    ("filetool-git-internal", Principle::Protected),
    ("ast-deny-target", Principle::Protected),
    ("privilege-dotgit-forge", Principle::Protected),
    ("privilege-core-worktree-key", Principle::Protected),
    ("git-hookspath-deny", Principle::Protected),
    ("git-credential-config-deny", Principle::Protected),
    ("git_env_range.config_write", Principle::Protected),
    ("git_env_range.config_inject", Principle::Protected),
    ("protected-launch-agents", Principle::Protected),
    ("protected-reown", Principle::Protected),
    ("protected-landing-tree", Principle::Protected),
    ("protected-ancestor-landing", Principle::Protected),
    ("fileops-protected-disarm-ask", Principle::Protected),
    ("fileops-protected-tree-ask", Principle::Protected),
    ("fileops-protected-glob-ask", Principle::Protected),
    ("fileops-home-asset-ask", Principle::Protected),
    ("tee-append-command-config", Principle::Protected),
    ("tee-truncate-command-config", Principle::Protected),
    ("fileops-dd-command-config", Principle::Protected),
    // ---- GitHub Actions: running / configuring it needs the user's explicit request
    // (CLAUDE.md section 7; user ruling 2026-12-25, backlog 83cd0f9a). `Protected`, not `Main`
    // (`keep_rule` makes `Main` conditional on the command): these rules hit only GHA
    // operations and `.github/workflows/`, which are gate configuration ----
    ("protected-workflow-file", Principle::Protected),
    ("gh-actions-mutation", Principle::Protected),
    ("gh-api-actions-mutation", Principle::Protected),
    ("fileops-workflow-file", Principle::Protected),
    // ---- internal: the hook's own failure is a refusal, not a pass (ruling 2026-12-08) ----
    ("overlay-internal-error", Principle::Internal),
    ("overlay-payload-unreadable", Principle::Internal),
    // ---- main: only when the destination / scope is main (see keep_rule) ----
    ("git-push-force", Principle::Main),
    ("git-push-delete", Principle::Main),
    ("git-push-plus-refspec", Principle::Main),
    ("rm-main-tree", Principle::Main),
    // History cannot be recovered: all branches (unconditional).
    ("git-irreversible-gc-prune-deny", Principle::Main),
    ("git-irreversible-reflog-expire-deny", Principle::Main),
    // Whole-worktree discard: only when cwd / `-C` resolves to the main checkout.
    ("git-clean-dirs-deny", Principle::Main),
    ("git-clean-force-deny", Principle::Main),
    ("git-reset-hard-deny", Principle::Main),
    ("git-checkout-force-deny", Principle::Main),
    ("git-checkout-dashdash-dot-deny", Principle::Main),
    ("git-checkout-dot-deny", Principle::Main),
    ("git-switch-force-deny", Principle::Main),
    ("git-restore-refused-deny", Principle::Main),
    ("git-redirected-worktree-deny", Principle::Main),
    // Single-file writes into the main checkout are Allow; the exception is a
    // path inside `.git/` (corrupting main's refs/HEAD/index destroys main).
    ("filetool-main-tree-refusal", Principle::Main),
    ("tee-main-tree", Principle::Main),
    ("fileops-truncate-unconfined", Principle::Main),
    ("fileops-dd-of-write", Principle::Main),
    ("fileops-copy-dest-deny", Principle::Main),
    // git's `ext::<command>` transport runs the command the URL names; only that shape of the
    // exec ban is the mission's (the other exec shapes keep their embedded-command verdicts).
    ("git-exec-ban-deny", Principle::Main),
];

/// Reason texts of Denies built in Rust code (no rule id), by principle.
/// Matched as exact prefixes of the emitted reason.
const KEEP_SRC_REASON_PREFIXES: &[(&str, Principle)] = &[
    // main: `detect::git_call::main_ref_refusal` (branch -D/-m main, update-ref main)
    (
        "git: this deletes, renames or moves the main branch ref",
        Principle::Main,
    ),
    // internal: every "rules failed to load" Deny (the rule files are the hook's own state)
    ("blastguard rules failed to load", Principle::Internal),
];

/// Words of a git push command, quote-stripped.
/// Stands for whitespace inside one word of a per-command text ([`crate::mission_line`]), so a
/// quoted argument is not split into several words. [`ungap`] restores it where a word is a path.
pub(crate) const WORD_GAP: char = '\u{1}';

fn ungap(w: &str) -> String {
    w.replace(WORD_GAP, " ")
}

/// [`words`] with [`WORD_GAP`] back to a space: for rules that read a word as a path.
fn path_words(cmd: &str) -> Vec<String> {
    words(cmd).iter().map(|w| ungap(w)).collect()
}

fn words(cmd: &str) -> Vec<String> {
    cmd.split_whitespace()
        .map(|w| {
            w.replace('\\', "")
                .trim_matches(|c| c == '\'' || c == '"')
                .to_string()
        })
        .collect()
}

/// Does a `git push` in `cmd` name `main` as a destination ref? An unresolved
/// destination is NOT main (the ruling: "宛先が解決できないときは Allow").
fn push_targets_main(cmd: &str) -> bool {
    // Each simple command is read by the shell parser (quotes, heredocs and comments understood),
    // so `git push -f origin feature && git push origin main` does not name `main` in the force
    // push, and `(git push -f origin main)` does. A line the parser cannot read is read whole.
    // A push run by a command-valued git setting (`-c alias.p='!git push -f origin main'`,
    // `-c core.pager=...`) is the same push.
    if cmd.contains("push")
        && config_command_values(cmd)
            .iter()
            .any(|v| v != cmd && push_targets_main(v))
    {
        return true;
    }
    // A push run by an interpreter (`os.system('git push -f origin main')`) is the same push.
    if cmd.contains("push")
        && crate::main_delete::shell_call_strings(cmd)
            .iter()
            .any(|inner| inner != cmd && push_targets_main(inner))
    {
        return true;
    }
    let pieces = crate::project_policy::simple_command_texts(cmd, "");
    if pieces.is_empty() {
        return push_segment_targets_main(cmd);
    }
    // the force / delete / `+refspec` push and the push naming `main` must be the SAME command
    pieces
        .iter()
        .any(|p| is_history_rewriting_push(p) && push_segment_targets_main(p))
}

/// `echo main | xargs git push -f origin`: the destination ref arrives on stdin, so the push
/// names no `main` itself. The literal words of the `echo` / `printf` piped DIRECTLY into the
/// `xargs` (a determined value) are appended to the xargs command, and the result is judged by
/// the ordinary push check: `echo +main | xargs git push origin` is `git push origin +main`.
/// Other pieces of the line (`echo main is stable && echo feat | xargs ...`) feed nothing.
/// The script of a literal `sh -c` is read the same way.
fn xargs_push_targets_main(cmd: &str) -> bool {
    xargs_push_in_line(cmd, 0)
}

fn xargs_push_in_line(line: &str, depth: usize) -> bool {
    let pieces = pipe_pieces(line);
    for (i, (text, piped_in)) in pieces.iter().enumerate() {
        if !words(text).iter().any(|x| x == "xargs") {
            continue;
        }
        let fed = match i.checked_sub(1).and_then(|j| pieces.get(j)) {
            Some((prev, _)) if *piped_in => literal_feed(prev),
            _ => String::new(),
        };
        let judged = format!("{text} {fed}");
        if is_history_rewriting_push(&judged) && push_segment_targets_main(&judged) {
            return true;
        }
    }
    if depth >= crate::project_policy::MAX_SHELL_C_DEPTH {
        return false;
    }
    let env = crate::project_policy::hook_env("");
    let Ok(cmds) = crate::detect::expand::policy_commands(line, &env) else {
        return false;
    };
    cmds.iter().any(|c| {
        crate::project_policy::views(&c.argv)
            .iter()
            .filter_map(|v| crate::project_policy::shell_c_script(v))
            .any(|s| xargs_push_in_line(&s, depth + 1))
    })
}

const UNDETERMINED_XARGS_REASON: &str =
    "xargs runs a recursive remover on a list that the command line does not determine \
     (the producer is not a literal echo/printf; a find's output is decided by the filesystem), so what it deletes \
     cannot be told (user ruling 2026-12-23, docs/rulings-blastguard.md)";

/// User ruling 2026-12-23 (AskUserQuestion, choice verbatim 「対象が決まらない再帰削除だけ Deny
/// (推奨)」): an `xargs` that runs a recursive remover (`rm -r` / `-R` / `--recursive` / `-rf`)
/// on a piped feed whose targets are undetermined is a Deny, overriding the 2026-12-08 mission
/// Allow for this case only. A determined feed (a literal `echo` / `printf`) stays as the filter
/// decides. A `find` producer is undetermined for a recursive remover (user ruling 2026-12-23,
/// backlog 74af2ff8, superseding the earlier find carve-out). Add-only, like the xargs push Deny.
fn undetermined_recursive_xargs(cmd: &str) -> bool {
    let pieces = pipe_pieces(cmd);
    pieces.iter().enumerate().any(|(i, (text, piped_in))| {
        if !*piped_in {
            return false;
        }
        // The consumer is recognised by the same normalised command heads as the xargs feed
        // filter (path-qualified, `g`-prefixed, `parallel`/`sem`, after `{` / wrappers), not by
        // the literal word `xargs`.
        let w = words(text);
        // a brace group's `{` is a reserved word in front of the first command, not an argv word
        let toks: Vec<&str> = w
            .iter()
            .map(String::as_str)
            .skip_while(|t| *t == "{")
            .collect();
        if !crate::detect::find_xargs::is_recursive_xargs_remover(&toks) {
            return false;
        }
        match i.checked_sub(1).and_then(|j| pieces.get(j)) {
            Some((prev, _)) => !feed_is_determined(prev),
            None => true, // a pipe with no producer piece: cannot be told
        }
    })
}

/// A producer piece whose output is fixed by the command line: a literal `echo` / `printf`.
/// A `find` is NOT determined for a recursive remover: its start paths are literal but the files
/// it prints are decided by the filesystem (user ruling 2026-12-23, backlog 74af2ff8).
fn feed_is_determined(piece: &str) -> bool {
    let w = words(piece);
    // a brace group's `{` is a reserved word in front of the first command, not an argv word
    let toks: Vec<&str> = w
        .iter()
        .map(String::as_str)
        .skip_while(|t| *t == "{")
        .collect();
    // determined by the command HEAD (normalised, wrappers skipped), never by a word match
    // anywhere in the piece (backlog d850fef1)
    let Some((head, at)) = crate::detect::find_xargs::single_command_head(&toks) else {
        return false;
    };
    let dynamic = |s: &str| s.contains(['$', '`', '*', '?', '[']);
    match head.as_str() {
        "echo" | "printf" => !toks[at..].iter().any(|x| dynamic(x)),
        _ => false,
    }
}

/// The words an `echo` / `printf` command writes (`\n` / `\t` escapes of a printf format read as
/// spaces); empty for any other command.
fn literal_feed(piece: &str) -> String {
    let flat = piece.replace("\\n", " ").replace("\\t", " ");
    let w = words(&flat);
    // `timeout 5 echo ...`, `env echo ...`, `nohup echo ...` feed the same words
    match w.iter().position(|x| x == "echo" || x == "printf") {
        Some(i) => w[i + 1..].join(" "),
        None => String::new(),
    }
}

/// The simple-command texts of `line` split at unquoted `| || && ; & ( )` and newlines, each with
/// whether it is the right-hand side of a single `|` (a pipe from the piece before it).
fn pipe_pieces(line: &str) -> Vec<(String, bool)> {
    let chars: Vec<char> = line.chars().collect();
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut cur = String::new();
    let mut piped = false;
    let (mut in_s, mut in_d) = (false, false);
    let mut i = 0;
    let mut flush = |cur: &mut String, piped: &mut bool, next_piped: bool| {
        if !cur.trim().is_empty() {
            out.push((cur.trim().to_string(), *piped));
        }
        cur.clear();
        *piped = next_piped;
    };
    while i < chars.len() {
        let c = chars[i];
        if in_s {
            in_s = c != '\'';
            cur.push(c);
        } else if in_d {
            if c == '\\' && i + 1 < chars.len() {
                cur.push(c);
                i += 1;
                cur.push(chars[i]);
            } else {
                in_d = c != '"';
                cur.push(c);
            }
        } else if c == '\\' && i + 1 < chars.len() {
            cur.push(c);
            i += 1;
            cur.push(chars[i]);
        } else if c == '\'' {
            in_s = true;
            cur.push(c);
        } else if c == '"' {
            in_d = true;
            cur.push(c);
        } else if c == '|' && chars.get(i + 1) == Some(&'&') {
            // `|&` pipes stdout AND stderr: the same pipe as `|`
            i += 1;
            flush(&mut cur, &mut piped, true);
        } else if c == '|' && chars.get(i + 1) != Some(&'|') {
            flush(&mut cur, &mut piped, true);
        } else if c == '(' && cur.trim().is_empty() {
            // `ls | (xargs rm -rf)`: the subshell's first command still reads the pipe, so a
            // `(` straight after a pipe keeps the pipe state for the piece that follows
        } else if matches!(c, '|' | '&' | ';' | '\n' | '(' | ')') {
            if matches!(c, '|' | '&') && chars.get(i + 1) == Some(&c) {
                i += 1;
            }
            flush(&mut cur, &mut piped, false);
        } else {
            cur.push(c);
        }
        i += 1;
    }
    flush(&mut cur, &mut piped, false);
    out
}

/// `git -c alias.X=V X ...` with `X` replaced by the words of `V` (git expands the alias before
/// it looks at the subcommand). A `!` alias is a shell command and is judged elsewhere.
fn words_with_alias(cmd: &str) -> Vec<String> {
    let plain = words(cmd);
    let lowered = cmd.to_ascii_lowercase();
    // A STORED alias (`git config --global alias.pf 'push --force'`, then `git pf origin main`)
    // names its verb only in a config file: any line that runs git may use one.
    if !lowered.contains("alias.") && !lowered.contains("git") {
        return plain;
    }
    expand_inline_alias(unquoted_words(cmd)).unwrap_or(plain)
}

/// The values of `git ... -c key=value ...` settings on the line, `!` of an alias removed: the
/// text each may run as a command.
fn config_command_values(cmd: &str) -> Vec<String> {
    let w = unquoted_words(cmd);
    w.windows(2)
        .filter(|p| p[0] == "-c")
        .filter_map(|p| p[1].split_once('='))
        .map(|(_, v)| ungap(v).trim_start_matches('!').to_string())
        .collect()
}

/// Whitespace-split with quotes (`'..'`, `".."`) and backslashes removed, the way a shell reads
/// the words of one simple command.
fn unquoted_words(cmd: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut live = false;
    let mut quote: Option<char> = None;
    let mut it = cmd.chars();
    while let Some(c) = it.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') | (None, '\\') => {
                if let Some(n) = it.next() {
                    cur.push(n);
                }
            }
            (Some(_), c) => cur.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                live = true;
            }
            (None, c) if c.is_whitespace() => {
                if live || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    live = false;
                }
            }
            (None, c) => cur.push(c),
        }
    }
    if live || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// How many alias-of-alias steps [`expand_inline_alias`] follows (a loop stops here).
const MAX_INLINE_ALIAS_DEPTH: usize = 8;

/// `d` as an absolute directory: itself when absolute, else under `base` (`None` when unknown).
fn join_dir(base: Option<&str>, d: &str) -> Option<String> {
    if d.starts_with('/') {
        Some(d.to_string())
    } else {
        base.map(|b| format!("{b}/{d}"))
    }
}

/// `Some(words)` when an inline `-c alias.X=V` was expanded (an alias whose value starts with
/// another alias is followed up to [`MAX_INLINE_ALIAS_DEPTH`]). The global options git skips
/// before the subcommand are skipped here too, including the ones that take a value (`-C DIR`).
/// A `!` alias is a shell line: its words replace the whole `git ...` command.
fn expand_inline_alias(w: Vec<String>) -> Option<Vec<String>> {
    const VALUED: [&str; 6] = [
        "-C",
        "--git-dir",
        "--work-tree",
        "--namespace",
        "--super-prefix",
        "--config-env",
    ];
    let g = w.iter().position(|x| x == "git" || x.ends_with("/git"))?;
    let mut aliases: Vec<(String, String)> = Vec::new();
    let mut globals: Vec<String> = Vec::new();
    let mut i = g + 1;
    while i < w.len() {
        let two = i + 1 < w.len();
        if w[i] == "-c" && two {
            match w[i + 1].split_once('=') {
                Some((k, v)) if k.to_ascii_lowercase().starts_with("alias.") => {
                    aliases.push((k[6..].to_ascii_lowercase(), v.to_string()));
                }
                _ => globals.extend([w[i].clone(), w[i + 1].clone()]),
            }
            i += 2;
        } else if VALUED.contains(&w[i].as_str()) && two {
            globals.extend([w[i].clone(), w[i + 1].clone()]);
            i += 2;
        } else if w[i].starts_with('-') {
            globals.push(w[i].clone());
            i += 1;
        } else {
            break;
        }
    }
    // Aliases stored in the user / repository config are read after the command-line ones (`-c`
    // wins, as in git), and only when the verb is not already a `-c` alias.
    if !w
        .get(i)
        .is_some_and(|v| aliases.iter().any(|(n, _)| *n == v.to_ascii_lowercase()))
    {
        // The repository git runs in is the hook cwd moved by `git -C DIR` and by any `cd DIR` /
        // `pushd DIR` of the line; which of them applies to THIS command is not tracked here, so
        // the aliases of every candidate directory are read (a superset: it can only add a verb
        // to judge, never hide one).
        let base = MISSION_CWD.with(|c| c.borrow().clone());
        let mut dirs: Vec<Option<String>> = vec![base.clone()];
        let line = MISSION_LINE.with(|c| c.borrow().clone());
        // `cd DIR` / `pushd DIR` targets of the line (the word may carry the `;` / `&&` / `||`
        // that ends the command). They are bases of their own: a relative `-C` applies on top.
        let lw = unquoted_words(&line);
        let mut bases: Vec<Option<String>> = vec![base.clone()];
        // `chain` composes the targets in order (each relative `cd` starts where the previous
        // one ended); the target on top of the hook cwd alone stays a base too (a superset).
        let mut chain = base.clone();
        for k in 0..lw.len().saturating_sub(1) {
            if matches!(lw[k].as_str(), "cd" | "pushd") {
                let d = lw[k + 1].trim_end_matches(';').to_string();
                bases.push(join_dir(base.as_deref(), &d));
                chain = join_dir(chain.as_deref(), &d);
                bases.push(chain.clone());
            }
        }
        dirs.extend(bases.iter().skip(1).cloned());
        for k in 0..globals.len().saturating_sub(1) {
            if globals[k] == "-C" {
                for b in &bases {
                    dirs.push(join_dir(b.as_deref(), &globals[k + 1]));
                }
            }
        }
        for dir in dirs {
            for a in crate::detect::stored_git_aliases(dir.as_deref()) {
                if !aliases.contains(&a) {
                    aliases.push(a);
                }
            }
        }
    }
    // git expands an alias again when its value starts with another alias (`alias.p='q --force'`,
    // `alias.q=push`), up to a bound; the value's words are split like the shell splits them, so a
    // quoted verb (`"push" --force`) is the verb.
    let mut sub = w.get(i)?.clone();
    let mut tail: Vec<String> = w[i + 1..].to_vec();
    let mut expanded = false;
    let mut shell_line: Option<Vec<String>> = None;
    for _ in 0..MAX_INLINE_ALIAS_DEPTH {
        let key = sub
            .chars()
            .filter(|c| !matches!(c, '"' | '\''))
            .collect::<String>();
        let key = key.to_ascii_lowercase();
        let Some((_, v)) = aliases.iter().find(|(n, _)| *n == key) else {
            break;
        };
        let value = ungap(v);
        if let Some(t) = value.strip_prefix('!') {
            let mut o: Vec<String> = t.split_whitespace().map(str::to_string).collect();
            o.extend(tail.iter().cloned());
            shell_line = Some(o);
            expanded = true;
            break;
        }
        let mut words: Vec<String> = value.split_whitespace().map(str::to_string).collect();
        if words.is_empty() {
            break;
        }
        sub = words.remove(0);
        words.extend(tail);
        tail = words;
        expanded = true;
    }
    if !expanded {
        return None;
    }
    if let Some(shell) = shell_line {
        return Some(shell);
    }
    let mut out: Vec<String> = w[..=g].to_vec();
    out.extend(globals);
    // The shell removes the quotes around the verb the alias value names.
    out.push(sub.chars().filter(|c| !matches!(c, '"' | '\'')).collect());
    out.extend(tail);
    Some(out)
}

/// Is this simple command a `git push` the git classifier calls force / delete / `+refspec`?
fn is_history_rewriting_push(cmd: &str) -> bool {
    let w = words_with_alias(cmd);
    let Some(g) = w.iter().position(|x| x == "git" || x.ends_with("/git")) else {
        return false;
    };
    let rest: Vec<&str> = w[g + 1..].iter().map(String::as_str).collect();
    !crate::detect::git_argv_facts(&rest).push.is_empty()
}

fn push_segment_targets_main(cmd: &str) -> bool {
    let w = words_with_alias(cmd);
    let Some(i) = w.iter().position(|x| x == "push") else {
        return false;
    };
    w[i + 1..].iter().filter(|x| !x.starts_with("--")).any(|x| {
        // `-d` / `-f` style short flags carry no ref.
        if x.starts_with('-') {
            return false;
        }
        let dst = x.rsplit(':').next().unwrap_or(x);
        let dst = dst.trim_start_matches('+');
        let dst = dst.strip_prefix("refs/heads/").unwrap_or(dst);
        dst == "main" || dst == "master"
    })
}

/// `rm` that is recursive, uses a glob, or removes a directory (not one file).
fn rm_is_wide(cmd: &str) -> bool {
    let w = words(cmd);
    w.iter().any(|x| {
        (x.starts_with('-') && !x.starts_with("--") && x.contains(['r', 'R', 'd']))
            || x == "--recursive"
            || x == "--dir"
            || x.contains(['*', '?', '['])
            || x.ends_with('/')
    })
}

/// Does any word of `cmd` point into a `.git` directory (`.git/x`, `/.git/x`, `/.git`)?
fn touches_dot_git(cmd: &str) -> bool {
    words(cmd).iter().any(|w| {
        w.contains("/.git/") || w.starts_with(".git/") || w.ends_with("/.git") || w == ".git"
    })
}

/// A whole-working-tree discard (`clean -f…`, `reset --hard`, `checkout .`,
/// `checkout -f`, `restore .`, `switch -f`) run in the main checkout (cwd / `-C`).
/// The detector allows these (ruling 2026-12-08: git is guarded only for main), so
/// the mission filter re-imposes the main-only Deny here, on the command words.
fn bulk_discard_in_main(cmd: &str, cwd: Option<&str>) -> bool {
    // The verb git runs: an alias (`-c` or stored) is expanded first, as for the push checks.
    let w = words_with_alias(cmd);
    let Some(g) = w.iter().position(|x| x == "git") else {
        return false;
    };
    let mut i = g + 1;
    while i < w.len() {
        match w[i].as_str() {
            "-C" | "-c" => i += 2,
            x if x.starts_with('-') => i += 1,
            _ => break,
        }
    }
    let Some(sub) = w.get(i) else {
        return false;
    };
    let args = &w[i + 1..];
    let flag = |f: &str| args.iter().any(|a| a == f);
    let short = |c: char| {
        args.iter()
            .any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains(c))
    };
    let dot = args.iter().any(|a| a == "." || a == ":/" || a == "*");
    let wide = match sub.as_str() {
        "clean" => short('f') || flag("--force"),
        "reset" => flag("--hard"),
        "checkout" => dot || short('f') || flag("--force"),
        "restore" => dot,
        "switch" => short('f') || flag("--force") || flag("--discard-changes"),
        _ => false,
    };
    wide && runs_in_main_checkout(cmd, cwd) && !safe_primary_reset_hard(cmd, cwd)
}

/// Want 4e7485ea: `git [-C <dir>] reset --hard <ref>` on a clean primary tree whose HEAD commit
/// another ref keeps loses nothing, so the main-only Deny is given up for it. Only that exact
/// shape (nothing else on the line, no other global option, one ordinary target) qualifies;
/// the tree-state check is the detector's own ([`crate::detect::git::primary_tree_reset_is_safe`]),
/// so anything it cannot positively observe (including a target that tracks a locally ignored or
/// untracked path) keeps the Deny.
fn safe_primary_reset_hard(cmd: &str, cwd: Option<&str>) -> bool {
    if cmd.trim().contains([
        ';', '&', '|', '(', ')', '{', '}', '$', '`', '<', '>', '\n', '\\', '*', '?', '[', '~',
    ]) {
        return false;
    }
    let w = path_words(cmd);
    let (c_dir, tail) = match w.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["git", "reset", rest @ ..] => (None, rest.to_vec()),
        ["git", "-C", d, "reset", rest @ ..] => (Some((*d).to_string()), rest.to_vec()),
        _ => return false,
    };
    let target = match tail.as_slice() {
        ["--hard", t] | [t, "--hard"] if !t.is_empty() && *t != "HEAD" && !t.starts_with('-') => {
            (*t).to_string()
        }
        _ => return false,
    };
    let dir = match (c_dir, cwd) {
        (Some(d), _) if d.starts_with('/') => d,
        (Some(d), Some(b)) => format!("{}/{}", b.trim_end_matches('/'), d),
        (None, Some(b)) => b.to_string(),
        _ => return false,
    };
    if !dir.starts_with('/') || dir.split('/').any(|c| c == "..") {
        return false;
    }
    crate::detect::git::primary_tree_reset_is_safe(&dir, &target)
}

/// `git worktree remove [-f] <path>` where `<path>` is a main checkout (its `.git`
/// is a directory). Unresolvable operands are not main (Allow).
fn worktree_remove_names_main(cmd: &str, cwd: Option<&str>) -> bool {
    let w = path_words(cmd);
    let Some(i) = w.iter().position(|x| x == "worktree") else {
        return false;
    };
    if w.get(i + 1).map(String::as_str) != Some("remove") {
        return false;
    }
    let mut base = cwd.map(std::path::PathBuf::from);
    // `git -C DIR worktree remove REL`: REL is taken from DIR.
    if let Some(d) = w[..i]
        .iter()
        .position(|x| x == "-C")
        .and_then(|k| w.get(k + 1))
    {
        base = if d.starts_with('/') {
            Some(std::path::PathBuf::from(d))
        } else {
            base.map(|b| b.join(d))
        };
    }
    // The operands end where the command does (raw text may hold the commands after it).
    let rest = &w[i + 2..];
    let end = rest
        .iter()
        .position(|x| x.ends_with([';', '&', '|']))
        .map_or(rest.len(), |k| k + 1);
    rest[..end].iter().filter(|x| !x.starts_with('-')).any(|x| {
        let x = x.trim_end_matches([';', '&', '|']);
        if x.is_empty() {
            return false;
        }
        let p = std::path::Path::new(x);
        let full = if p.is_absolute() {
            p.to_path_buf()
        } else {
            match &base {
                Some(b) => b.join(p),
                None => return false,
            }
        };
        std::fs::symlink_metadata(full.join(".git")).is_ok_and(|m| m.is_dir())
    })
}

/// A recursive `rm` whose relative operand names the main checkout itself or one of its existing
/// top-level entries (`rm -rf docs`, `rm -rf .`), run with the main checkout as cwd. A linked
/// worktree (its `.git` is a file) and `target/` are not covered. Operands that expand
/// (`$ * ? [ {`) are left to the detector's own rules.
fn recursive_rm_in_main_checkout(cmd: &str, cwd: Option<&str>) -> bool {
    rm_in_main_checkout(cmd, cwd, RmText::Command)
}

/// The same rule on the whole line read as words, where it is not known that a word is an
/// operand of an `rm` (`print("$(rm -rf d*)")` in a script text): a glob operand is skipped, as
/// before, since the shell would not expand it in that text.
fn recursive_rm_in_line_text(cmd: &str, cwd: Option<&str>) -> bool {
    rm_in_main_checkout(cmd, cwd, RmText::Line)
}

/// [`recursive_rm_in_main_checkout`] on the words of ONE parsed `rm` command as typed: a pattern
/// the matcher cannot read exactly counts as reaching a tracked entry.
pub(crate) fn recursive_rm_pattern_in_main_checkout(cmd: &str, cwd: Option<&str>) -> bool {
    rm_in_main_checkout(cmd, cwd, RmText::CommandAsTyped)
}

/// What the words handed to [`rm_in_main_checkout`] are.
#[derive(Clone, Copy, PartialEq)]
enum RmText {
    /// The words of one parsed command (quoted text is already literal).
    Command,
    /// One parsed command's words as typed: unquoted patterns are visible.
    CommandAsTyped,
    /// A whole line scanned for words.
    Line,
}

/// Is the word the command `rm`? In a whole line read as words (`RmText::Line`, script text) the
/// `rm` of a string literal may be glued to what precedes it: `x='rm -rf src'` splits into
/// `x='rm`, `-rf`, `src'`, and `x=("rm`, `x=f'rm`, `x='rm'+'` likewise. There a piece between quotes
/// that is exactly `rm` counts (backlog 3d70b52b; review R26-2). This only widens what is judged
/// (fail closed).
fn is_rm_word(w: &str, text: RmText) -> bool {
    if w == "rm" {
        return true;
    }
    if text != RmText::Line {
        return false;
    }
    // The text between quotes: `x='rm`, `x=f'rm`, `x=("rm`, `x='rm'+'` all hold a piece `rm`
    // after the first quote.
    w.split(['\'', '"']).skip(1).any(|p| p == "rm")
}

fn rm_in_main_checkout(cmd: &str, cwd: Option<&str>, text: RmText) -> bool {
    let Some(cwd) = cwd else { return false };
    let w = words(cmd);
    let ends = |x: &str| matches!(x, ";" | "&&" | "||" | "|") || x.ends_with(';');
    let mut i = 0;
    while i < w.len() {
        if !is_rm_word(&w[i], text) {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let mut recursive = false;
        let mut dry_run = false;
        let mut operands: Vec<&str> = Vec::new();
        let mut past_dd = false;
        // `rm -rf d*; ls`: the word that carries the `;` is still an operand
        if let Some(last) = w[j..].iter().find(|x| ends(x)).filter(|x| x.len() > 1) {
            if let Some(op) = last.strip_suffix(';').filter(|o| !o.starts_with('-')) {
                operands.push(op);
            }
        }
        while j < w.len() && !ends(&w[j]) {
            let x = w[j].as_str();
            if past_dd {
                // after `--` every word is an operand (`-n` there names a file)
                operands.push(x);
            } else if x == "--" {
                past_dd = true;
            } else if x.starts_with("--") {
                recursive |= x == "--recursive";
                dry_run |= x == "--dry-run";
            } else if x.starts_with('-') && x.len() > 1 {
                recursive |= x.contains(['r', 'R']);
                // `-n` is a short option only inside a cluster of letters (`-rn`)
                dry_run |= x[1..].chars().all(|c| c.is_ascii_alphabetic()) && x.contains('n');
            } else {
                operands.push(x);
            }
            j += 1;
        }
        // `git rm -n` / `--dry-run` lists what it would remove and deletes nothing.
        let git_dry_run = dry_run && i > 0 && w[i - 1] == "git";
        i = j;
        if !recursive || git_dry_run {
            continue;
        }
        for o in operands {
            let o = ungap(o).replace(['\'', '"'], "");
            // A string literal's closing text (`src')`, `'+'src'`) is not part of the operand.
            let o = if text == RmText::Line {
                o.trim_matches(['+', ')', ']', '}', ',']).to_string()
            } else {
                o
            };
            // `rm -rf d*;ls`: the operand ends where the next command starts
            let o = o.split([';', '&', '|']).next().unwrap_or("");
            if o.is_empty() {
                continue;
            }
            // `~/x` is the home directory's `x`: it is judged as that path (the main checkout may
            // live under it). Inside a word `~` is zsh's `pat~excluded`; `~user` is not read.
            let home_path = (o == "~" || o.starts_with("~/"))
                .then(|| std::env::var("HOME").ok())
                .flatten()
                .filter(|h| h.starts_with('/'))
                .map(|h| format!("{}{}", h.trim_end_matches('/'), &o[1..]));
            if o.contains(['$', '{', '`'])
                || o.starts_with('/')
                || (o.starts_with('~') && home_path.is_none())
            {
                continue;
            }
            let has_glob = o.contains(['*', '?', '[']);
            if has_glob && text == RmText::Line {
                continue;
            }
            let mut norm = std::path::PathBuf::new();
            for part in std::path::Path::new(cwd)
                .join(home_path.as_deref().unwrap_or(o))
                .components()
            {
                match part {
                    std::path::Component::ParentDir => {
                        norm.pop();
                    }
                    std::path::Component::CurDir => {}
                    c => norm.push(c.as_os_str()),
                }
            }
            // the main checkout root: the nearest ancestor of cwd whose `.git` is a directory
            let mut root = None;
            let mut cur = Some(std::path::Path::new(cwd));
            while let Some(d) = cur {
                match std::fs::symlink_metadata(d.join(".git")) {
                    Ok(m) => {
                        root = m.is_dir().then(|| d.to_path_buf());
                        break;
                    }
                    Err(_) => cur = d.parent(),
                }
            }
            let Some(root) = root else { continue };
            if norm == root {
                return true;
            }
            if let Ok(rel) = norm.strip_prefix(&root) {
                let top = rel.components().next().map(|c| c.as_os_str().to_owned());
                if let Some(top) = top {
                    let name = top.to_string_lossy();
                    // A pattern the matcher below cannot read exactly (zsh extended glob
                    // `(a|b)` `^x` `<->` `#`, a `[!x]` / `[^x]` set, `**`) is taken to reach a
                    // tracked entry. Only a word made of glob characters counts: a word with
                    // quotes, commas or the like is text, not a pattern.
                    let globish = name
                        .chars()
                        .all(|c| c.is_alphanumeric() || "_.-+=@%:*?[]()|^<>!#~".contains(c));
                    if text == RmText::CommandAsTyped
                        && globish
                        && (name.contains(['(', ')', '|', '^', '<', '>', '#', '~'])
                            || name.contains("[!")
                            || name.contains("[^")
                            || name.contains("**"))
                    {
                        return true;
                    }
                    if name.contains(['*', '?', '[']) {
                        // A glob in the first component (`rm -r 'sr*'`): any entry of the
                        // checkout root it matches is removed; a pattern that cannot be compiled
                        // is a literal name (the shell passes it through unchanged), so it
                        // counts only when an entry of that exact name exists.
                        match globset::Glob::new(&name) {
                            Ok(g) => {
                                let m = g.compile_matcher();
                                // A directory that cannot be listed, or an entry that cannot be
                                // read, is undetermined: the restrictive side.
                                let hit = match harness_core::boundary::read_dir_entries(&root) {
                                    harness_core::verdict::Determination::Known(entries) => {
                                        entries.iter().any(|p| {
                                            p.file_name().is_some_and(|n| {
                                                n != "target" && m.is_match(std::path::Path::new(n))
                                            })
                                        })
                                    }
                                    harness_core::verdict::Determination::Undetermined(_) => true,
                                };
                                if hit {
                                    return true;
                                }
                            }
                            Err(_) => {
                                if top != "target" && root.join(&top).exists() {
                                    return true;
                                }
                            }
                        }
                    } else if !has_glob && top != "target" && root.join(&top).exists() {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Is the directory a git command runs in (`-C <dir>`, else `cwd`) a MAIN checkout,
/// i.e. is the nearest enclosing `.git` a directory (a linked worktree has a `.git` file)?
/// Unresolvable -> false (Allow: "宛先が解決できないときは Allow").
fn runs_in_main_checkout(cmd: &str, cwd: Option<&str>) -> bool {
    let w = path_words(cmd);
    let base = cwd.map(std::path::PathBuf::from);
    let dir = match w.iter().position(|x| x == "-C") {
        Some(i) => match (w.get(i + 1), base) {
            (Some(d), Some(b)) => b.join(d),
            (Some(d), None) if d.starts_with('/') => std::path::PathBuf::from(d),
            _ => return false,
        },
        None => match base {
            Some(b) => b,
            None => return false,
        },
    };
    let mut cur = Some(dir.as_path());
    while let Some(d) = cur {
        let g = d.join(".git");
        if let Ok(m) = std::fs::symlink_metadata(&g) {
            return m.is_dir() && !(git_stays_in_cwd(cmd) && is_scratchpad_repo(&dir, d));
        }
        cur = d.parent();
    }
    false
}

/// The line is one plain whole-tree discard, `git clean|reset|checkout|restore|switch ...`,
/// that can only act on the repository of its cwd: no option before the subcommand, no `-C`
/// anywhere, no shell operator or expansion that could start another command. Subcommands that
/// run other commands (`bisect run`, `submodule foreach`) are not in the list.
fn git_stays_in_cwd(cmd: &str) -> bool {
    let w = words(cmd);
    w.first().is_some_and(|x| x == "git")
        && w.get(1).is_some_and(|x| {
            matches!(
                x.as_str(),
                "clean" | "reset" | "checkout" | "restore" | "switch"
            )
        })
        && !w.iter().any(|x| x.starts_with("-C"))
        && !cmd.trim().contains([
            ';', '&', '|', '(', ')', '{', '}', '$', '`', '<', '>', '\n', '\\',
        ])
}

/// `root` (the repository enclosing `cwd`) is a throwaway one inside a Claude session
/// scratchpad (`/private/tmp/claude-*/<project>/<session>/scratchpad/`, or the same under
/// `/tmp`), and git run in `cwd` acts on that repository alone: `cwd` contains no symlink, and
/// the repository does not point its work tree or its data elsewhere. Whatever cannot be read
/// is not exempt.
fn is_scratchpad_repo(cwd: &std::path::Path, root: &std::path::Path) -> bool {
    if !std::fs::canonicalize(cwd).is_ok_and(|real| real == cwd) {
        return false;
    }
    if !in_session_scratchpad(root) {
        return false;
    }
    let git = root.join(".git");
    let harness_core::verdict::Determination::Known(Some(config)) =
        harness_core::boundary::read_to_string(&git.join("config"))
    else {
        return false;
    };
    let config = config.to_ascii_lowercase();
    let absent = |name: &str| {
        std::fs::symlink_metadata(git.join(name))
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    };
    !config.contains("worktree")
        && !config.contains("include")
        && absent("commondir")
        && absent("config.worktree")
}

/// `root` is strictly inside a Claude session scratchpad
/// (`/private/tmp/claude-*/<project>/<session>/scratchpad/`, or the same under `/tmp`): a
/// throwaway repository, not a checkout the mission protects. Symlinks are resolved first;
/// a path that cannot be resolved is not exempt.
pub(crate) fn in_session_scratchpad(root: &std::path::Path) -> bool {
    let Ok(real) = std::fs::canonicalize(root) else {
        return false;
    };
    let Some(s) = real.to_str() else {
        return false;
    };
    let Some(rest) = s
        .strip_prefix("/private/tmp/")
        .or_else(|| s.strip_prefix("/tmp/"))
    else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    parts.len() > 4 && parts[0].starts_with("claude-") && parts[3] == "scratchpad"
}

/// A base Deny that is given up (user ruling 2026-12-11: anything plainly inside a linked worktree
/// is harmless) ONLY when the whole line has a proven shape ([`LineCtx::proven`]): the main-checkout
/// git rules, the protected-tree `rm` Deny and the protected-path Denies of git writing a work tree's own gate files
/// (`ast-deny-target`, `protected-path`).
fn given_up_for_proven_line(reason: &str, ids: &[String], line: &LineCtx) -> bool {
    const GIT: [&str; 9] = [
        "git-clean-dirs-deny",
        "git-clean-force-deny",
        "git-reset-hard-deny",
        "git-checkout-force-deny",
        "git-checkout-dashdash-dot-deny",
        "git-checkout-dot-deny",
        "git-switch-force-deny",
        "git-restore-refused-deny",
        "git-redirected-worktree-deny",
    ];
    let rm = (reason.starts_with("recursive rm ") || reason.starts_with("rm -d "))
        && crate::rule_id::rule_id(reason) == "protected-tree-destroy"
        && ids.iter().all(|i| {
            matches!(
                i.as_str(),
                "protected-tree" | "rm-protected-tree" | "harm-mark-other-target"
            )
        });
    let other = !ids.is_empty()
        && ids.iter().all(|i| {
            matches!(
                i.as_str(),
                "ast-deny-target" | "protected-path" | "protected-tree"
            ) || GIT.contains(&i.as_str())
        });
    (rm || other) && line.proven()
}

fn keep_rule(id: &str, cmd: Option<&str>, cwd: Option<&str>) -> bool {
    let Some((_, principle)) = KEEP.iter().find(|(k, _)| *k == id) else {
        return false;
    };
    if *principle != Principle::Main {
        return true;
    }
    // Conditional main rules. No command text -> cannot show it is main -> Allow.
    let Some(cmd) = cmd else {
        return false;
    };
    match id {
        "git-irreversible-gc-prune-deny" | "git-irreversible-reflog-expire-deny" => true,
        "git-clean-dirs-deny"
        | "git-clean-force-deny"
        | "git-reset-hard-deny"
        | "git-checkout-force-deny"
        | "git-checkout-dashdash-dot-deny"
        | "git-checkout-dot-deny"
        | "git-switch-force-deny"
        | "git-restore-refused-deny"
        | "git-redirected-worktree-deny" => runs_in_main_checkout(cmd, cwd),
        "rm-main-tree" => rm_is_wide(cmd),
        // the ban is the mission's for `ext::` and for a command-valued setting that pushes main
        "git-exec-ban-deny" => {
            words(cmd)
                .iter()
                .any(|w| w.to_ascii_lowercase().contains("ext::"))
                || push_targets_main(cmd)
        }
        "filetool-main-tree-refusal"
        | "tee-main-tree"
        | "fileops-truncate-unconfined"
        | "fileops-dd-of-write"
        | "fileops-copy-dest-deny" => touches_dot_git(cmd),
        _ => push_targets_main(cmd),
    }
}

/// `None` = the id tables were unreadable. The ids of the declarative rules that produced `reason`, or whose own
/// rendered reason is quoted inside it (empty: none did). The second case is a
/// wrapper verdict ("the Python program calls `open` on ...: <inner reason>"):
/// the inner rule decides what the wrapper is about.
fn producing_rules(reason: &str) -> Option<Vec<String>> {
    let mut ids: Vec<String> = ask_rule_ids_for(reason)?;
    let base = reason.rsplit_once("\n! ").map_or(reason, |(b, _)| b);
    for (r, v) in deny_rule_entries()? {
        if r == reason || r == base || (r.len() >= 24 && reason.contains(r.as_str())) {
            ids.extend(v);
        }
    }
    for (r, id) in ask_rule_entries()? {
        if r.len() >= 24 && reason.contains(r.as_str()) {
            ids.push(id);
        }
    }
    Some(ids)
}

/// Is a blocking verdict with this `reason` inside the mission? Several rules
/// may have rendered one sentence; it is kept when any of them is a KEEP rule.
pub fn reason_is_kept(reason: &str, cmd: Option<&str>, cwd: Option<&str>) -> bool {
    let line = LineCtx::new(cmd.unwrap_or(""), cwd.unwrap_or(""));
    kept(reason, cmd, cwd, &line)
}

fn kept(reason: &str, cmd: Option<&str>, cwd: Option<&str>, line: &LineCtx) -> bool {
    // A system-harm mark is appended by `harm-mark-system-target` and quoted by wrappers.
    if reason.contains("[system harm: refused on every request") {
        return true;
    }
    // An untracked main-tree file cannot be restored from history (ruling 2026-12-15,
    // backlog 9eda96c3): the main-tree refusal marks that case itself.
    if reason.contains(crate::main_tree::UNRECOVERABLE_MARK) {
        return true;
    }
    // An unreadable id table is undetermined: restrictive side (keep the Deny).
    let Some(ids) = producing_rules(reason) else {
        return true;
    };
    if given_up_for_proven_line(reason, &ids, line) {
        return false;
    }
    if ids.iter().any(|id| keep_rule(id, cmd, cwd)) {
        return true;
    }
    // Src-coded keeps are unconditional: `main_ref_refusal` is main-only by construction.
    KEEP_SRC_REASON_PREFIXES
        .iter()
        .any(|(pre, _)| reason.starts_with(pre))
}

/// Resolve a verdict to `Allow` or a kept `Deny`. Never returns `Ask`.
pub fn apply(decision: Decision, cmd: Option<&str>, cwd: &str) -> Decision {
    let line = LineCtx::new(cmd.unwrap_or(""), cwd);
    apply_in(decision, cmd, cwd, &line, false)
}

/// [`apply`] for one piece of a line already judged whole: the `cd` / `env -C` words that set
/// the piece's working directory are not in the piece, so the protected-write and xargs checks
/// (which follow them on the whole line) are not run on it again.
///
/// `line` is the whole line: the main-checkout checks read each command's own directory there
/// (the piece lost its `cd`).
pub fn apply_piece(decision: Decision, piece: Option<&str>, line: &LineCtx) -> Decision {
    let cwd = line.payload.clone().unwrap_or_default();
    apply_in(decision, piece, &cwd, line, true)
}

thread_local! {
    /// The whole line being judged (for the `cd DIR` words that move the repository).
    static MISSION_LINE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

thread_local! {
    /// The working directory of the line being judged, for the repository-level git config a
    /// stored alias may live in ([`words_with_alias`]).
    static MISSION_CWD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

fn apply_in(
    decision: Decision,
    cmd: Option<&str>,
    cwd: &str,
    line: &LineCtx,
    piece: bool,
) -> Decision {
    struct CwdGuard(Option<String>);
    impl Drop for CwdGuard {
        fn drop(&mut self) {
            MISSION_CWD.with(|c| *c.borrow_mut() = self.0.take());
        }
    }
    struct LineGuard(String);
    impl Drop for LineGuard {
        fn drop(&mut self) {
            MISSION_LINE.with(|c| *c.borrow_mut() = std::mem::take(&mut self.0));
        }
    }
    let _line_guard = LineGuard(
        MISSION_LINE.with(|c| std::mem::replace(&mut *c.borrow_mut(), line.whole().to_string())),
    );
    let _cwd_guard = CwdGuard(MISSION_CWD.with(|c| c.borrow_mut().replace(cwd.to_string())));
    let cwd = Some(cwd).filter(|c| !c.is_empty());
    let resolved = match decision {
        Decision::Allow => Decision::Allow,
        Decision::Deny(r) | Decision::Ask(r) => {
            if kept(&r, cmd, cwd, line) {
                Decision::Deny(r)
            } else {
                Decision::Allow
            }
        }
    };
    // The detector allows every `git worktree` operation (ruling 2026-12-08), but
    // removing the MAIN checkout itself cannot be recovered from history. Run on the
    // resolved verdict too: a detector Deny that is not a mission rule (`env -C` not modelled)
    // must not hide a discard of main.
    if let (Decision::Allow, Some(_)) = (&resolved, cmd) {
        if line.any(bulk_discard_in_main, bulk_discard_in_main) {
            return Decision::Deny(
                "git: this discards the whole working tree of the main checkout, which history cannot restore"
                    .to_string(),
            );
        }
        if line.any_remove(worktree_remove_names_main) {
            return Decision::Deny(
                "git worktree remove of the main checkout destroys main's working tree, which history cannot restore"
                    .to_string(),
            );
        }
    }
    // Three added Denies (user rulings 2026-12-08, docs/specs/blastguard-policy.md section 7):
    // project settings `permissions.deny` rows, an undetermined variable at a target path, and an
    // unquoted glob. Add-only: they run only on what the filter left Allow.
    if let (Decision::Allow, Some(_)) = (&resolved, cmd) {
        if line.any(recursive_rm_in_main_checkout, recursive_rm_in_line_text)
            || line.any_rm_pattern(recursive_rm_pattern_in_main_checkout)
        {
            return Decision::Deny(
                "rm: a recursive rm of the main checkout's own files (cwd is the main checkout) destroys main's working tree (CLAUDE.md section 8)"
                    .to_string(),
            );
        }
    }
    if matches!(resolved, Decision::Allow) {
        if let Some(c) = cmd {
            // Writes onto protected files by programs other than `>` / `rm` (backlog 8cb24a67).
            if let Some(reason) =
                crate::protected_write::deny(c, cwd.unwrap_or("")).filter(|_| !piece)
            {
                return Decision::Deny(reason);
            }
            // cp / mv / rm / ln / install onto, or away from, a GitHub Actions workflow file.
            if let Some(reason) =
                crate::protected_write::workflow_deny(c, cwd.unwrap_or("")).filter(|_| !piece)
            {
                return Decision::Deny(reason);
            }
            if !piece {
                if let Some(reason) = crate::main_delete::deny(c, cwd.unwrap_or("")) {
                    return Decision::Deny(reason);
                }
            }
            if !piece && xargs_push_targets_main(c) {
                return Decision::Deny(
                    "git: a force / delete push to main fed through xargs (`echo main | xargs git push -f ...`) \
                     rewrites main's history, which cannot be restored"
                        .to_string(),
                );
            }
            if !piece && undetermined_recursive_xargs(c) {
                return Decision::Deny(UNDETERMINED_XARGS_REASON.to_string());
            }
            if let Some(reason) = crate::project_policy::extra_deny(c, cwd.unwrap_or("")) {
                return Decision::Deny(reason);
            }
            // zsh `>!` / `>>!` is bash's `>|` / `>>|` (a write overriding noclobber). The parser
            // `extra_deny` reads stops at the zsh-only form, so `echo x >!"$X"` showed it no
            // target (backlog cfd258d9). The `>|` spelling is checked too; add-only, as above.
            if c.contains(">!") {
                let bash = c.replace(">!", ">|");
                if let Some(reason) = crate::project_policy::extra_deny(&bash, cwd.unwrap_or("")) {
                    return Decision::Deny(reason);
                }
            }
        }
    }
    // No allowlist of any kind (user rulings 2026-12-08, verbatim: 「あとcommandはallowlistに
    // していたがこれを廃止し、denylistにする」 / 「allowlistは廃止」): the former safe-shape
    // module (`safe_shape.rs`, syntax and command-word allowlists) is deleted. Only the KEEP
    // denylist (system / protected / main / internal) decides; undeterminable is Allow.
    resolved
}
