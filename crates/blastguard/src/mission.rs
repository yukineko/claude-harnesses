//! The mission filter (user ruling 2026-12-08, verbatim): "blastguardのミッションは
//! システムを破壊しない、repoはmainを破壊しないことで、他は許可するし、他のことは
//! しない。" / "判定できる範囲で破壊であるなら止めてもいいが、そうでないなら許可する
//! しユーザの指示で削除するならallowにする" / "PermissionのAskは根絶が目標".
//!
//! The detector pipeline still produces `Deny` / `Ask` for many reasons. Right
//! before the verdict is emitted, [`apply`] resolves every such verdict: it stays
//! `Deny` only when the rule that produced it is in [`KEEP`] (a destruction of the
//! system, of protected gate/config files, or of `main`); everything else --
//! including every `Ask`, an unreadable payload and any analysis limit -- becomes
//! `Allow`. The hook's OWN failure (internal error, unreadable payload, panic,
//! unloadable rules) is a refusal ([`Principle::Internal`]), not a pass.

use crate::model::Decision;
use crate::ruleengine::{ask_rule_entries, ask_rule_id, deny_rule_entries};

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
    ("filetool-git-internal", Principle::Protected),
    ("ast-deny-target", Principle::Protected),
    ("privilege-dotgit-forge", Principle::Protected),
    ("privilege-core-worktree-key", Principle::Protected),
    ("git-hookspath-deny", Principle::Protected),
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

/// Characters that end a simple command or open a redirection.
const SIMPLE_COMMAND_ENDS: [char; 8] = [';', '|', '&', '(', ')', '<', '>', '\n'];

/// Words of a git push command, quote-stripped.
fn words(cmd: &str) -> Vec<String> {
    cmd.split_whitespace()
        .map(|w| w.trim_matches(|c| c == '\'' || c == '"').to_string())
        .collect()
}

/// Does a `git push` in `cmd` name `main` as a destination ref? An unresolved
/// destination is NOT main (the ruling: "宛先が解決できないときは Allow").
fn push_targets_main(cmd: &str) -> bool {
    // Each simple command is read on its own: a shell control or redirection character
    // (`; | & ( ) < >`) ends it, so `(git push --force origin main)` and `git push --force
    // origin main; echo` name `main`, while `git push --force origin feature; echo main` does
    // not.
    cmd.split(SIMPLE_COMMAND_ENDS)
        .any(push_segment_targets_main)
}

/// Does any simple command of `cmd` force-push, `+`-push or delete-push a ref of `main`? The
/// classification is the git classifier's own ([`crate::detect::git_argv_facts`]).
fn forced_push_to_main(cmd: &str) -> bool {
    cmd.split(SIMPLE_COMMAND_ENDS).any(|seg| {
        let w = words(seg);
        let Some(g) = w.iter().position(|x| x == "git") else {
            return false;
        };
        let rest: Vec<&str> = w[g + 1..].iter().map(String::as_str).collect();
        !crate::detect::git_argv_facts(&rest).push.is_empty() && push_segment_targets_main(seg)
    })
}

fn push_segment_targets_main(cmd: &str) -> bool {
    let w = words(cmd);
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
    let w = words(cmd);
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
    wide && runs_in_main_checkout(cmd, cwd)
}

/// `git worktree remove [-f] <path>` where `<path>` is a main checkout (its `.git`
/// is a directory). Unresolvable operands are not main (Allow).
fn worktree_remove_names_main(cmd: &str, cwd: Option<&str>) -> bool {
    let w = words(cmd);
    let Some(i) = w.iter().position(|x| x == "worktree") else {
        return false;
    };
    if w.get(i + 1).map(String::as_str) != Some("remove") {
        return false;
    }
    let base = cwd.map(std::path::PathBuf::from);
    w[i + 2..].iter().filter(|x| !x.starts_with('-')).any(|x| {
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

/// Is the directory a git command runs in (`-C <dir>`, else `cwd`) a MAIN checkout,
/// i.e. is the nearest enclosing `.git` a directory (a linked worktree has a `.git` file)?
/// Unresolvable -> false (Allow: "宛先が解決できないときは Allow").
fn runs_in_main_checkout(cmd: &str, cwd: Option<&str>) -> bool {
    let w = words(cmd);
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
            return m.is_dir();
        }
        cur = d.parent();
    }
    false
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
    let mut ids: Vec<String> = ask_rule_id(reason).into_iter().collect();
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
    // A system-harm mark is appended by `harm-mark-system-target` and quoted by wrappers.
    if reason.contains("[system harm: refused on every request") {
        return true;
    }
    // An unreadable id table is undetermined: restrictive side (keep the Deny).
    let Some(ids) = producing_rules(reason) else {
        return true;
    };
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
    let cwd = Some(cwd).filter(|c| !c.is_empty());
    // The detector allows every `git worktree` operation (ruling 2026-12-08), but
    // removing the MAIN checkout itself cannot be recovered from history.
    if let (Decision::Allow, Some(c)) = (&decision, cmd) {
        if bulk_discard_in_main(c, cwd) {
            return Decision::Deny(
                "git: this discards the whole working tree of the main checkout, which history cannot restore"
                    .to_string(),
            );
        }
        if worktree_remove_names_main(c, cwd) {
            return Decision::Deny(
                "git worktree remove of the main checkout destroys main's working tree, which history cannot restore"
                    .to_string(),
            );
        }
    }
    let resolved = match decision {
        Decision::Allow => Decision::Allow,
        Decision::Deny(r) | Decision::Ask(r) => {
            if reason_is_kept(&r, cmd, cwd) {
                Decision::Deny(r)
            } else {
                Decision::Allow
            }
        }
    };
    // A blocking verdict from ANOTHER rule of the same line (`git reset --hard; git push -f origin
    // main`, `git add .; ...`) wins the accumulator and is not a KEEP rule, so it resolved to
    // Allow above and hid the force-push of main. The push is therefore judged here from the
    // line's own simple commands (spec section 2b: main の破壊), whatever else the line holds.
    if matches!(resolved, Decision::Allow) {
        if let Some(c) = cmd {
            if forced_push_to_main(c) {
                return Decision::Deny(
                    "`git push` with --force/-f/--force-with-lease, a `+refspec` or a ref deletion \
                     on `main` rewrites or destroys shared history (docs/specs/blastguard-policy.md \
                     section 2b: main の破壊)"
                        .to_string(),
                );
            }
        }
    }
    // Three added Denies (user rulings 2026-12-08, docs/specs/blastguard-policy.md section 7):
    // project settings `permissions.deny` rows, an undetermined variable at a target path, and an
    // unquoted glob. Add-only: they run only on what the filter left Allow.
    if matches!(resolved, Decision::Allow) {
        if let Some(c) = cmd {
            if let Some(reason) = crate::project_policy::extra_deny(c, cwd.unwrap_or("")) {
                return Decision::Deny(reason);
            }
        }
    }
    // No allowlist of any kind (user rulings 2026-12-08, verbatim: 「あとcommandはallowlistに
    // していたがこれを廃止し、denylistにする」 / 「allowlistは廃止」): the former safe-shape
    // module (`safe_shape.rs`, syntax and command-word allowlists) is deleted. Only the KEEP
    // denylist (system / protected / main / internal) decides; undeterminable is Allow.
    resolved
}
