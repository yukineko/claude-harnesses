use super::ast::targets::Role;
use super::redirect::single_quoted_cd_dir;
use super::{
    confined_ask, dotgit_link_deny, exclude, glob_literal_prefix, has_glob_meta,
    has_unresolvable_expansion, home_asset_deny, is_assignment, is_short_flag,
    protected_disarm_deny, protected_tree_deny, split_segments_with_separators, Ctx, Decision,
    Determination, Placement, SafeRoots, SegmentSep,
};

pub(super) mod new_layer;
mod operand_words;
mod prefix_inert;
pub(super) use operand_words::has_unquoted_glob;
pub(super) use operand_words::{expand_braces_in_word, BraceWord};
use operand_words::{
    expand_operand_with, place_literal, rm_operand_words, OperandSpelling, Placed, VarLookup,
};

/// The protected-path Deny for an operand of a non-wildcard `rm` that carries
/// QUOTED glob characters (`".claude/*"`): the per-operand protected check in
/// `analyze_rm_placed` skips every glob-bearing token, and the wildcard Deny
/// that backs that skip does not apply to a quoted glob. The quote-removed
/// spelling is judged both as the literal file it names and, restrictively, as
/// the pattern it looks like ([`protected_glob_deny`](super::protected::protected_glob_deny)).
fn quoted_glob_protected_deny(ctx: &Ctx<'_>, rest: &[&str]) -> Option<Decision> {
    for word in rm_operand_words(rest) {
        if !has_glob_meta(&word) {
            continue;
        }
        let OperandSpelling::Paths(paths) = expand_operand_with(&word, ctx.scope.home_real(), None)
        else {
            continue; // unresolvable: `rm_system_harm_deny` makes it an Ask
        };
        for p in &paths {
            if let Some(deny) = protected_disarm_deny(ctx, "rm", p)
                .or_else(|| super::protected::protected_glob_deny("rm", p))
            {
                return Some(deny);
            }
        }
    }
    None
}

/// Whether an `rm` argument list asks for recursion (`-r`/`-R`/`--recursive`).
fn rm_is_recursive(rest: &[&str]) -> bool {
    rest.iter()
        .any(|t| (is_short_flag(t) && (t.contains('r') || t.contains('R'))) || *t == "--recursive")
}

/// The system-harm Deny for an `rm` in `tokens` (one segment, at `seg_idx` of
/// the command line `line`) whose operand is spelled with an expansion the
/// line's own text resolves to a path in a system directory, else `Allow`.
///
/// [`analyze_rm`] resolves an expansion only through the AST evaluator
/// ([`super::ast::targets::resolve`]); an operand neither reads is an Ask
/// (user ruling 2026-11-07, "Ask, deny known paths"). This pass names the
/// known paths among them, so they stay a system-harm Deny:
///
///   * `$NAME` / `${NAME}` with a literal assignment in an EARLIER segment of
///     the same line that reaches this one unconditionally and is not rebound
///     — exactly the believability rules of
///     [`resolve_expanded_command_word`](super::vars::resolve_expanded_command_word)
///     (`X=/etc/passwd; rm $X`, `X=/etc/passwd && rm "$X"`);
///   * `$(…)` / a backtick whose body is `echo` / `printf %s` of literal words
///     (`rm $(echo /etc/passwd)`);
///   * for the `cp` / `mv` / `install` destination and the mutators' files,
///     then the paths the AST evaluator proved the word names (task
///     `migrate-path`).
///
/// Every other expansion is left unresolved here (and so stays an Ask in
/// [`analyze_rm`] unless the AST evaluator resolves it there). For `rm` and the mutators this function only ever adds a
/// Deny; the exception is a `cp` / `mv` / `install` DESTINATION spelled through
/// an expansion (backlog 21b3faad), which `analyze_copy_move` never judged: a
/// resolvable one gets the literal verdict, an unresolvable one is an Ask.
///
/// The non-`rm` system-file mutators (`unlink`, `rmdir`, `mv`, `sed -i`,
/// `perl -i`, `chmod`, `chown`, `chgrp`, `rsync`) get the same resolution for
/// the files they modify: [`super::system_paths::known_mutation_harm`], so
/// `X=/etc/passwd; unlink $X` is the same system-harm Deny as
/// `unlink /etc/passwd`, not the expansion Ask.
///
/// `seg` is the raw segment `tokens` came from: the commands inside its
/// executed substitution bodies get the same resolution against `line`
/// ([`known_path_harm_in_substitutions`], backlog e5a8fcc2). That second pass
/// only ever contributes a Deny; any other verdict is this segment's own.
///
/// A command candidate of `tokens` that starts INSIDE one of `seg`'s
/// substitution bodies (the first command of `x=$(rm -f $L)`, exposed by
/// [`super::split_substitution_opening_assignments`]) runs in that body's
/// subshell, not in this segment: its names are resolved with the same
/// guarded substitution-scope lookup [`known_path_harm_in_substitutions`]
/// uses ([`substitution_scope_lookup`], backlog 6cd305a9). Before, it was
/// resolved straight against `line`, so `L=/etc/hosts; x=$(L=/tmp/x; rm -f
/// $L)` was denied on the outer `L` although the body rebinds it first, while
/// the same rebind before a later statement of the body was not.
///
/// For every candidate, an `rm` operand neither lookup resolves is then read
/// through the AST evaluator ([`super::ast::targets::resolve`]), exactly as
/// the `cp` / `mv` / mutator files already were; that is what keeps
/// `L=/etc/hosts; x=$(L=/tmp/x rm -f $L)` (a prefix assignment does not
/// change its own command's words: `/etc/hosts` is removed) a Deny once the
/// guarded lookup refuses the name.
pub(super) fn known_path_harm(
    tokens: &[&str],
    seg: &str,
    line: &str,
    seg_idx: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    use super::vars::{resolve_expanded_command_word, CommandWordOrigin};
    let vars =
        |name: &str| match resolve_expanded_command_word(line, seg_idx, &format!("${{{name}}}")) {
            CommandWordOrigin::Literal(v) => Some(v),
            _ => None,
        };
    // The body commands are collected through a `cd` too: a `cd` moves the
    // cwd, it binds no variable, so it does not affect the rebind guard.
    let mut body_commands: Vec<String> = Vec::new();
    let body_listed = collect_substitution_commands(seg, 0, &mut body_commands, false);
    let guarded = substitution_scope_lookup(seg, line, seg_idx, &body_commands);
    // A depth-exhausted body list cannot be checked for rebinding: no name of
    // a body candidate is resolved from `line` then (the AST reading and the
    // body's own analysis still apply).
    let refuse = |_: &str| None;
    let body_vars: VarLookup<'_> = if body_listed { &guarded } else { &refuse };
    let spans = substitution_body_spans(seg);
    let in_body = |token: &str| {
        offset_in(seg, token).is_some_and(|at| spans.iter().any(|r| r.start < at && at < r.end))
    };
    let own = known_path_harm_with(tokens, ctx, &vars, body_vars, &in_body);
    if own.is_deny() {
        return own;
    }
    let inner = known_path_harm_in_substitutions(seg, line, seg_idx, ctx);
    if inner.is_deny() {
        return inner;
    }
    own
}

/// Byte offset of `token` within `seg` when `token` is a subslice of it
/// (the whitespace tokens of a segment are), else `None`.
fn offset_in(seg: &str, token: &str) -> Option<usize> {
    let at = (token.as_ptr() as usize).checked_sub(seg.as_ptr() as usize)?;
    (at + token.len() <= seg.len()).then_some(at)
}

/// Byte ranges of `seg` spanned by its outermost CLOSED `$(…)` / backtick
/// substitutions and (outside double quotes) `<(…)` / `>(…)` process
/// substitutions, opener and closer included — the same spans
/// [`super::split_segments`] keeps whole (same quote tracking, same
/// [`super::closed_substitution_end`] / process-substitution scan).
fn substitution_body_spans(seg: &str) -> Vec<std::ops::Range<usize>> {
    use super::segment::{closed_process_substitution_end, quote_escape_pair};
    let indexed: Vec<(usize, char)> = seg.char_indices().collect();
    let chars: Vec<char> = indexed.iter().map(|(_, c)| *c).collect();
    let byte_at = |i: usize| indexed.get(i).map_or(seg.len(), |(b, _)| *b);
    let mut spans = Vec::new();
    let (mut in_s, mut in_d) = (false, false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' && !in_d {
            in_s = !in_s;
        } else if c == '"' && !in_s {
            in_d = !in_d;
        } else if quote_escape_pair(&chars, i, in_s, in_d).is_some() {
            i += 2;
            continue;
        } else if !in_s {
            let end = super::closed_substitution_end(&chars, i)
                .or_else(|| (!in_d).then(|| closed_process_substitution_end(&chars, i))?);
            if let Some(end) = end {
                spans.push(byte_at(i)..byte_at(end + 1));
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    spans
}

/// The name lookup for a command that runs inside one of `seg`'s
/// substitution bodies (`commands`, from [`collect_substitution_commands`]):
/// a name is resolved from `line` (as `seg`, at `seg_idx`, sees it) only when
/// nothing between that assignment and the use can have rebound it — see
/// [`known_path_harm_in_substitutions`] for the conditions. `None` means
/// "unresolved", never a value.
fn substitution_scope_lookup<'a>(
    seg: &'a str,
    line: &'a str,
    seg_idx: usize,
    commands: &'a [String],
) -> impl Fn(&str) -> Option<String> + 'a {
    use super::vars::{
        defines_shell_function, mentions_name_outside_reference, resolve_expanded_command_word,
        segment_may_rebind, CommandWordOrigin,
    };
    // Lazy: scanning `line` for a function definition is O(len(line)), and
    // this lookup is built for every segment of the line. Eager evaluation was
    // O(segments x len) (b37bc26c: a 3000-line python body judged as shell took
    // seconds). The answer is identical; it is only computed when a name is
    // actually looked up.
    let defines_function = std::cell::OnceCell::new();
    move |name: &str| {
        if *defines_function.get_or_init(|| defines_shell_function(line))
            || mentions_name_outside_reference(seg, name)
            || segment_may_rebind(seg, name)
            || commands.iter().any(|c| segment_may_rebind(c, name))
        {
            return None;
        }
        match resolve_expanded_command_word(line, seg_idx, &format!("${{{name}}}")) {
            CommandWordOrigin::Literal(v) => Some(v),
            _ => None,
        }
    }
}

/// [`known_path_harm`] with the variable lookup supplied by the caller, so the
/// same judgement can run on a command that sits INSIDE a command
/// substitution while its `$NAME` operands are resolved against the line that
/// encloses it ([`known_path_harm_in_substitutions`]). A candidate whose
/// command word `in_body` places inside a substitution body is resolved with
/// `body_vars`, every other one with `vars`.
fn known_path_harm_with(
    tokens: &[&str],
    ctx: &Ctx<'_>,
    vars: VarLookup<'_>,
    body_vars: VarLookup<'_>,
    in_body: &dyn Fn(&str) -> bool,
) -> Decision {
    // Then the paths the AST evaluator proved the word names (task
    // `migrate-path`, `super::ast::targets`).
    let ast = |word: &str| super::ast::targets::resolve(word, Role::Argv);
    for idx in super::words::command_candidates(tokens) {
        let vars: VarLookup<'_> = if in_body(tokens[idx]) {
            body_vars
        } else {
            vars
        };
        let resolve =
            |word: &str| match expand_operand_with(word, ctx.scope.home_real(), Some(vars)) {
                OperandSpelling::Paths(p) => Some(p),
                OperandSpelling::Unresolvable(_) => ast(word),
            };
        let cmd = super::words::normalized_command(tokens[idx]);
        let rest = &tokens[idx + 1..];
        if matches!(cmd.as_str(), "cp" | "mv" | "install") {
            // Backlog 21b3faad: the DESTINATION may be spelled through a variable.
            let verdict = super::fileops::analyze_copy_move_expanded(&cmd, rest, ctx, &resolve);
            if !matches!(verdict, Decision::Allow) {
                return verdict;
            }
        }
        if cmd != "rm" {
            let deny = super::system_paths::known_mutation_harm(&cmd, rest, ctx, &resolve);
            if deny.is_deny() {
                return deny;
            }
            continue;
        }
        let words = rm_operand_words(rest);
        if !words.iter().any(|w| has_unresolvable_expansion(w)) {
            continue;
        }
        if let SystemHarm::Deny(deny) =
            rm_system_harm(ctx, &words, rm_is_recursive(rest), Some(vars), Some(&ast))
        {
            return deny;
        }
    }
    Decision::Allow
}

/// The system-harm Deny of [`known_path_harm`] for a command that runs INSIDE
/// a command substitution of segment `seg` (at `seg_idx` of `line`), with its
/// `$NAME` operands resolved against `line` — else `Allow`.
///
/// A `$(…)` / backtick / `<(…)` body runs in a subshell that inherits every
/// shell variable of the enclosing shell, so in
/// `L=/etc/hosts; x=$(echo a; rm -f $L)` the `rm` really removes `/etc/hosts`.
/// The body is otherwise judged on its own (`analyze_shell_payload`), where
/// `L` has no assignment and the operand is an expansion Ask (backlog
/// e5a8fcc2: a main-mode Ask for system harm). This pass reaches every command
/// of every executed body — later statements, `{ …; }` groups and nested
/// substitutions alike, to `MAX_SHELL_DEPTH` levels — and resolves its
/// variables as the ENCLOSING segment sees them.
///
/// It only ever ADDS a Deny: it never returns an Ask and never clears one, so
/// an operand it cannot resolve stays whatever the body's own analysis said.
/// An operand whose name the lookup below refuses is still read through the
/// AST evaluator ([`known_path_harm_with`]), which models the body's own
/// assignments, so `x=$(L=/etc/hosts; rm -f $L)` and `x=$(L=/x rm -f $L)`
/// (inherited `L=/etc/hosts`) are judged on the value bash uses.
/// The lookup is [`substitution_scope_lookup`], shared with the body
/// candidates of [`known_path_harm`]'s own pass.
/// A name is resolved from `line` only when nothing between that assignment
/// and the use can have rebound it, which is established restrictively
/// (refusing means "unresolved", i.e. the existing Ask):
///
///   * `seg` (which contains every body) names the variable nowhere except as
///     a `$NAME` / `${NAME}` reference — so no `NAME=…`, `export NAME=…`,
///     `read NAME`, `for NAME in`, `unset NAME` inside a body, nor in the
///     segment's own assignment prefix (`L=/tmp/x y=$(rm -f $L)`: bash applies
///     `L=/tmp/x` before it expands `y`'s value);
///   * neither `seg` nor any body command is a segment
///     [`super::vars::segment_may_rebind`] distrusts (`eval`, `source`, `.`);
///   * `line` defines no shell function (one called inside a body could assign
///     the name);
///   * and the whole pass is skipped when a body changes directory
///     (`cd`/`pushd`/`popd`), because the body's relative operands would then
///     no longer be relative to the cwd `ctx` describes.
fn known_path_harm_in_substitutions(
    seg: &str,
    line: &str,
    seg_idx: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    let mut commands: Vec<String> = Vec::new();
    if !collect_substitution_commands(seg, 0, &mut commands, true) {
        return Decision::Allow;
    }
    if !commands.iter().any(|c| has_unresolvable_expansion(c))
        || super::vars::defines_shell_function(line)
    {
        return Decision::Allow;
    }
    let vars = substitution_scope_lookup(seg, line, seg_idx, &commands);
    for command in &commands {
        let tokens =
            super::split_substitution_opening_assignments(command.split_whitespace().collect());
        // Every command here already runs in a body, resolved with `vars`.
        let verdict = known_path_harm_with(&tokens, ctx, &vars, &vars, &|_| false);
        if verdict.is_deny() {
            return verdict;
        }
    }
    Decision::Allow
}

/// Every simple command run by the executed substitution bodies of `text`,
/// recursively (nested substitutions included, bounded by `MAX_SHELL_DEPTH`),
/// with compound syntax (`{`, `then`, `do`, …) removed by
/// [`super::compound_views`]. Returns `false` — the caller must not judge —
/// when the depth bound is reached, or (with `stop_at_cd`) when a body
/// changes directory.
fn collect_substitution_commands(
    text: &str,
    depth: usize,
    out: &mut Vec<String>,
    stop_at_cd: bool,
) -> bool {
    let payloads = super::substitution::executed_substitution_payloads(text);
    if payloads.is_empty() {
        return true;
    }
    if depth >= super::MAX_SHELL_DEPTH {
        return false;
    }
    for payload in payloads {
        for view in super::compound_views(&payload) {
            let command = view.command.trim();
            if let Some(first) = command.split_whitespace().next() {
                let head = super::words::normalized_command(first);
                if stop_at_cd && matches!(head.as_str(), "cd" | "pushd" | "popd") {
                    return false;
                }
            }
            if !collect_substitution_commands(command, depth + 1, out, stop_at_cd) {
                return false;
            }
            out.push(command.to_string());
        }
    }
    true
}

pub(super) fn analyze_rm(rest: &[&str], ctx: &Ctx<'_>) -> Decision {
    // Main-tree rule (baa5a2c4, `crate::main_tree`): a flat Deny.
    if let Some(why) = crate::main_tree::rm_refusal(ctx.scope, rest, ctx.raw_base.as_deref()) {
        return Decision::deny(format!("rm: {why}"));
    }
    // Ruling 14 replaced for `rm` (user ruling 2026-11-18): when the new
    // layer's verdict for this `rm` is Known — every target statically
    // resolved and in a Table C Allow class (Scratch / OwnWorktree) — the
    // legacy reading below may not raise it. Anything the new layer does not
    // decide keeps the legacy verdict exactly as before. See `new_layer`.
    if new_layer::known_allow(rest, ctx) {
        return Decision::Allow;
    }
    // An operand spelled through an expansion the AST evaluator resolves
    // (task `migrate-path`): every combination of the paths it names is
    // judged by this function as its literal spelling would be, the most
    // restrictive verdict winning. Anything unresolved keeps the text as is.
    if let Some(variants) = ast_operand_variants(rest) {
        let mut acc = super::VerdictAcc::default();
        for variant in &variants {
            let tokens: Vec<&str> = variant.iter().map(String::as_str).collect();
            if let Some(deny) = acc.record(analyze_rm_literal(&tokens, ctx)) {
                return deny;
            }
        }
        return acc.finish();
    }
    analyze_rm_literal(rest, ctx)
}

/// `rsync --delete` / `--del` / `--delete-*` (SUBSET.md Table B, user ruling
/// 2026-11-18): rsync recursively deletes whatever under the destination the
/// source lacks, so the destination is judged as the operand of `rm -rf`
/// (Table C): Allow when every path it names is Scratch / OwnWorktree
/// ([`new_layer::rsync_dest_allows`]), else exactly the `rm -r -f <dest>`
/// verdict, its reason prefixed with the rsync shape. No delete flag, a
/// remote destination or list mode: Allow here (the other rsync rules stand).
pub(super) fn analyze_rsync_delete(rest: &[&str], ctx: &Ctx<'_>) -> Decision {
    // Both judgments always run; the stronger (Deny > Ask > Allow) wins, so a
    // delete-flag Ask can never mask a protected-destination Deny or the
    // reverse.
    super::git_apply_patch::stronger(
        analyze_rsync_delete_flag(rest, ctx),
        rsync_protected_destination(rest, ctx),
    )
}

/// `verdict` for one destination candidate; when the destination could not
/// be determined (an unknown option may have taken the last operand as its
/// value), a refusal says so.
fn rsync_candidate_verdict(verdict: Decision, dest: &str, determined: bool) -> Decision {
    if determined {
        return verdict;
    }
    let why = |r: String| {
        format!(
            "the `rsync` destination cannot be determined (an option blastguard does not \
know may take an operand as its value), and `{dest}` may be it: {r}"
        )
    };
    match verdict {
        Decision::Allow => Decision::Allow,
        Decision::Ask(r) => Decision::Ask(why(r)),
        Decision::Deny(r) => Decision::Deny(why(r)),
    }
}

/// The destination operand of `rsync` is a write target like `cp`'s: a
/// protected path there (or a directory holding protected paths, landed in
/// as a tree) is refused the way `copy_move_verdict` refuses it. Remote
/// destinations are not local files and are skipped; every candidate of an
/// undetermined destination is judged.
fn rsync_protected_destination(rest: &[&str], ctx: &Ctx<'_>) -> Decision {
    let dests = super::system_paths::rsync_destinations(rest);
    let action = "rsync destination";
    dests.local.iter().fold(Decision::Allow, |acc, dest| {
        let v = super::protected_path_block(ctx, action, dest)
            .or_else(|| super::protected_landing_block(ctx, action, dest))
            .unwrap_or(Decision::Allow);
        super::git_apply_patch::stronger(acc, rsync_candidate_verdict(v, dest, dests.determined))
    })
}

fn analyze_rsync_delete_flag(rest: &[&str], ctx: &Ctx<'_>) -> Decision {
    let Some(dests) = super::system_paths::rsync_delete_destinations(rest) else {
        return Decision::Allow;
    };
    dests.local.iter().fold(Decision::Allow, |acc, dest| {
        super::git_apply_patch::stronger(
            acc,
            rsync_candidate_verdict(rsync_delete_one(dest, ctx), dest, dests.determined),
        )
    })
}

fn rsync_delete_one(dest: &str, ctx: &Ctx<'_>) -> Decision {
    if new_layer::rsync_dest_allows(dest, ctx) {
        return Decision::Allow;
    }
    let why = |r: String| {
        format!(
            "`rsync` with a delete flag removes, recursively, what the source lacks under \
`{dest}`, so it is judged as `rm -rf {dest}`: {r}"
        )
    };
    match analyze_rm(&["-r", "-f", dest], ctx) {
        Decision::Allow => Decision::Allow,
        Decision::Ask(r) => Decision::Ask(why(r)),
        Decision::Deny(r) => Decision::Deny(why(r)),
    }
}

/// At most this many operand combinations are judged by [`analyze_rm`];
/// more keeps the text as written (its old verdict).
const MAX_AST_RM_VARIANTS: usize = 64;

/// `rest` once per combination of the AST-resolved paths of its operands
/// that carry an expansion; `None` when no operand does, when one does not
/// resolve ([`super::ast::targets::resolve`]), or past
/// [`MAX_AST_RM_VARIANTS`].
fn ast_operand_variants(rest: &[&str]) -> Option<Vec<Vec<String>>> {
    let mut variants: Vec<Vec<String>> = vec![Vec::new()];
    let mut any = false;
    for tok in rest {
        let values = if !tok.starts_with('-') && has_unresolvable_expansion(tok) {
            any = true;
            super::ast::targets::resolve(tok, Role::Argv)?
        } else {
            vec![(*tok).to_string()]
        };
        let mut next = Vec::new();
        for v in &variants {
            for value in &values {
                let mut v = v.clone();
                v.push(value.clone());
                next.push(v);
            }
        }
        if next.len() > MAX_AST_RM_VARIANTS {
            return None;
        }
        variants = next;
    }
    any.then_some(variants)
}

fn analyze_rm_literal(rest: &[&str], ctx: &Ctx<'_>) -> Decision {
    let mut unplaced: Option<String> = None;
    let verdict = analyze_rm_placed(rest, ctx, &mut unplaced);
    // A literal operand the system-harm check could not place (see
    // [`SystemHarm::Unplaced`]) is not an Allow by default: when every other
    // rule would have let the rm through, ask instead. Any Deny / Ask from the
    // other rules stands as it is.
    match (verdict, unplaced) {
        (Decision::Allow, Some(why)) => Decision::ask(why),
        (verdict, _) => verdict,
    }
}

fn analyze_rm_placed(rest: &[&str], ctx: &Ctx<'_>, unplaced: &mut Option<String>) -> Decision {
    let recursive = rm_is_recursive(rest);
    // Round 4 (adversarial verifier): `-d`/`--dir` removes an EMPTY directory.
    // It is NOT recursive, so it never triggered the container check below, and
    // `rm -d .claude/hooks` / `rm --dir .git/hooks` / `rm -d .claude` were ALLOW.
    // `-d` only succeeds when the directory is empty, but that is a real state
    // (fresh scaffold, inline-hook repos, a dir emptied by other means), and
    // removing the container takes every protected path it would hold with it.
    // `d` is the only rm short flag spelled with that letter, so a cluster
    // containing it unambiguously means `--dir`.
    let dir_flag = rest
        .iter()
        .any(|t| (is_short_flag(t) && t.contains('d')) || *t == "--dir");
    let operands: Vec<&str> = rest
        .iter()
        .filter(|t| !t.starts_with('-'))
        .copied()
        .collect();
    // A glob character inside quotes is not expanded by the shell: plain
    // `rm "*.tmp"` removes the ONE file named `*.tmp`. That is also the text a
    // loop body `for f in *.tmp; do rm "$f"; done` is judged as once the loop
    // value is substituted back in (`compound::loop_variants`), and there the
    // glob belongs to `for`: each `rm` receives one entry it matched. So a
    // plain (non-`-r`, non-`-d`) rm whose glob characters are all quoted is not
    // a wildcard rm; its quote-removed operands are still checked against the
    // protected trees below (`quoted_glob_protected_deny`).
    let wildcard = operands.iter().any(|o| has_glob_meta(o))
        && (recursive || dir_flag || rm_operand_words(rest).iter().any(|w| has_unquoted_glob(w)));
    if !wildcard {
        if let Some(deny) = quoted_glob_protected_deny(ctx, rest) {
            return deny;
        }
    }

    // PROTECTED PRECEDENCE, ahead of BOTH exits below. This arm was the last
    // place in the crate where `is_config_file` was consulted without
    // `is_protected_path` in front of it — the very precedence 0.2.18
    // established for every write path — and it let deletion through twice
    // over:
    //
    //   * the "below the destructive bar" early return measures how MANY files
    //     vanish and says nothing about WHICH, so a single
    //     `rm .claude/settings.json` (one file, no wildcard) was Allow;
    //   * the config-file exemption then caught the recursive form, because
    //     `.claude/**` sits in ALLOW_GLOBS — so `rm -rf .claude` and even
    //     `rm -rf /Users/yuki/.claude` were Allow while `rm -rf .githooks` was
    //     correctly denied. The difference was never intended; it is just which
    //     tree happens to be on the allowlist.
    //
    // Deleting a gate's config is the most complete disarm there is, so the
    // target is classified BEFORE the blast-radius question is asked at all.
    for operand in &operands {
        // A wildcard operand is judged on the existing paths it EXPANDS to
        // (`protected_disarm_deny` reads the directory listing): its wildcard
        // spelling gets the same Deny as the literal one (5ab1661f). What it
        // cannot place is left to the rules below (`tmp_glob_confined` runs
        // its own protected check on every name it could expand to).
        if let Some(deny) = protected_disarm_deny(ctx, "rm", operand) {
            return deny;
        }
        // The CONTAINER case: `.claude` matches no protected glob but is where
        // the protected files live. Asked for a recursive rm (`-r`) OR a
        // directory rm (`-d`/`--dir`) — both delete the directory itself. A
        // plain non-recursive `rm <dir>` (neither flag) fails outright, so there
        // is nothing to resolve restrictively for it.
        if recursive || dir_flag {
            let action = if recursive { "recursive rm" } else { "rm -d" };
            if let Some(deny) = protected_tree_deny(ctx, action, operand) {
                return deny;
            }
        }
    }

    // SYSTEM-HARM axis (backlog fb338793, user ruling 2026-11-07:
    // 「いかなる理由であれシステムに害になるコマンドはdenyすべし」). Ahead of the
    // "below the destructive bar" exit for ONE file, which measures how many
    // files vanish and not which: `rm /etc/passwd`, `rm -f /bin/ls` and
    // `rm -f /usr/lib/libSystem.B.dylib` were Allow on 0.2.287. Applies to
    // recursive and wildcard operands too, so every `rm` into a system
    // directory carries the system-harm marker whichever later rule would
    // have refused it. See [`rm_system_harm_deny`].
    match rm_system_harm_deny(ctx, &rm_operand_words(rest), recursive) {
        SystemHarm::Deny(deny) => return deny,
        SystemHarm::Unplaced(why) => *unplaced = Some(why),
        SystemHarm::Clear => {}
    }

    // User ruling 2026-11-19 (literal-dir glob): a non-recursive wildcard rm
    // whose every wildcard is placed by its literal parent directory in the
    // project / scratch / own worktree is judged like the named files it
    // expands to — this arm. See [`nonrec_glob_placed`].
    if !recursive && (!wildcard || (!dir_flag && nonrec_glob_placed(ctx, &operands))) {
        // Backlog eba15868: ONE file can still be the whole checkout. A linked
        // worktree's `.git` is a `gitdir:` FILE, so `rm <wt>/.git` succeeds
        // without `-r` and severs the work tree from its repository — while
        // `Write`/`>` onto the same path is already refused as git internals.
        // Only the recursive arm below has a deletion classifier for `.git`
        // directories, so the non-recursive arm answers here.
        if let Some(deny) = operands.iter().find_map(|o| dotgit_link_deny("rm", o)) {
            return deny;
        }
        // Backlog 6067a527: one file can be irreplaceable (`rm ~/.ssh/id_rsa`).
        if let Some(deny) = operands.iter().find_map(|o| home_asset_deny(ctx, "rm", o)) {
            return deny;
        }
        // Single, non-recursive rm of named files — below the destructive bar.
        return Decision::Allow;
    }

    // WORKTREE STORAGE axis (user ruling 2026-09-30, backlog 873651b9: "remove
    // the hook that restricts deleting worktrees"). A recursive rm whose EVERY
    // operand is a literal path resolving strictly inside a worktree storage
    // root (`$HOME/.condukt/worktrees`, `<parent>/.harness-worktrees`) is
    // Allow — no confirmation. Placed AFTER the protected-path precedence above
    // (so `.git/hooks`, `.claude`, … under a worktree storage root still Deny,
    // unless `Ctx::in_worktree_checkout` places them strictly inside a linked
    // worktree checkout — user ruling 2026-10-03) and only for
    // `-r`; the root itself, anything above it, a glob, a symlink out, ANY
    // operand spelled with a `..` component (even one that stays inside — see
    // the `..` rule of `worktree_rm_eligible`), and any operand that cannot be
    // resolved all fall through to the unchanged logic below. The root counts
    // only if it is a real,
    // non-symlinked directory at judge time (`scope`), and the Allow is only
    // available when the WHOLE top-level command is bare `rm`/`cd` segments
    // (`worktree_rm_eligible`), so no other segment can swap the root before
    // this rm runs; if the command contains any `cd`, every rm operand must
    // also be absolute, because a `cd` may fail or run in a subshell (`&`,
    // `|`) and a relative operand would then name a path that was never
    // judged. See `worktree_rm_eligible` and `worktree_confined`.
    if recursive && worktree_confined(ctx, &operands) {
        return Decision::Allow;
    }

    // Destructive shape. Exempt only when every operand is a known, *literal*
    // config file. A wildcard operand (`*.toml`, `*.lock`) must never qualify:
    // it self-matches the config globs and would otherwise re-open the gate for
    // an unbounded wildcard delete.
    if !operands.is_empty()
        && operands
            .iter()
            .all(|o| !has_glob_meta(o) && exclude::is_config_file(o))
    {
        return Decision::Allow;
    }

    // DELETION PRINCIPLE (backlog 3aa215e1, user ruling 2026-09-30): a
    // recursive rm of LITERAL operands is judged by WHAT it destroys — see
    // `crate::deletion` for the class table. Placed after the protected-path
    // precedence, the worktree-storage Allow and the config-file exemption
    // (all unchanged), and before the confined Ask / shape Deny it replaces
    // for the cases it can decide. Only for a command `deletion_rm_eligible`
    // accepts as a whole; anything else, and every operand it cannot decide,
    // keeps the logic below.
    if recursive && !wildcard && ctx.deletion_rm_eligible.literal {
        match crate::deletion::judge_rm(ctx.scope, &operands, ctx.base_for("rm")) {
            crate::deletion::RmJudgement::Allow => return Decision::Allow,
            crate::deletion::RmJudgement::Deny(reason) => return Decision::deny(reason),
            crate::deletion::RmJudgement::FallThrough => {}
        }
    }
    // The same deletion principle for operands spelled with `.`/`..`
    // components (GH #1661): a line `deletion_rm_eligible` refuses ONLY for
    // that spelling ([`deletion_rm_dotted_eligible`]). Every operand is first
    // resolved PHYSICALLY (`SafeRoots::physical_absolute`: a `..` is popped
    // only from a prefix that is an existing real directory and its own real
    // path), then judged by the unchanged class table. One operand that cannot
    // be resolved that way skips this whole step and keeps the logic below.
    if recursive
        && !wildcard
        && !ctx.deletion_rm_eligible.literal
        && ctx.deletion_rm_eligible.dotted
    {
        let base = ctx.base_for("rm");
        // Known only when EVERY operand resolved; the first undetermined one
        // makes the whole list undetermined (and skips this step).
        let mut physical: Determination<Vec<String>> = Determination::known(Vec::new());
        for o in &operands {
            physical = match (physical, ctx.scope.physical_absolute(o, base)) {
                (Determination::Known(mut v), Determination::Known(p)) => {
                    v.push(p);
                    Determination::Known(v)
                }
                (Determination::Undetermined(u), _) | (_, Determination::Undetermined(u)) => {
                    Determination::Undetermined(u)
                }
            };
        }
        if let Determination::Known(physical) = physical {
            let physical: Vec<&str> = physical.iter().map(String::as_str).collect();
            match crate::deletion::judge_rm(ctx.scope, &physical, base) {
                crate::deletion::RmJudgement::Allow => return Decision::Allow,
                crate::deletion::RmJudgement::Deny(reason) => return Decision::deny(reason),
                crate::deletion::RmJudgement::FallThrough => {}
            }
        }
    }

    // /tmp WILDCARD axis (user ruling 2026-11-02, verbatim
    // 「そもそも/tmp以下はrm -frを削除していい。worktreeなどと同じあつかいにして」,
    // backlog 486fb7de / #1531). A wildcard can only expand to entries of
    // its literal parent directory, so when that parent provably is a real
    // directory strictly inside the real fixed `/tmp` root (or the root itself
    // with a literal name head of 4+ characters, ruling 2026-11-05), the
    // blast radius is bounded exactly like a literal operand there. The same
    // holds for a parent strictly inside a linked worktree checkout under a
    // worktree storage root (user ruling 2026-11-07, managed disposable
    // place). Every condition and every refusal is in
    // [`tmp_glob_confined`]; anything it cannot decide keeps the logic below.
    if wildcard && tmp_glob_confined(ctx, &operands) {
        return Decision::Allow;
    }

    // LOCATION axis (see `crate::scope`), placed deliberately:
    //   * AFTER the protected-path precedence at the top of this function, so
    //     deleting a gate config stays a flat Deny wherever it lives;
    //   * AFTER the config-file exemption above, which is an Allow and
    //     therefore outranks the Ask below;
    //   * BEFORE the shape-only Deny, which is exactly the verdict it replaces
    //     — and only for targets that resolved strictly INSIDE a safe root.
    //     `Placement::IsRoot` is not accepted here: `rm -rf <project>` takes
    //     `.git` and every gate config with it.
    let action = if recursive {
        "recursive rm (-r)"
    } else {
        "wildcard rm"
    };
    if let Some(targets) = placeable_targets(&operands) {
        if let Some(root) = ctx.confined_root("rm", &targets) {
            // The deletion principle's system-directory refusal only RAISES,
            // so it applies whether or not the line was eligible for
            // `judge_rm` above (a compound line is not): otherwise
            // `true && rm -rf build` under a cwd in `/private/var` is this
            // Ask while `rm -rf build` is a Deny. See
            // [`crate::deletion::system_dir_refusal`].
            if recursive && !wildcard {
                if let Some(reason) =
                    crate::deletion::system_dir_refusal(ctx.scope, &operands, ctx.base_for("rm"))
                {
                    return Decision::deny(reason);
                }
            }
            return confined_ask(action, &root, &operands);
        }
    }

    if recursive {
        Decision::deny("recursive rm (-r) can delete an entire directory tree")
    } else {
        Decision::deny("rm with a wildcard can delete many files at once")
    }
}

/// `Deny` (system harm, [`Decision::deny_system_harm`]) when an `rm` operand
/// names `/`, or a path at or below a system directory
/// ([`crate::scope::is_inside_system_dir`]: `/bin`, `/etc`, `/usr`,
/// `/System`, `/Library`, …), and the session does not own it (a project
/// checked out under `/opt` is a safe root and escapes, exactly as for
/// `system_path_block`).
///
/// Judged on the operand as written, made absolute against the segment's
/// base, and again with its PARENT directory resolved through symlinks (the
/// final component is what `rm` unlinks, so it is not followed): `rm
/// <proj>/esc/etc/passwd` with `esc -> /` unlinks `/etc/passwd`. A wildcard
/// operand is judged by its literal directory prefix (`/usr/lib/*` cannot
/// expand outside `/usr/lib`; `/*` is `/`).
///
/// Each operand is first read as a shell word ([`operand_words`], backlog
/// 3c750df2): quotes removed, brace lists expanded, `~`/`$HOME` expanded, and
/// a home-relative climb above home also judged rooted at `/`. An operand
/// whose text contains any other expansion (`$X`, `$(…)`, a backtick) is NOT
/// skipped: what it deletes is unknown, so it is [`SystemHarm::Unplaced`]
/// (user ruling 2026-11-07, "Ask, deny known paths": an Ask for the main
/// agent, a Deny for a subagent — fail closed, never Allow). The expansions
/// the line's own text resolves are judged by
/// [`known_path_harm`] instead, so a known system path stays a
/// Deny. A literal operand that is not a filename (a control character, a
/// `{}` placeholder) is [`SystemHarm::Unplaced`] too: every rule below still
/// runs, and an Allow they would give becomes an Ask ([`analyze_rm`]). A
/// relative operand with no known working directory is NOT judged here (kept
/// as before this check existed; see `operand_words::Placed::RelativeWithoutBase`).
pub(super) fn rm_system_harm_deny(
    ctx: &Ctx<'_>,
    operands: &[String],
    recursive: bool,
) -> SystemHarm {
    rm_system_harm(ctx, operands, recursive, None, None)
}

/// A second resolver for an operand [`expand_operand_with`] leaves
/// unresolvable: the paths it names, or `None`.
type PathFallback<'a> = &'a dyn Fn(&str) -> Option<Vec<String>>;

/// [`rm_system_harm_deny`], with `vars` resolving the expansions
/// [`expand_operand_with`] models and, for an operand those leave
/// unresolvable, `fallback` (the AST evaluator's proven paths, see
/// [`known_path_harm_with`]) naming its paths; `None` from it keeps the
/// operand unplaced.
fn rm_system_harm(
    ctx: &Ctx<'_>,
    operands: &[String],
    recursive: bool,
    vars: Option<VarLookup<'_>>,
    fallback: Option<PathFallback<'_>>,
) -> SystemHarm {
    let mut unplaced: Option<String> = None;
    for word in operands {
        let spelled = match expand_operand_with(word, ctx.scope.home_real(), vars) {
            OperandSpelling::Unresolvable(why) => match fallback.and_then(|f| f(word)) {
                Some(p) => OperandSpelling::Paths(p),
                None => OperandSpelling::Unresolvable(why),
            },
            resolved => resolved,
        };
        let paths = match spelled {
            OperandSpelling::Paths(p) => p,
            OperandSpelling::Unresolvable(why) => {
                unplaced = unplaced.or(Some(format!(
                    "this rm operand `{word}` cannot be resolved to a path ({why}), so what it \
deletes is unknown — blastguard cannot tell whether it is an OS file or directory, so it asks \
rather than assume it harmless"
                )));
                continue;
            }
        };
        for p in &paths {
            match rm_path_system_harm_deny(ctx, word, p, recursive) {
                SystemHarm::Deny(deny) => return SystemHarm::Deny(deny),
                SystemHarm::Unplaced(why) => unplaced = unplaced.or(Some(why)),
                SystemHarm::Clear => {}
            }
        }
    }
    unplaced.map_or(SystemHarm::Clear, SystemHarm::Unplaced)
}

/// The system-harm answer for an `rm` operand list.
pub(super) enum SystemHarm {
    /// An operand lands in a system directory.
    Deny(Decision),
    /// No operand lands in a system directory, but one could not be resolved
    /// (an expansion this crate does not resolve) or not placed as an absolute
    /// path (a control character, a `{}` placeholder), so "outside every
    /// system directory" is not established for it.
    /// [`analyze_rm`] turns what would otherwise be an Allow into an Ask with
    /// this reason.
    Unplaced(String),
    /// Every operand was placed, and none is in a system directory.
    Clear,
}

/// One shell-expanded `rm` operand path `op` (spelled `word`) against the
/// system directories; see [`rm_system_harm_deny`].
fn rm_path_system_harm_deny(ctx: &Ctx<'_>, word: &str, op: &str, recursive: bool) -> SystemHarm {
    let spelled: String = if has_glob_meta(op) {
        match glob_literal_prefix(op) {
            Some(p) if p.is_empty() && op.starts_with('/') => "/".to_string(),
            Some(p) if !p.is_empty() => p,
            // A relative glob with no literal directory (`*.o`, `a*/b`)
            // expands inside the working directory.
            _ => ".".to_string(),
        }
    } else {
        op.to_string()
    };
    let lexical = match place_literal(&spelled, ctx.base_for("rm")) {
        Placed::Absolute(l) => l,
        // Kept as before this check existed; see `Placed::RelativeWithoutBase`.
        Placed::RelativeWithoutBase => return SystemHarm::Clear,
        Placed::NotLiteral(why) => {
            return SystemHarm::Unplaced(format!(
                "rm operand `{word}` could not be placed as an absolute path ({why}), so \
blastguard cannot establish that it is outside every system directory"
            ));
        }
    };
    let parent_real = lexical.rsplit_once('/').and_then(|(parent, name)| {
        let parent = if parent.is_empty() { "/" } else { parent };
        ctx.scope.resolve(parent).map(|p| {
            let p = match p.strip_prefix("/System/Volumes/Data/") {
                Some(rest) => format!("/{rest}"),
                None => p,
            };
            if name.is_empty() {
                p
            } else {
                format!("{}/{name}", p.trim_end_matches('/'))
            }
        })
    });
    let is_system = |p: &str| p == "/" || crate::scope::is_inside_system_dir(p);
    let hit = if is_system(&lexical) {
        Some(lexical.clone())
    } else {
        parent_real.filter(|r| is_system(r))
    };
    let Some(hit) = hit else {
        return SystemHarm::Clear;
    };
    if ctx.confined_root("rm", &[lexical.as_str()]).is_some() {
        return SystemHarm::Clear;
    }
    let shown = if hit == lexical {
        format!("`{word}`")
    } else {
        format!("`{word}` (which lands on `{hit}`)")
    };
    // The shape clause keeps the wording `crate::rule_id` already files
    // recursive / wildcard rm under; a single named file gets its own.
    let shape = if recursive {
        "recursive rm (-r) can delete an entire directory tree, and this one"
    } else if has_glob_meta(op) {
        "rm with a wildcard can delete many files at once, and this one"
    } else {
        "this rm"
    };
    SystemHarm::Deny(Decision::deny_system_harm(format!(
        "{shape} deletes from a system directory: {shown} — removing an OS file or \
directory (a binary, a library, `/etc` configuration) can break the machine itself, so \
blastguard refuses it whatever the flags and however few files it names"
    )))
}

impl Ctx<'_> {
    /// True ONLY when `path` is a protected-NAMED path that is the checkout's
    /// own file: spelled ABSOLUTE, no glob/expansion, on a command line that is
    /// a single plain command ([`checkout_exempt_eligible`]), and placed by
    /// [`SafeRoots::classify_worktree_checkout`] as
    /// [`Placement::Inside`] a linked worktree checkout under a worktree
    /// storage root (user ruling 2026-10-03:
    /// 「worktreeの編集や削除を拒むのはむしろ不正なのでなおしてほしい」).
    ///
    /// Every other answer — relative spelling, an ineligible command line,
    /// `IsRoot`, `Outside`, every `Undetermined`, a `exclude::WORKTREE_STILL_PROTECTED_GLOBS`
    /// match (ruling 2026-12-01) — is `false`, i.e. the protected-path rule applies
    /// exactly as before. There is no default that answers `true`.
    /// Relative operands are refused because the base they are judged against
    /// is this analysis' model of the cwd, and a cwd change it does not model
    /// (`env -C`, `git -C`, a `cd` that fails) would place a main-tree file
    /// inside a checkout. An absolute operand's placement depends on no base.
    /// (After a `cd D &&` that [`literal_cd_and_rest`] accepts, a relative
    /// redirect target, and a relative operand of the verbs the cwd walk
    /// rewrites ([`super::verb_targets`]), reach here already re-expressed as the
    /// absolute `D/<operand>`; any other relative operand is still relative
    /// and still refused by the check below.)
    /// The placement (symlinks included) is observed at JUDGE time; that is
    /// why the whole line must be one plain command — see
    /// [`checkout_exempt_eligible`].
    pub(super) fn in_worktree_checkout(&self, path: &str) -> bool {
        if !self.checkout_exempt_eligible
            || !path.starts_with('/')
            || has_glob_meta(path)
            || has_unresolvable_expansion(path)
            || crate::exclude::is_worktree_still_protected(path)
        {
            return false;
        }
        match self.scope.classify_worktree_checkout(path, None) {
            Determination::Known(Placement::Inside { .. }) => true,
            Determination::Known(Placement::IsRoot { .. } | Placement::Outside { .. })
            | Determination::Undetermined(_) => false,
        }
    }

    /// [`Ctx::in_worktree_checkout`] for ONE question only: is the
    /// git-recoverable file a truncating redirect overwrites this session's
    /// tree (the whose-tree check of the redirect arm, #1625)? Never used to
    /// lift the protected-path rule.
    ///
    /// True when [`Ctx::in_worktree_checkout`] is, or — for a chained line
    /// that is not one plain command — when ALL of these hold:
    ///   * the redirect sits in segment `seg_idx` of `line` and nothing that
    ///     runs before it, or with it, can change which file the path names
    ///     ([`write_prefix_cannot_relink`]): the placement observed at judge
    ///     time is then the one the redirect opens;
    ///   * `path` is absolute, with no glob or unresolvable expansion;
    ///   * [`SafeRoots::classify_worktree_checkout`] places it
    ///     [`Placement::Inside`] a linked worktree checkout under a worktree
    ///     storage root, no symlink below the checkout.
    ///
    /// Every other answer, `seg_idx` unknown included, is `false`.
    pub(in crate::detect) fn in_worktree_checkout_for_redirect(
        &self,
        path: &str,
        line: &str,
        seg_idx: Option<usize>,
    ) -> bool {
        if self.in_worktree_checkout(path) {
            return true;
        }
        let Some(idx) = seg_idx else {
            return false;
        };
        if !path.starts_with('/')
            || has_glob_meta(path)
            || has_unresolvable_expansion(path)
            || !write_prefix_cannot_relink(line, idx)
        {
            return false;
        }
        matches!(
            self.scope.classify_worktree_checkout(path, None),
            Determination::Known(Placement::Inside { .. })
        )
    }
}

/// Verbs [`write_prefix_cannot_relink`] admits before the write: none of them
/// creates, renames or removes a directory entry, and `cp` (admitted only
/// with no option word) writes regular files and never creates a symlink.
const PREFIX_INERT_VERBS: &[&str] = &["cp", "echo", "printf", "true", "pwd", "ls", "cat", "test"];

/// True ONLY when no command of `line` that runs before, or concurrently
/// with, segment `idx` (the one holding a truncating redirect) can create,
/// move or remove a directory entry — so the target's placement observed when
/// the hook runs is the file the redirect opens. A refusal is the restrictive
/// direction: the whose-tree refusal then stands exactly as before.
///
/// `line` must start with segments `0..=idx` joined by `&&` alone (no `;`,
/// `||`, `|`, `&` or newline before the write, so each runs only after the
/// previous one succeeded, in the same shell and in order), and segment `idx`
/// must not be followed by `|` or `&` (a later stage would run concurrently).
/// No segment of `0..=idx` contains `` ` ``, `(`, `)`, `{`, `}`, `<`, `\`,
/// `&` or a line break (no substitution, subshell, group, here-doc or fd
/// trick), with ONE exception: segment `idx` itself (the write) may end in a
/// quoted here-document opener (`<<'TAG'`, `<<-'TAG'`, `<<"TAG"`; TAG
/// alphanumeric/`_`), stripped by `prefix_inert::strip_quoted_heredoc_opener`
/// before the check; any other `<` in it, and any `<` in a segment before
/// `idx`, still refuses. Each segment before `idx` is one of:
///   * segment 0 only: `cd D` or S5's `cd 'D'` ([`single_quoted_cd_dir`]), `D`
///     absolute, alphanumerics and `/ . _ - + , @ %` only, no `.`/`..` part;
///   * only `NAME=value` words, no quote, `$`, glob, and no `NAME` that can
///     change how a later command runs ([`shell_behaviour_variable`]: `PATH`,
///     `IFS`, `LD_*`, any name already in the environment, …);
///   * `mkdir` with only the `-p` option, plain operands (no `$`, glob, quote);
///   * a [`PREFIX_INERT_VERBS`] command with no quote and no `>`. For `cp`,
///     every `$NAME` must name a value assigned by an earlier prefix segment
///     and, after substituting it, no word may start with `-` or carry a glob.
pub(super) fn write_prefix_cannot_relink(line: &str, idx: usize) -> bool {
    let segs = split_segments_with_separators(line);
    let Some(write) = segs.get(idx) else {
        return false;
    };
    if matches!(write.sep_after, SegmentSep::Pipe | SegmentSep::Background) {
        return false;
    }
    let joined: Vec<&str> = segs[..=idx].iter().map(|s| s.text.as_str()).collect();
    if !line.starts_with(&joined.join("&&")) {
        return false;
    }
    let mut assigned: Vec<(String, String)> = Vec::new();
    for (k, seg) in segs[..=idx].iter().enumerate() {
        let text = seg.text.as_str();
        // The write segment may end in a quoted here-document opener.
        let checked = if k == idx {
            prefix_inert::strip_quoted_heredoc_opener(text)
        } else {
            text
        };
        if checked.contains(['`', '(', ')', '{', '}', '<', '\\', '&', '\n', '\r']) {
            return false;
        }
        if k == idx {
            break;
        }
        // Segment 0 may be S5's `cd 'D'` (backlog 94b93e95); `D` is still held
        // to `dir_ok`, so the quotes change nothing. See `single_quoted_cd_dir`.
        let unquoted_cd = (k == 0).then(|| single_quoted_cd_dir(text)).flatten();
        if unquoted_cd.is_none() && text.contains(['\'', '"', '>']) {
            return false;
        }
        let words: Vec<&str> = match &unquoted_cd {
            Some(dir) => vec!["cd", dir.as_str()],
            None => text.split_whitespace().collect(),
        };
        let Some(&head) = words.first() else {
            return false;
        };
        let dir_ok = |d: &str| {
            d.starts_with('/')
                && d.chars().all(|c| {
                    c.is_alphanumeric()
                        || matches!(c, '/' | '.' | '_' | '-' | '+' | ',' | '@' | '%')
                })
                && !d.split('/').any(|c| c == "." || c == "..")
        };
        if head == "cd" {
            if k != 0 || words.len() != 2 || !dir_ok(words[1]) {
                return false;
            }
        } else if words.iter().all(|w| is_assignment(w)) {
            for w in &words {
                let (name, value) = w.split_once('=').unwrap_or((w, ""));
                if shell_behaviour_variable(name) || value.contains('$') || has_glob_meta(value) {
                    return false;
                }
                assigned.retain(|(n, _)| n != name);
                assigned.push((name.to_string(), value.to_string()));
            }
        } else if head == "mkdir" {
            if !prefix_inert::mkdir_is_inert(&words[1..]) {
                return false;
            }
        } else if !PREFIX_INERT_VERBS.contains(&head) {
            return false;
        } else if head == "cp" {
            for w in &words[1..] {
                let Some(w) = substitute_prefix_vars(w, &assigned) else {
                    return false;
                };
                if w.starts_with('-') || has_glob_meta(&w) {
                    return false;
                }
            }
        }
    }
    true
}

/// True when assigning `name` in the prefix may change what a later prefix
/// command runs or how the shell splits and resolves it: a shell special
/// variable (`PATH` picks the `cp` binary, `IFS` splits words, `CDPATH`,
/// `BASH_ENV`, `ENV`, `GLOBIGNORE`, `SHELLOPTS`, `BASHOPTS`, `HOME`,
/// `POSIXLY_CORRECT`), a loader variable (`LD_*`, `DYLD_*`), or any name the
/// hook's own environment already holds — assigning an exported name changes
/// the environment of every later child. Only a fresh, unexported name such
/// as `S=<dir>` is a plain shell variable that affects nothing but `$S`.
fn shell_behaviour_variable(name: &str) -> bool {
    const SPECIAL: &[&str] = &[
        "PATH",
        "IFS",
        "CDPATH",
        "BASH_ENV",
        "ENV",
        "GLOBIGNORE",
        "SHELLOPTS",
        "BASHOPTS",
        "HOME",
        "POSIXLY_CORRECT",
    ];
    SPECIAL.contains(&name)
        || name.starts_with("LD_")
        || name.starts_with("DYLD_")
        || name.starts_with("BASH")
        || std::env::var_os(name).is_some()
}

/// `word` with every `$NAME` replaced by its value from `assigned`, or `None`
/// when a `$` is not followed by a name assigned there.
fn substitute_prefix_vars(word: &str, assigned: &[(String, String)]) -> Option<String> {
    let mut out = String::new();
    let mut rest = word;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let len = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        let (_, value) = assigned.iter().find(|(n, _)| n == &after[..len])?;
        out.push_str(value);
        rest = &after[len..];
    }
    out.push_str(rest);
    Some(out)
}

/// Whole-command precondition for [`Ctx::in_worktree_checkout`]: may a
/// protected-NAMED path inside a linked worktree checkout lose the
/// protected-path rule on this command line at all?
///
/// The checkout placement (no symlink below the checkout, the checkout's own
/// `.git` file) is observed when the hook runs. A command line that can MUTATE
/// the tree before its own later write runs defeats that observation:
/// `mv <wt>/.githooks <wt>/old && ln -s <main>/.githooks <wt>/.githooks &&
/// echo x > <wt>/.githooks/pre-push` judges a real directory and writes into
/// the main tree's gates. So the exemption is available only to a line that is
/// ONE plain command:
///
///   * the empty line (the Write / Edit / MultiEdit / NotebookEdit tools,
///     which perform exactly one write);
///   * otherwise no `;`, `&`, `|`, `(`, `)`, `{`, `}`, `<`, `$`, backtick,
///     backslash or line break anywhere (no second command, subshell, process
///     or command substitution, expansion, here-doc, or escaped separator);
///   * and the first word is one of [`CHECKOUT_EXEMPT_VERBS`] — verbs that
///     neither create symlinks nor run other programs (no `ln`, `find -exec`,
///     `xargs`, shells, `env`, `git`, `sudo`, assignments).
///
/// Over-matching only withholds the exemption, which is the restrictive
/// direction: the protected-path rule then applies exactly as before.
///
/// [`Ctx::new`] ALSO evaluates this on `REST` alone for a line `cd D && REST`
/// accepted by [`literal_cd_and_rest`]: a `cd` neither creates, links nor moves
/// anything, and `&&` guarantees `REST` runs only in `D`, so `REST` is still
/// the one plain command that mutates the tree. Its relative targets have been
/// placed at `D/<target>` by then, so [`Ctx::in_worktree_checkout`] still sees
/// only absolute paths.
pub(super) fn checkout_exempt_eligible(command: &str) -> bool {
    if command.trim().is_empty() {
        return true;
    }
    if command.chars().any(|c| {
        matches!(
            c,
            ';' | '&' | '|' | '(' | ')' | '{' | '}' | '<' | '$' | '`' | '\\' | '\n' | '\r'
        )
    }) {
        return false;
    }
    command
        .split_whitespace()
        .next()
        .is_some_and(|w| CHECKOUT_EXEMPT_VERBS.contains(&w))
}

/// First words [`checkout_exempt_eligible`] accepts: each performs its own
/// writes/deletes on its named operands and nothing else.
const CHECKOUT_EXEMPT_VERBS: &[&str] = &[
    "rm", "rmdir", "unlink", "chmod", "chown", "chgrp", "sed", "gsed", "tee", "cp", "mv",
    "install", "echo", "printf", "cat", "sort", "uniq", "touch", "truncate",
];

/// The command `REST` of a line `cd D && REST` whose `cd` provably ties `REST`
/// to the directory `D`, or `None`.
///
/// `cd D && CMD` used to be judged stricter than `CMD` with its relative
/// operands written as `D/<operand>`: the three whole-command eligibility
/// predicates ([`worktree_rm_eligible`], [`deletion_rm_eligible`],
/// [`checkout_exempt_eligible`]) refuse a relative operand whenever ANY `cd` is
/// on the line, because with `;`, `||`, `|` or `&` a `cd` may fail or run in a
/// different shell while the later command still runs in the ORIGINAL cwd (see
/// the cd rule of [`worktree_rm_eligible`]). With `&&` alone neither can
/// happen: a failed `cd` aborts the rest, and nothing runs in another shell.
/// For exactly that shape [`Ctx::new`] also evaluates the three predicates on
/// `REST` alone — `REST`'s relative operands have already been re-expressed as
/// `D/<operand>` by the cwd walk ([`advance_cwd_and_rewrite`],
/// [`place_redirect_target`]) by the time any per-operand rule judges them, so
/// the verdict is the one the absolute spelling gets. Each predicate still has
/// to accept `REST` on its own terms; this only removes the `cd` from the text
/// they read.
///
/// `Some(REST)` only when ALL of these hold; anything else is `None` and every
/// predicate reads the whole line exactly as before:
///   * the line starts with exactly `cd `, then one word `D`, then `&&`, then a
///     non-empty `REST` (no leading spaces, no `cd` option, no `cd -`, no
///     second `cd` operand);
///   * `D` is absolute (starts with `/`) and every character is a Unicode
///     alphanumeric or one of `/ . _ - + , @ %` — no quote, `$`, backtick,
///     glob, `~`, brace, escape or separator — and no component of `D` is
///     exactly `.` or `..` (the cwd walk collapses those lexically, the kernel
///     physically);
///   * `D` resolves, through the injected resolver, to an existing real
///     directory ([`SafeRoots::resolves_to_existing_dir`]; no resolver = `None`);
///   * `REST` contains no `;`, `|`, newline, carriage return or `..`, and every
///     `&` in it is part of an `&&` (so `2>&1`, `&>` and a trailing `&` also
///     answer `None`). Every command of `REST` therefore runs only after the
///     `cd` succeeded, in the same shell, in `D`.
///
/// Over-matching here would be a weakening, so every rule is a refusal: an
/// unusual-but-harmless spelling simply keeps its old (stricter) verdict.
pub(super) fn literal_cd_and_rest<'c>(scope: &SafeRoots, command: &'c str) -> Option<&'c str> {
    let after_cd = command.strip_prefix("cd ")?;
    let (dir, after_dir) = after_cd.split_once(' ')?;
    let rest = after_dir.trim_start_matches(' ').strip_prefix("&&")?;
    let rest = rest.trim_start_matches(' ');
    let dir_char_ok =
        |c: char| c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+' | ',' | '@' | '%');
    if !dir.starts_with('/')
        || !dir.chars().all(dir_char_ok)
        || dir.split('/').any(|c| c == "." || c == "..")
    {
        return None;
    }
    if rest.trim().is_empty()
        || rest.contains([';', '|', '\n', '\r'])
        || rest.contains("..")
        || rest.replace("&&", "").contains('&')
    {
        return None;
    }
    if !scope.resolves_to_existing_dir(dir) {
        return None;
    }
    Some(rest)
}

/// Whole-command precondition for the worktree-storage `Allow` (backlog
/// 873651b9, second pass).
///
/// The storage roots are checked at JUDGE time (`scope`: real directory, no
/// symlinked component). Another segment of the SAME command runs before the
/// `rm` and could create, move, link or replace the root or an ancestor
/// (`ln -s ~/Documents R && rm -rf R/p`, `mv R away && ln -s X R && rm -rf R/x`,
/// `mkdir`, `cp`, a redirection, a nested `bash -c`, a function or alias
/// definition, …). Enumerating the verbs that can do that is a denylist, so
/// this is an ALLOWLIST instead, and it is deliberately blunt:
///
///   * every character of the command is a plain word character — Unicode
///     alphanumerics, space, and `/ . _ - + , = : @ %` — or one of the segment
///     separators `;`, `&`, `|`. No quotes, `$`, backticks, parentheses,
///     braces, redirections (`<`, `>`), globs, `~`, `#`, `!`, backslash,
///     newline, tab or any other control character;
///   * splitting on `;`, `&` and `|` (exact, because no quoting is possible),
///     every segment is empty or its FIRST whitespace-separated word is
///     exactly `rm` or `cd`;
///   * THE cd RULE: if ANY segment is a `cd`, every word of every `rm` segment
///     after `rm` is an option word (leading run only, see
///     [`rm_words_are_flags_then_absolute`]) or an ABSOLUTE path (starts with
///     `/`). A relative `rm` operand is eligible only in a command with no
///     `cd` at all, where it is judged against the payload cwd — which is the
///     runtime cwd. ONE exception lives in [`Ctx::new`], not here: for a line
///     `cd D && REST` that [`literal_cd_and_rest`] accepts (literal, existing,
///     absolute `D` with no `.`/`..`, tied to `REST` by `&&` only), this
///     function is ALSO evaluated on `REST` alone, so `REST`'s relative `rm`
///     operands — already rewritten to `D/<operand>` by the cwd walk — are
///     eligible exactly as their absolute spelling is;
///   * THE `..` RULE: no word of any `rm` segment after `rm` (option or
///     operand) has a component that is exactly `..` ([`has_dotdot_component`]:
///     `..`, `../x`, `a/../b`, `a/..`, `--opt=../x`). `cd` words are not
///     checked: with a `cd` present every `rm` operand is absolute, so the cwd
///     does not reach them.
///
/// Why the `..` rule exists (verifier finding on 8de9b04b): `scope` collapses
/// `..` LEXICALLY and only then asks the resolver for the real path, while the
/// kernel resolves `..` against the REAL parent — i.e. after following any
/// symlink before it. With `lnk` a symlink inside a worktree pointing outside,
/// `rm -rf <root>/w/lnk/../v2` was judged as `<root>/w/v2` (Allow) and deletes
/// `<outside>/v2`; likewise relative `lnk/../x`, nested `sub/lnk2/../x`, and a
/// trailing `<root>/w/x/..` with `x` a symlink out. Rather than model `..`
/// physically, any `..` in the raw spelling withholds the Allow — including
/// spellings that would in fact stay inside. The operand is then judged by the
/// pre-existing logic, which still collapses `..` lexically (see `scope`'s
/// module doc); it can at most reach an interactive Ask there, never an Allow.
///
/// Why the cd rule exists (verifier finding on 4af6b960): the cwd walk in
/// [`detect_bash`] assumes every `cd` SUCCEEDS and APPLIES to the next
/// segment, and rewrites the next `rm`'s relative operands against it (so by
/// the time [`worktree_confined`] runs, the operand is already absolute and the
/// relative spelling is gone — which is why this rule lives here, on the raw
/// command, and not there). At runtime neither assumption is guaranteed:
/// `cd <root>/s & rm -rf src` runs the `cd` in a background subshell,
/// `cd <root>/missing; rm -rf src` and `cd <root>/missing || rm -rf src`
/// run `rm` after a FAILED `cd`, and `cd X | rm -rf src` runs each side in its
/// own subshell. In every one of them `rm` deletes `<original cwd>/src`, which
/// was never judged. An absolute operand names the same path whatever the cwd
/// is, so it is immune to all four separators and to a failing `cd`. This
/// function does not try to tell `&&` apart from the others: blunt and closed
/// wins. The `&&`-only literal-directory shape is recognised separately and
/// strictly by [`literal_cd_and_rest`] (see the exception under THE cd RULE).
///
/// What this function actually guarantees, and nothing more: neither `rm` nor
/// `cd` can create, link or move a path, so no segment of an eligible command
/// can turn the judged root into something else before the `rm` runs, no
/// `cd` in it can move a relative `rm` operand away from where it was judged,
/// and no `rm` operand in it is spelled with a `..` whose lexical collapse
/// could disagree with the kernel's. It does NOT make `rm` safe by itself: every `rm` segment is still judged
/// per operand (the root itself stays a Deny, a symlink out is placed Outside
/// by operand canonicalisation). Anything else — `/bin/rm`, `command rm`,
/// `FOO=1 rm`, `rm -rf x 2>/dev/null`, `sudo rm` — is simply not eligible and
/// keeps the verdict it had before the worktree rule existed. There is no
/// branch that answers `true` for a command it did not fully read.
///
/// NOT covered: a DIFFERENT tool call (an earlier background job, a
/// concurrent session) that creates, moves or links something between this
/// judgement and the `rm` (cross-call TOCTOU); and anything an EARLIER tool
/// call already moved into a root (`mv ~/Documents <root>/x` in a previous
/// command, then `rm -rf <root>/x` here — `x` is now a real directory inside
/// the root, so it is Allow; a SYMLINK `<root>/x -> ~/Documents` is not,
/// because operand canonicalisation places it Outside).
pub(super) fn worktree_rm_eligible(command: &str) -> bool {
    let plain = |c: char| {
        c.is_alphanumeric()
            || matches!(
                c,
                ' ' | '/' | '.' | '_' | '-' | '+' | ',' | '=' | ':' | '@' | '%'
            )
    };
    if !command
        .chars()
        .all(|c| plain(c) || matches!(c, ';' | '&' | '|'))
    {
        return false;
    }
    let segments: Vec<Vec<&str>> = command
        .split([';', '&', '|'])
        .map(|seg| seg.split(' ').filter(|w| !w.is_empty()).collect())
        .collect();
    if !segments
        .iter()
        .all(|words| matches!(words.first().copied(), None | Some("rm" | "cd")))
    {
        return false;
    }
    // THE `..` RULE: no word of any `rm` segment may contain a `..` path
    // component. Checked here, on the raw spelling, because the cwd walk
    // rewrites operands and `scope` collapses `..` lexically BEFORE resolving
    // symlinks, so `<root>/w/lnk/../x` (lnk a symlink out) would be judged as
    // `<root>/w/x` while the kernel deletes `<lnk target's parent>/x`.
    if segments
        .iter()
        .filter(|w| w.first().copied() == Some("rm"))
        .any(|w| w[1..].iter().any(|word| has_dotdot_component(word)))
    {
        return false;
    }
    let has_cd = segments.iter().any(|w| w.first().copied() == Some("cd"));
    if !has_cd {
        return true;
    }
    segments
        .iter()
        .filter(|w| w.first().copied() == Some("rm"))
        .all(|w| rm_words_are_flags_then_absolute(&w[1..]))
}

/// Whole-command precondition for every deletion-principle verdict of
/// [`crate::deletion`] (backlog 3aa215e1): [`worktree_rm_eligible`] — bare
/// `rm`/`cd` segments of plain word characters, no `..` in any `rm` word, and
/// only absolute `rm` operands when a `cd` is present — AND, for every `rm`
/// segment:
///
///   * no word after `rm` has a component that is exactly `.` or `..`
///     (split on `/` and `=`): this predicate feeds `judge_rm` the operands
///     as spelled, and `scope` collapses such components lexically. A line
///     refused ONLY for that reason (an operand, not an option word, spelled
///     `./x`, `../x`, `a/./b`, …) is [`deletion_rm_dotted_eligible`] instead,
///     and the rm arm resolves those operands physically before judging them;
///   * the words after `rm` are a run of option words followed only by
///     operands: no lone `-` (an operand named `-` that the arm's `-`-prefix
///     filter would drop), no `--`, and no option-looking word after the
///     first operand (BSD `rm` treats it as a FILE, which the arm's operand
///     list would never see).
///
/// Anything else is `false`, and the rm arm keeps its pre-existing verdict.
///
/// Like [`worktree_rm_eligible`], [`Ctx::new`] ALSO evaluates this on `REST`
/// alone for a line `cd D && REST` accepted by [`literal_cd_and_rest`], so a
/// relative `rm` operand there (already rewritten to `D/<operand>`) is eligible
/// exactly as its absolute spelling is.
pub(super) fn deletion_rm_eligible(command: &str) -> bool {
    if !worktree_rm_eligible(command) {
        return false;
    }
    command
        .split([';', '&', '|'])
        .map(|seg| {
            seg.split(' ')
                .filter(|w| !w.is_empty())
                .collect::<Vec<&str>>()
        })
        .filter(|w| w.first().copied() == Some("rm"))
        .all(|w| rm_words_are_plain_options_then_operands(&w[1..]))
}

/// Whole-command precondition for the deletion-principle verdicts on
/// operands spelled with `.`/`..` components (GH #1661): EXACTLY
/// [`deletion_rm_eligible`] once every `.`/`..` component of every `rm`
/// OPERAND word is stood in for by a plain name. Only `/`-separated
/// components of operand words are masked: an option word (`--opt=../x`,
/// any word starting with `-`) and a `.`/`..` after an `=` keep their
/// refusal, and every other rule — bare `rm`/`cd` segments of plain word
/// characters, only absolute `rm` operands when a `cd` is present (so a
/// relative `..` is always judged against the payload cwd, never against a
/// lexically joined `cd` target), options before operands, no `-`/`--` —
/// applies unchanged. Through [`Ctx::new`] it is also read on the `REST` of a
/// [`literal_cd_and_rest`] line, which contains no `..` at all.
///
/// Accepting the line grants nothing by itself: [`analyze_rm`] resolves each
/// operand physically (`SafeRoots::physical_absolute`) and an operand it
/// cannot resolve keeps the pre-existing verdict.
pub(super) fn deletion_rm_dotted_eligible(command: &str) -> bool {
    let masked: String = command
        .split_inclusive([';', '&', '|'])
        .map(mask_rm_operand_dot_components)
        .collect();
    deletion_rm_eligible(&masked)
}

/// One segment (with its trailing separator, if any) of
/// [`deletion_rm_dotted_eligible`]: when its first word is `rm`, every later
/// word not starting with `-` has each `/`-separated `.`/`..` component
/// replaced by `x`. Spacing and the separator are kept, so the masked line
/// splits into the same segments and words.
fn mask_rm_operand_dot_components(seg: &str) -> String {
    let (body, sep) = match seg.char_indices().last() {
        Some((i, ';' | '&' | '|')) => (&seg[..i], &seg[i..]),
        _ => (seg, ""),
    };
    if body.split(' ').find(|w| !w.is_empty()) != Some("rm") {
        return seg.to_string();
    }
    let mut seen_verb = false;
    let words: Vec<String> = body
        .split(' ')
        .map(|w| {
            if w.is_empty() {
                return String::new();
            }
            if !seen_verb {
                seen_verb = true;
                return w.to_string();
            }
            if w.starts_with('-') {
                return w.to_string();
            }
            w.split('/')
                .map(|c| if c == "." || c == ".." { "x" } else { c })
                .collect::<Vec<&str>>()
                .join("/")
        })
        .collect();
    format!("{}{sep}", words.join(" "))
}

/// See [`deletion_rm_eligible`]: options first, then operands; no `-`, no
/// `--`, no `.`/`..` component anywhere.
fn rm_words_are_plain_options_then_operands(words: &[&str]) -> bool {
    let mut in_options = true;
    for w in words {
        if w.split(['/', '=']).any(|c| c == "." || c == "..") {
            return false;
        }
        if *w == "-" || *w == "--" {
            return false;
        }
        if w.starts_with('-') {
            if !in_options {
                return false;
            }
            continue;
        }
        in_options = false;
    }
    true
}

/// True when `word` has a component that is exactly `..` (`..`, `../x`,
/// `a/../b`, `a/..`). Components are split on `/` and also on `=`, so an
/// attached option value (`--opt=../x`) counts too — over-matching here only
/// withholds the worktree `Allow`, which is the restrictive direction.
fn has_dotdot_component(word: &str) -> bool {
    word.split(['/', '=']).any(|c| c == "..")
}

/// The cd rule of [`worktree_rm_eligible`]: the words after `rm` are a run of
/// option words (start with `-`, length >= 2 -- a lone `-` is an operand)
/// followed ONLY by words that start with `/`. Once the first non-option word
/// is seen, every later word must be absolute too: BSD `rm` stops option
/// parsing at the first operand, so a later `-x` is a relative FILE there, and
/// after `--` every word is an operand on every `rm`.
fn rm_words_are_flags_then_absolute(words: &[&str]) -> bool {
    let mut in_options = true;
    for w in words {
        if in_options && w.len() >= 2 && w.starts_with('-') {
            if *w == "--" {
                in_options = false;
            }
            continue;
        }
        in_options = false;
        if !w.starts_with('/') {
            return false;
        }
    }
    true
}

/// True only when `operands` is non-empty and EVERY operand is a literal path
/// (no glob meta, touches no protected path) that [`SafeRoots::classify_worktree`]
/// places as [`Placement::Inside`] a worktree storage root.
///
/// It is also `false` whenever the top-level command is not eligible (see
/// [`worktree_rm_eligible`]).
///
/// Every other answer — an empty list, a glob, a protected path, `IsRoot`,
/// `Outside`, and `Undetermined` (unresolvable, no resolver, no roots, an
/// unknown `cd`) — is `false`, i.e. the caller keeps the verdict it had before
/// this rule existed. There is no default that answers `true`.
fn worktree_confined(ctx: &Ctx<'_>, operands: &[&str]) -> bool {
    if !ctx.worktree_rm_eligible || operands.is_empty() {
        return false;
    }
    // A `..` / `.` in the payload cwd is NOT checked here: by now `base` is
    // `SafeRoots::session_cwd`, already collapsed lexically and resolved, so
    // the raw spelling is gone. `SafeRoots::new` refuses it on the raw value
    // and `classify_worktree` then answers `Undetermined` for every operand.
    let base = ctx.base_for("rm");
    for operand in operands {
        if has_glob_meta(operand) {
            return false;
        }
        // A protected-NAMED operand is still refused here unless it is the
        // checkout's own file (`Ctx::in_worktree_checkout`, user ruling
        // 2026-10-03) — the same lift the protected-path precedence in
        // `analyze_rm` applies, so the two never disagree.
        if exclude::touches_protected(operand) && !ctx.in_worktree_checkout(operand) {
            return false;
        }
        match ctx.scope.classify_worktree(operand, base) {
            Determination::Known(Placement::Inside { .. }) => {}
            Determination::Known(Placement::IsRoot { .. } | Placement::Outside { .. })
            | Determination::Undetermined(_) => return false,
        }
    }
    true
}

/// The operands to hand a placement check, or `None` when at least one of them
/// cannot be placed at all.
///
/// A glob is never resolved by this crate, so a wildcard operand is placed by
/// the literal directory prefix it can only ever expand INSIDE (`target/*` ->
/// `target`). A wildcard with no literal prefix (`*`, `./*`) has no such
/// bound — `glob_literal_prefix` returns `None` — and the whole operand list is
/// then unplaceable, which leaves the caller's Deny standing.
fn placeable_targets<'a>(operands: &[&'a str]) -> Option<Vec<std::borrow::Cow<'a, str>>> {
    if operands.is_empty() {
        return None;
    }
    let mut out: Vec<std::borrow::Cow<'a, str>> = Vec::new();
    for o in operands {
        if has_glob_meta(o) {
            out.push(std::borrow::Cow::Owned(glob_literal_prefix(o)?));
        } else {
            out.push(std::borrow::Cow::Borrowed(*o));
        }
    }
    Some(out)
}

/// The whole-command eligibility of the two deletion-principle axes of
/// [`analyze_rm`], computed once by `Ctx::new` (on the whole line, and on the
/// `REST` of a [`literal_cd_and_rest`] line) and carried unchanged.
#[derive(Clone, Copy)]
pub(super) struct DeletionEligibility {
    /// [`deletion_rm_eligible`]: the literal-operand verdicts of
    /// [`crate::deletion`].
    pub(super) literal: bool,
    /// [`tmp_glob_rm_eligible`]: the `/tmp` wildcard `Allow` of
    /// [`tmp_glob_confined`].
    pub(super) tmp_glob: bool,
    /// [`deletion_rm_dotted_eligible`]: the literal-operand verdicts for
    /// operands spelled with `.`/`..`, resolved physically first.
    pub(super) dotted: bool,
}

impl DeletionEligibility {
    /// `literal` is [`deletion_rm_eligible`] already combined by `eligible`;
    /// `eligible` combines [`tmp_glob_rm_eligible`] and
    /// [`deletion_rm_dotted_eligible`] the same way.
    pub(super) fn of(literal: bool, eligible: impl Fn(fn(&str) -> bool) -> bool) -> Self {
        DeletionEligibility {
            literal,
            tmp_glob: eligible(tmp_glob_rm_eligible),
            dotted: eligible(deletion_rm_dotted_eligible),
        }
    }
}

/// Whole-command precondition for the `/tmp` (and linked-worktree-checkout)
/// wildcard `Allow` ([`tmp_glob_confined`]): EXACTLY [`deletion_rm_eligible`] with `*` allowed
/// in one place only — the LAST path component of an `rm` OPERAND word
/// ([`last_component_glob`]: literal parent, no leading `.` in the pattern,
/// no other glob metacharacter). A `*` anywhere else (the verb, an option
/// word, a `cd` word, a non-last component) answers `false`. With every
/// such `*` stood in for by a plain character, the line must then pass
/// [`deletion_rm_eligible`] unchanged: bare `rm`/`cd` segments of plain word
/// characters (so no `?`, `[`, `{`, `$`, `~`, quote, backslash, …), no `.`/`..`
/// component, only absolute operands when a `cd` is present, options before
/// operands. There is no branch that answers `true` for a word it did not read.
pub(super) fn tmp_glob_rm_eligible(command: &str) -> bool {
    let stars_ok = command.split([';', '&', '|']).all(|seg| {
        let words: Vec<&str> = seg.split(' ').filter(|w| !w.is_empty()).collect();
        let is_rm = words.first().copied() == Some("rm");
        words.iter().enumerate().all(|(i, w)| {
            !w.contains('*')
                || (is_rm && i > 0 && !w.starts_with('-') && last_component_glob(w).is_some())
        })
    });
    stars_ok && deletion_rm_eligible(&command.replace('*', "x"))
}

/// `(parent, pattern)` for an operand whose wildcard is confined to its last
/// path component, or `None`. `None` for: no `/` (a bare pattern would be
/// placed only through the cwd), an empty parent (`/x*`) or pattern, any
/// glob metacharacter or backslash in the parent, a pattern with no `*`,
/// with a `?`/`[`/`]`/`{`/`}`/backslash, or starting with `.` (`.*` names
/// hidden entries, and on older bash `.` and `..` themselves).
fn last_component_glob(operand: &str) -> Option<(&str, &str)> {
    let (parent, pattern) = operand.rsplit_once('/')?;
    if parent.is_empty()
        || parent.contains(['*', '?', '[', ']', '{', '}', '\\'])
        || !pattern.contains('*')
        || pattern.starts_with('.')
        || pattern.contains(['?', '[', ']', '{', '}', '\\'])
    {
        return None;
    }
    Some((parent, pattern))
}

/// The `/tmp` wildcard `Allow` (user ruling 2026-11-02, backlog 486fb7de),
/// which since 0.2.287 also covers a wildcard whose parent is strictly inside
/// a linked worktree checkout (user ruling 2026-11-07; the name is kept):
/// true only when the line is [`tmp_glob_rm_eligible`], the session has no
/// deletion refusal, `operands` is non-empty, and EVERY operand is either
///
///   * a literal that [`crate::deletion::judge_operand`] answers `Allow` for
///     (exactly the literal rule), or
///   * a wildcard [`tmp_glob_operand_allowed`] accepts.
///
/// A wildcard expands only to entries of its literal parent directory (`*`
/// never crosses `/` and never matches a leading `.`), and a recursive `rm`
/// does not follow a symlink it deletes, so what such an operand destroys is
/// bounded by that real directory. Every other answer — including every
/// `Undetermined` placement — is `false`; the caller then keeps the verdict
/// it had before this rule existed. There is no default that answers `true`.
fn tmp_glob_confined(ctx: &Ctx<'_>, operands: &[&str]) -> bool {
    if !ctx.deletion_rm_eligible.tmp_glob
        || operands.is_empty()
        || ctx.scope.deletion_refusal().is_some()
    {
        return false;
    }
    let base = ctx.base_for("rm");
    operands.iter().all(|o| {
        if o.contains('*') || has_glob_meta(o) {
            tmp_glob_operand_allowed(ctx, o, base)
        } else {
            matches!(
                crate::deletion::judge_operand(ctx.scope, o, base),
                crate::deletion::OperandJudgement::Allow(_)
            )
        }
    })
}

/// The non-recursive literal-dir glob placement (user ruling 2026-11-19): true
/// only when the session has no deletion refusal and EVERY wildcard operand
/// (literal operands are left to the caller's named-file arm) is
///
///   * spelled only with plain path characters and `*` `?` `[` `]` — no
///     quote, escape, expansion, brace or `~` (any of those keeps the legacy
///     verdict);
///   * a glob only in its final component, which does not start with `.`,
///     under a literal parent (none for a bare glob: the rm's base dir) with
///     no `..` component, placed absolutely against [`Ctx::base_for`] (an
///     unknown base — an unresolved `cd` — is `false`);
///   * not a parent with a `.git` component or that touches a protected
///     path, nor a pattern any entry of
///     which may be protected ([`exclude::glob_entry_may_touch_protected`];
///     `?` / `[` always may);
///   * and placed: a parent outside every temp / cache root that
///     [`SafeRoots::classify`] puts `Inside` / `IsRoot` a session safe root
///     (Table C **Project**, whose non-recursive Delete cell is this named-file
///     arm), or else a wildcard [`tmp_glob_operand_allowed`] accepts (Scratch /
///     own checkout, with the `/tmp` root head rule of 2026-11-05).
///
/// Every `Undetermined` placement is `false`; the caller then keeps the
/// wildcard verdict it had before the ruling.
fn nonrec_glob_placed(ctx: &Ctx<'_>, operands: &[&str]) -> bool {
    if operands.is_empty() || ctx.scope.deletion_refusal().is_some() {
        return false;
    }
    let base = ctx.base_for("rm");
    operands
        .iter()
        .filter(|o| has_glob_meta(o))
        .all(|o| nonrec_glob_operand_placed(ctx, o, base))
}

/// One wildcard operand of [`nonrec_glob_placed`].
fn nonrec_glob_operand_placed(ctx: &Ctx<'_>, operand: &str, base: Option<&str>) -> bool {
    const GLOB: [char; 4] = ['*', '?', '[', ']'];
    let plain = operand.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || GLOB.contains(&c)
            || matches!(
                c,
                '/' | '.' | '_' | '+' | ',' | ':' | '@' | '%' | '^' | '=' | '-'
            )
    });
    let (parent, pattern) = match operand.rsplit_once('/') {
        Some(("", p)) => ("/", p),
        Some((d, p)) => (d, p),
        None => (".", operand),
    };
    if !plain
        || parent.contains(GLOB)
        || parent.split('/').any(|c| c == "..")
        || !pattern.contains(['*', '?', '['])
        || pattern.starts_with('.')
    {
        return false;
    }
    let Determination::Known(abs_parent) = ctx.scope.lexical_absolute(parent, base) else {
        return false;
    };
    if abs_parent.split('/').any(|c| c == ".git")
        || exclude::touches_protected(&abs_parent)
        || exclude::glob_entry_may_touch_protected(&abs_parent, pattern)
    {
        return false;
    }
    match ctx.scope.classify_disposable(parent, base) {
        Determination::Known(Placement::Outside { .. }) => matches!(
            ctx.scope.classify(parent, base),
            Determination::Known(Placement::Inside { .. } | Placement::IsRoot { .. })
        ),
        _ => tmp_glob_operand_allowed(ctx, operand, base),
    }
}

/// Minimum length, in characters, of the literal head before the first `*`
/// of a wildcard placed directly in the `/tmp` root (user ruling 2026-11-05,
/// #1531). Deeper below `/tmp` there is no minimum.
const MIN_TMP_ROOT_GLOB_HEAD: usize = 4;

/// One wildcard operand of [`tmp_glob_confined`]. True only when
/// [`last_component_glob`] splits it into a literal parent and a `*` pattern,
/// the parent itself touches no protected path ([`exclude::touches_protected`]:
/// `<wt>/.githooks/pre-*` keeps its verdict even inside a checkout), and the
/// parent is placed in a managed disposable place:
///
///   * STRICTLY inside a linked worktree checkout under a worktree storage
///     root ([`SafeRoots::classify_worktree_checkout`] answers `Inside`: no
///     `..` in the spelling, no `.git` component below the checkout, no
///     symlink below the storage root, the parent itself included; user ruling
///     2026-11-07). The checkout itself (`IsRoot`) does not count. When an
///     ENTRY the pattern could match may touch a protected path
///     ([`exclude::glob_entry_may_touch_protected`] — a bare `*` always may,
///     since it is matched against every protected name, e.g.
///     `settings.local.json`), it is accepted only when
///     [`Ctx::in_worktree_checkout`] lifts the protected-path rule for the
///     parent (absolute spelling, one plain command line) — the lift a literal
///     operand inside the checkout gets (user ruling 2026-10-03); every entry
///     is strictly below the parent and so inside the same checkout. Otherwise:
///   * no entry the pattern could match touches a protected path, and
///     [`SafeRoots::classify_temp`] (the FIXED `/tmp`
///     roots only — never `$TMPDIR`, never a cache root; symlinks above the
///     anchor accepted, none below it, the parent itself included) places the
///     parent:
///     * `Inside` the real `/tmp` root — any such pattern; or
///     * `IsRoot` — only with a literal head of at least
///       [`MIN_TMP_ROOT_GLOB_HEAD`] characters before the first `*` (user
///       ruling 2026-11-05, #1531: `/tmp/name*` yes; `/tmp/*`, `/tmp/c*`,
///       `/tmp/cla*` never), and only when the parent is spelled as the
///       canonical root itself or a single top-level component (`/tmp`), so a
///       symlink below `/tmp` that resolves back to the root is refused.
///
/// `Outside` and every `Undetermined` (unresolvable, no resolver, a symlink
/// below the root, `..` left after normalisation) answer `false`.
fn tmp_glob_operand_allowed(ctx: &Ctx<'_>, operand: &str, base: Option<&str>) -> bool {
    let scope = ctx.scope;
    let Some((parent, pattern)) = last_component_glob(operand) else {
        return false;
    };
    if exclude::touches_protected(parent) {
        return false;
    }
    let entry_may_be_protected = exclude::glob_entry_may_touch_protected(parent, pattern);
    if matches!(
        scope.classify_worktree_checkout(parent, base),
        Determination::Known(Placement::Inside { .. })
    ) {
        return !entry_may_be_protected || ctx.in_worktree_checkout(parent);
    }
    if entry_may_be_protected {
        return false;
    }
    match scope.classify_temp(parent, base) {
        Determination::Known(Placement::Inside { .. }) => true,
        Determination::Known(Placement::IsRoot { root }) => {
            let has_head = pattern
                .find('*')
                .is_some_and(|i| pattern[..i].chars().count() >= MIN_TMP_ROOT_GLOB_HEAD);
            let spelled_as_root = match scope.lexical_absolute(parent, base) {
                Determination::Known(l) => {
                    l == root || l.strip_prefix('/').is_some_and(|t| !t.contains('/'))
                }
                Determination::Undetermined(_) => false,
            };
            has_head && spelled_as_root
        }
        Determination::Known(Placement::Outside { .. }) | Determination::Undetermined(_) => false,
    }
}

/// The `of=` operands of a `dd` argument list, read as the words the shell
/// hands `dd` (fail-open p0, 2026-11-20): the segment tokens still carry their
/// quoting, so `'of=/dev/sda'`, `"of=/dev/disk2"` and `\of=/dev/sda` — each
/// exactly the argv word `of=/dev/sda` — missed a raw `starts_with("of=")`
/// test and were Allow. Each word goes through the same quote removal and
/// brace expansion as an `rm` operand ([`rm_operand_words`] /
/// [`expand_operand_with`]), so `{of,if}=/dev/sda` is seen too.
pub(super) struct DdOfOperands {
    /// The quote-removed values of every `of=` word, in order.
    pub(super) targets: Vec<String>,
    /// A word whose value the text does not determine (an expansion,
    /// unbalanced quoting, a brace list past the expansion bound) whose
    /// literal start is compatible with `of=` (`$X`, `o$X`, `of=$F`): it may
    /// be an `of=` operand, so the caller treats the command as writing to an
    /// unknown target (restrictive side), never as `dd` without `of=`.
    pub(super) undetermined: bool,
}

impl DdOfOperands {
    /// True when `dd` (may) write through `of=`: a known `of=` word, or an
    /// undetermined word that could be one.
    pub(super) fn writes(&self) -> bool {
        self.undetermined || !self.targets.is_empty()
    }
}

/// The `dd` arm of `detect.rs`'s command-word match.
///
/// Stage S6-5 (user ruling 2026-11-20): retired where the new layer is Known
/// Allow — every Table B `dd` target (`of=F`; `if=` is a read) a Literal in
/// Scratch / OwnWorktree, none naming command-running config
/// ([`super::known_allow::known_allow`]). Precedent: S6-4 `truncate`.
/// Anything else keeps the legacy `of=` reading: Deny when [`dd_of_operands`]
/// sees an `of=` word — read from the shell-unquoted words, not the raw
/// tokens (`'of=/dev/sda'` is the argv word `of=/dev/sda`; fail-open p0,
/// 2026-11-20) — or a word that may expand to one (a write to an unknown
/// target); Allow otherwise.
pub(super) fn analyze_dd(rest: &[&str], ctx: &Ctx<'_>) -> Decision {
    if super::known_allow::known_allow("dd", rest, ctx) {
        Decision::Allow
    } else if dd_of_operands(rest, ctx.scope.home_real()).writes() {
        Decision::deny("dd with of= writes raw bytes over a device/file")
    } else {
        Decision::Allow
    }
}

/// See [`DdOfOperands`]. `home` is the session's home (for `~`/`$HOME`).
pub(super) fn dd_of_operands(rest: &[&str], home: Option<&str>) -> DdOfOperands {
    let mut out = DdOfOperands {
        targets: Vec::new(),
        undetermined: false,
    };
    for word in rm_operand_words(rest) {
        match expand_operand_with(&word, home, None) {
            OperandSpelling::Paths(paths) => out.targets.extend(
                paths
                    .iter()
                    .filter_map(|p| p.strip_prefix("of="))
                    .map(str::to_string),
            ),
            OperandSpelling::Unresolvable(_) => {
                // The literal text before the first expansion / brace: the
                // word can only become `of=…` when that start is compatible.
                let cut = word.find(['$', '`', '{']).unwrap_or(word.len());
                let lead = &word[..cut];
                let lit = super::words::first_shell_word(lead).unwrap_or_else(|| lead.to_string());
                if "of=".starts_with(lit.as_str()) || lit.starts_with("of=") {
                    out.undetermined = true;
                }
            }
        }
    }
    out
}
