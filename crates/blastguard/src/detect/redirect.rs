use super::segment::{quote_escape_byte_pair, segment_spans};
use super::{
    has_unresolvable_expansion, here_document_layout, is_relative_operand, is_shell_identifier,
    line_changes_cwd_before, referenced_variable_name, resolve_expanded_command_word,
    split_segments_with_separators, CommandWordOrigin, Ctx, CwdState,
};
use crate::exclude;
use harness_core::verdict::Determination;

pub(crate) mod words;

/// Re-express a redirect target relative to where its segment really runs.
///
/// `Ok(target)` is the text every axis should judge: unchanged for an
/// absolute, `~`, or expansion-valued target and for a relative one in a
/// segment no `cd` precedes (its base is the line's own starting directory,
/// `ctx.raw_base`, exactly as before); `<dir>/<target>` normalised for a
/// relative target after a `cd` this analysis resolved to `dir` — the same
/// re-expression [`rewrite_relative_operands`] applies to verb operands, so
/// the result is again relative to the line's starting directory (or
/// absolute).
///
/// `Err(raw)` means the target cannot be placed: it is relative, and either
/// the cwd before its segment is [`CwdState::Unknown`] (`cd $X`, `popd`) or the
/// per-segment scan could not be corroborated (`seg_idx` is `None`) on a line
/// that changes directory. Judging it against the starting directory would
/// probe and place the WRONG file, so the caller must not (CLAUDE.md §3).
///
/// Relative or absolute is decided on the name the kernel opens, not on the
/// spelling ([`redirect_word_relativity`]): `'/etc/x'` and `"/etc/x"` are
/// absolute. Deciding on the spelling (the first character is a quote) read
/// them as relative and joined them onto the `cd` directory, so `cd /tmp &&
/// : > '/etc/x'` was judged as the file `/tmp/'/etc/x'` and every axis
/// (system directory included) answered for a path that is never written —
/// Allow for a NEW file in `/etc` (fail-open; reached through S5, whose
/// effect spellings quote every path, by `cd DIR && python3 -c 'open("/etc/x",
/// "w")'`). A quoted word that cannot be dequoted after a `cd` is not
/// placed (`Err`): it may be absolute or relative, and joining it would judge
/// the wrong file.
///
/// A relative quoted word is joined from its dequoted name when that name is
/// plain ([`joinable_redirect_name`]): `cd D && : > 'src/x'` is judged as
/// `D/src/x`, the same text `cd D && : > src/x` gets, not `D/'src/x'`
/// (backlog 94b93e95). The two rules above are untouched: an absolute quoted
/// word is still returned unchanged, and an undequotable one is still `Err`.
pub(super) fn place_redirect_target(
    cmd: &str,
    seg_idx: Option<usize>,
    seg_cwds: &[CwdState],
    target: String,
) -> Result<String, String> {
    if has_unresolvable_expansion(&target) {
        return Ok(target);
    }
    let relative = match redirect_word_relativity(&target) {
        Determination::Known(false) => return Ok(target),
        Determination::Known(true) => true,
        Determination::Undetermined(_) => false,
    };
    let state = match seg_idx {
        Some(idx) => seg_cwds.get(idx).cloned().unwrap_or(CwdState::Unknown),
        None if line_changes_cwd_before(cmd, usize::MAX) => CwdState::Unknown,
        None => CwdState::Root,
    };
    match state {
        CwdState::Root => Ok(target),
        // `cwd::known_dir` never yields `""` (the base is `"."`); should one
        // appear, joining it would root-anchor the target (`/<target>`,
        // backlog 5f02eb88), so it is left unplaced (the unplaceable Ask).
        CwdState::Known(dir) if dir.is_empty() => Err(target),
        CwdState::Known(dir) if relative => Ok(exclude::normalize(&format!(
            "{}/{}",
            dir.trim_end_matches('/'),
            joinable_redirect_name(&target)
        ))),
        CwdState::Known(_) | CwdState::Unknown => Err(target),
    }
}

/// The text a RELATIVE redirect word contributes when it is joined onto a
/// `cd` directory: its dequoted name ([`dequoted_redirect_word`]) when that
/// name is spelled with plain characters only (Unicode alphanumerics and
/// `/ . _ - + , @ % :`), so the joined word carries no quotes in the
/// middle (`<dir>/src/x.rs`, not `<dir>/'src/x.rs'`, backlog 94b93e95) and
/// reads exactly as the unquoted shell spelling `cd <dir> && : > src/x.rs`
/// does. Removing the quotes cannot change the file such a name denotes:
/// none of those characters is special to the shell.
///
/// Any other word is returned unchanged (the spelling as before): a name
/// with a space, glob character, `$`, `~`, quote, backslash or separator
/// keeps the quoting that makes it ONE literal word, so every later
/// re-parse of the joined text (`dequoted_target_recovery`,
/// `has_unquoted_glob`) still sees the same single file name rather than a
/// split word or an unquoted glob. Only called for a word
/// [`redirect_word_relativity`] already found `Known(true)`.
fn joinable_redirect_name(target: &str) -> std::borrow::Cow<'_, str> {
    match dequoted_redirect_word(target) {
        Determination::Known(name)
            if !name.is_empty()
                && name.chars().all(|c| {
                    c.is_alphanumeric()
                        || matches!(c, '/' | '.' | '_' | '-' | '+' | ',' | '@' | '%' | ':')
                }) =>
        {
            std::borrow::Cow::Owned(name)
        }
        _ => std::borrow::Cow::Borrowed(target),
    }
}

/// Whether a redirect WORD names a path relative to the cwd: decided on the
/// word with its shell quoting removed ([`dequoted_redirect_word`]), so a
/// quoted absolute path (`'/etc/x'`, `"/etc/x"`, `\/etc/x`) is absolute.
///
/// * A word [`is_relative_operand`] calls absolute or home-relative (its
///   first character is `/` or `~`) is `Known(false)`, as before.
/// * Otherwise `Known(true)` unless the dequoted name starts with `/`
///   (`Known(false)`). A quoted `'~/x'` stays relative: the shell does not
///   expand a quoted `~`, so it names a directory called `~`.
/// * `Undetermined` when the word carries quoting that cannot be removed to
///   one literal name: the caller must not place it against a `cd`
///   directory (it may be absolute).
pub(super) fn redirect_word_relativity(word: &str) -> Determination<bool> {
    if !is_relative_operand(word) {
        return Determination::known(false);
    }
    match dequoted_redirect_word(word) {
        Determination::Known(name) => Determination::known(!name.starts_with('/')),
        Determination::Undetermined(why) => Determination::undetermined(why.to_string()),
    }
}

/// The spelling of a redirect target that [`physical_landing`] should resolve:
/// `<dir>/<target>` with the target's `..` left UNcollapsed when a `cd` placed
/// the segment in `dir`, otherwise the target unchanged.
///
/// [`place_redirect_target`] collapses `..` lexically, which is right for the
/// `cd` chain itself (a shell's `cd` is logical by default: `cd link && cd ..`
/// returns to where it started) but wrong for the redirect: the kernel opens
/// `../x` from the directory the `cd` really entered, so `cd link3 && echo x >
/// ../settings.json` with `link3 -> .claude/sub` writes `.claude/settings.json`,
/// not `settings.json`. Keeping `dir` (logical) and the raw target lets the
/// resolver follow `link3` before it applies `..`. Only meaningful when
/// [`place_redirect_target`] returned `Ok` for the same target.
pub(super) fn physical_redirect_spelling(
    seg_idx: Option<usize>,
    seg_cwds: &[CwdState],
    target: &str,
) -> String {
    // Relative on the dequoted name, exactly as `place_redirect_target`; a
    // word that cannot be dequoted is not placed there either (`Err` after a
    // `cd`), so its spelling is returned unchanged.
    if has_unresolvable_expansion(target)
        || !matches!(redirect_word_relativity(target), Determination::Known(true))
    {
        return target.to_string();
    }
    match seg_idx.and_then(|idx| seg_cwds.get(idx)) {
        // `cd link && cd ..` tracks as `Known(".")` (`cwd::known_dir`): the
        // line's own base, so the target is already relative to it. The
        // empty guard stays as defence in depth: `""` must never become
        // `/<target>`.
        // Joined from the same text `place_redirect_target` joins
        // (`joinable_redirect_name`), so the two spellings name one file.
        Some(CwdState::Known(dir)) if !dir.is_empty() && dir != "." => format!(
            "{}/{}",
            dir.trim_end_matches('/'),
            joinable_redirect_name(target)
        ),
        _ => target.to_string(),
    }
}

pub(super) fn redirect_target_is_safe(target: &str, ctx: &Ctx<'_>) -> bool {
    let t = exclude::normalize(target);
    // A protected path is never "safe" to truncate, even though most of them
    // (`.claude/settings.json`, `deny.toml`, …) also match `is_config_file`.
    // Checked first so the config-file exemption cannot re-open the hole.
    // A protected-NAMED file inside a linked worktree checkout is the
    // checkout's own file (`Ctx::in_worktree_checkout`) and is judged like any
    // other path from here on — it is not thereby "safe", it just loses the
    // protected-path precedence.
    if exclude::is_protected_path(&t) && !ctx.in_worktree_checkout(target) {
        return false;
    }
    matches!(t.as_str(), "/dev/null" | "/dev/stdout" | "/dev/stderr") || exclude::is_config_file(&t)
}

// D1 (verified universal bypass, REMOVED — do not re-add): a `is_temp_scratch`
// predicate used to allow any redirect target under `/tmp`, `/var/tmp`,
// `/var/folders` and their `/private` twins, so that `cargo test 2> /tmp/log`
// would not be denied. It was a raw `starts_with` prefix test, and
// at the time `exclude::normalize` did not resolve `..`, so `/tmp/../etc/hosts`,
// `/var/tmp/../../etc/hosts`, `/private/tmp/../../Users/yuki/.zshrc`,
// `/var/folders/../../etc/hosts` and `/tmp//../etc/hosts` all passed the
// prefix test and thereby disabled the ENTIRE truncating-redirect rule for
// ANY target on the line.
//
// It was NOT replaced with a `..`-resolving version, and 0.2.20 did not
// reinstate it even though `normalize` DOES resolve `..` now. Those are two
// separate questions: resolving `..` removes one of the ways the carve-out
// could be fooled, it does not make a convenience carve-out on the permissive
// side of a gate a good idea (`~`, `$TMPDIR` and symlinks were all still
// unresolvable here).
//
// 0.2.51 UPDATE — read this together with `crate::scope`, which answers the
// four objections above by name (`..` lexically resolved with any residue
// Undetermined; `~`/`$VAR`/globs/`{}` refused as non-paths; `$TMPDIR` read from
// the hook's own environment instead of expanded out of the command line;
// symlinks resolved through an injected canonicaliser). The outcome differs
// too, and that is the part that matters here: the deleted predicate produced
// an **Allow**, whereas a confined placement produces an **Ask**, which
// `crate::interactive` hardens straight back to a Deny wherever no human can
// answer. So `> /tmp/log` is no longer a flat refusal in an interactive
// session — it is a one-keypress question — while remaining a Deny in every
// headless/agent context, which is where the old carve-out's fail-open would
// have mattered. `> $TMPDIR/log` and `> /tmp/../etc/hosts` are still refused:
// the first is an unexpanded variable, the second normalises to `/etc/hosts`
// and lands outside every safe root.

/// Resolve a redirect TARGET that is a variable expansion — alone (`> "$P"`)
/// or followed by a literal suffix (`> $P/x.log`) — to the literal path it
/// will name, when an assignment EARLIER IN THE SAME COMMAND determines it.
/// `None` means "not resolvable" and the caller must keep judging the raw
/// token exactly as before.
///
/// The suffix form was not handled until 0.2.98 (backlog af1565aa), and the
/// gap was visible in the only place it matters: `P=<dir>/absent.log; : > $P`
/// reached **Allow** while `P=<dir>; : > $P/absent.log` — the same write —
/// reached **Deny**, because the second target never cleared
/// [`referenced_variable_name`], which requires the WHOLE word to be the
/// reference. The axes then received the unplaceable raw token and the line
/// fell through to the flat Deny, exactly the "one effect, two verdicts,
/// decided by spelling" defect the bare form was fixed for.
///
/// `seg_idx` is the segment the occurrence being judged lives in, supplied by
/// [`redirect_target_occurrences`]. It is NOT derived from the token text:
/// two redirects can spell the same token and name different files.
///
/// Why this exists. Every downstream axis a redirect target is judged on —
/// protected-path, system-directory, recoverability, confinement — is a
/// question about a PATH, and `"$P"` is not a path. Before this, all four
/// silently failed to place the target and the line fell through to the flat
/// Deny, so `P=/tmp/x.log; echo hi > "$P"` was refused while the literal
/// `echo hi > /tmp/x.log` was allowed — the same effect, decided oppositely by
/// spelling alone. Measured on this repo's own traffic (183 unique commands,
/// 2026-09-14): 4 denies, ALL of this class, none of them a real hazard.
///
/// It does NOT weaken the gate, because it only ever hands the axes a MORE
/// specific path than the unplaceable token they get today:
/// - a resolved target that is protected / in a system dir / unrecoverable is
///   still blocked, now by the axis that actually names the reason;
/// - anything this cannot resolve returns `None` and keeps today's verdict.
///
/// The believability rules are NOT reimplemented here. This delegates to
/// [`resolve_expanded_command_word`], so a redirect target inherits the same
/// contract a command word has: a later rebinding the scan cannot read, an
/// array assignment, a conditionally-executed assignment, a value that is
/// itself an expansion, an empty value, and an assignment that never reaches
/// the parent shell all resolve to something other than `Literal` and
/// therefore to `None` here. Those are the cases where "which file is this"
/// has no answer, and per CLAUDE.md §3 no answer is not a permissive answer.
pub(super) fn resolve_redirect_target_at(
    cmd: &str,
    seg_idx: usize,
    target: &str,
) -> Option<String> {
    // A literal path: nothing to resolve, nothing to change. Checked via the
    // whole-word form FIRST so the pre-existing bare case keeps reaching
    // `resolve_expanded_command_word` with the exact token it always did.
    if referenced_variable_name(target).is_some() {
        return match resolve_expanded_command_word(cmd, seg_idx, target) {
            CommandWordOrigin::Literal(value) => Some(value),
            // `AssignedButUnknowable` and `NoReachingAssignment` are both "this
            // token does not name a path I can see" - the restrictive side.
            _ => None,
        };
    }
    // Reference + literal suffix. The believability rules are NOT duplicated:
    // only the REFERENCE goes to `resolve_expanded_command_word`, so a guarded
    // assignment, an array, a value that is itself an expansion, a later
    // unreadable rebind and an empty value all still resolve to something other
    // than `Literal` and therefore to `None` here.
    let (reference, suffix) = reference_with_literal_suffix(target)?;
    match resolve_expanded_command_word(cmd, seg_idx, &reference) {
        CommandWordOrigin::Literal(value) => Some(format!("{value}{suffix}")),
        _ => None,
    }
}

/// Whether a redirect TARGET names no determinable file: it carries a shell
/// expansion, or it is relative and no base is known to place it against.
/// These are exactly the two pre-IO `Undetermined` rows of
/// [`crate::reversible::probe`] — not the git-failure rows, whose target IS
/// known and only its recoverability is not. (Moved here from `detect.rs`
/// unchanged, file-growth cap.)
///
/// A quoted or escaped target whose dequoted word cannot be determined
/// ([`dequoted_redirect_word`] is `Undetermined`) names no determinable file
/// either; otherwise the dequoted word is what gets placed.
pub(super) fn redirect_target_undeterminable(target: &str, base: Option<&str>) -> bool {
    if target.contains('$') || target.contains('`') {
        return true;
    }
    match dequoted_redirect_word(target) {
        Determination::Known(word) => crate::reversible::resolve(&word, base).is_none(),
        Determination::Undetermined(_) => true,
    }
}

/// The name a truncating-redirect `target` hands the kernel
/// ([`dequoted_redirect_word`]) and that file's recoverability, probed under
/// that name against `base`.
///
/// The returned name is also what the redirect arm's LOCATION axes (whose
/// tree, fixed temp root, safe-root confinement) judge (backlog 021e6161):
/// asked about the spelling, `'src/foo.rs'` placed nowhere, so a quoted target
/// inside this session's tree — every S5 Python effect is spelt with quotes
/// (`: > 'src/foo.rs'`) — skipped the confined Ask its unquoted twin gets and
/// reached the irreversibility Deny. A word that cannot be dequoted keeps its
/// spelling as the name (the location axes judge it exactly as before) and
/// its recoverability is `Undetermined`, which never runs unattended.
pub(super) fn dequoted_target_recovery(
    target: &str,
    base: Option<&str>,
) -> (String, crate::reversible::Recovery) {
    match dequoted_redirect_word(target) {
        Determination::Known(name) => {
            let recovery = crate::reversible::probe(&name, base);
            (name, recovery)
        }
        Determination::Undetermined(why) => (
            target.to_string(),
            crate::reversible::Recovery::Undetermined(why.to_string()),
        ),
    }
}

/// The file name a redirect WORD hands the kernel: the word with one level of
/// shell quoting removed (`a\ b` -> `a b`, `"a b"` -> `a b`, `\a` -> `a`,
/// `out\).txt` -> `out).txt`). The existence / recoverability probe must ask
/// about THAT name: asked about the spelling, it answers for a file that does
/// not exist and reports `NothingToDestroy` for a write onto an existing one
/// (fail-open, the `fp_fix_boundaries_20261119` escaped / quoted cases).
///
/// The dequoting is the AST parser's, not a string rewrite: the word is
/// parsed and statically evaluated as the target of `: > <word>`
/// ([`super::ast::analyze`]), and only a `Literal` file-redirect target of
/// that one command is accepted.
///
/// * A word with no quote or backslash is returned unchanged (the shell
///   removes nothing from it), so every such target keeps exactly the
///   spelling it was probed with before.
/// * `Undetermined` — the caller must resolve it to Ask / Deny, never Allow —
///   for a word carrying an expansion (`$`, a backquote), and for every word
///   the parser / evaluator does not reduce to one literal path: an unclosed
///   quote, a parse failure, a glob, an empty result, or any shape other
///   than exactly one command with exactly one file-redirect target.
pub(super) fn dequoted_redirect_word(word: &str) -> Determination<String> {
    use super::ast::{analyze, Analysis, RedirTarget, Value};
    if !word.contains(['\\', '\'', '"']) {
        return Determination::known(word.to_string());
    }
    let undetermined = |why: &str| {
        Determination::undetermined(format!(
            "the quoted / escaped redirect word `{word}` could not be dequoted to one literal \
file name ({why}), so the file it names cannot be determined"
        ))
    };
    if word.contains('$') || word.contains('`') {
        return undetermined("it holds a shell expansion");
    }
    let script = match analyze(&format!(": > {word}")) {
        Analysis::Known(script) => script,
        Analysis::Undetermined(cause) => return undetermined(&format!("{cause:?}")),
    };
    let [command] = script.commands.as_slice() else {
        return undetermined("it did not parse as one command");
    };
    let [redirect] = command.redirects.as_slice() else {
        return undetermined("it did not parse as one redirect");
    };
    match &redirect.target {
        RedirTarget::Path(Value::Literal(path)) if !path.is_empty() => {
            Determination::known(path.clone())
        }
        RedirTarget::Path(Value::Undetermined(why)) => undetermined(why),
        _ => undetermined("it did not parse as one non-empty file path"),
    }
}

/// The targets the `>` / `>>` axes judge for ONE redirect occurrence `raw` of
/// segment `seg_idx` of `cmd`: the line's own resolution
/// ([`resolve_redirect_target_at`]) as before; when that leaves no target
/// these axes can place — it still carries an expansion, or it is relative
/// and [`place_redirect_target`] refuses it (an earlier `cd` this string
/// reading could not resolve) — the paths the AST evaluator proved `raw`
/// names ([`super::ast::targets::resolve`]: `S=/x && echo > $S/f`, a `for`
/// value, a relative target after a literal `cd`), each judged by every axis
/// exactly as its literal spelling is. When the evaluator cannot resolve it
/// either, the one unplaced target is returned and keeps the pre-existing
/// verdict (the expansion Deny, the unplaceable Ask). Never empty.
pub(super) fn redirect_target_candidates(
    cmd: &str,
    seg_idx: Option<usize>,
    seg_cwds: &[CwdState],
    raw: String,
) -> Vec<String> {
    // zsh brace-expands a redirect word and (multios) writes EVERY alternative:
    // `> ~/.zshrc{,}` writes ~/.zshrc. Each alternative is judged exactly as
    // its literal spelling (backlog 0be89327).
    match expand_redirect_braces(&raw) {
        Ok(words) if words.len() == 1 && words[0] == raw => {
            redirect_target_candidates_one(cmd, seg_idx, seg_cwds, raw)
        }
        Ok(words) => words
            .into_iter()
            .flat_map(|w| redirect_target_candidates_one(cmd, seg_idx, seg_cwds, w))
            .collect(),
        // Past the bound: do not give up. Judge the reduced alternatives
        // ([`reduced_brace_words`]): every spelling a protected path can come
        // from, and none of the interchangeable digit runs.
        Err(()) => match reduced_brace_words(&raw) {
            Some(words) => words
                .into_iter()
                .flat_map(|w| redirect_target_candidates_one(cmd, seg_idx, seg_cwds, w))
                .collect(),
            // The reduction did not read the word (it found no brace group the
            // bounded expander did). The word is NOT claimed to be any path
            // here: a HOME-prefixed one is refused as a complex form by
            // [`super::brace_reach`] (policy section 0 step 2), which also reads
            // every over-limit word the per-group candidates above cannot cover.
            None => redirect_target_candidates_one(cmd, seg_idx, seg_cwds, raw),
        },
    }
}

/// Most alternatives one brace redirect target is expanded to.
const BRACE_TARGET_MAX: usize = 64;

pub(super) fn home_prefixed(raw: &str) -> bool {
    let w = raw.trim_start_matches(['"', '\'']);
    if w == "~" || w.starts_with("~/") || w == "$HOME" || w.starts_with("$HOME/") {
        return true;
    }
    if w.starts_with("${HOME}") {
        return true;
    }
    // The scanner has usually expanded `~` already, to HOME as it spells it
    // (possibly through a symlink): match the literal and the canonical spelling.
    let Ok(h) = std::env::var("HOME") else {
        return false;
    };
    if h.is_empty() {
        return false;
    }
    let canon = std::fs::canonicalize(&h)
        .ok()
        .and_then(|p| p.to_str().map(str::to_string));
    w.starts_with(&h) || canon.is_some_and(|c| w.starts_with(&c))
}

/// The words the shell passes for a redirect word with brace groups: comma
/// lists (via the segment expander) and `{a..c}` / `{1..3}` sequences, at most
/// [`BRACE_TARGET_MAX`]. `Err(())`: past the bound.
pub(super) fn expand_redirect_braces(raw: &str) -> Result<Vec<String>, ()> {
    use super::rm::{expand_braces_in_word, BraceWord};
    if !raw.contains('{') {
        return Ok(vec![raw.to_string()]);
    }
    let words = match expand_braces_in_word(raw) {
        BraceWord::Unchanged => vec![raw.to_string()],
        BraceWord::Words(w) => w,
        BraceWord::TooMany => return Err(()),
    };
    let mut out = Vec::new();
    for w in words {
        out.extend(expand_sequence_groups(&w)?);
        if out.len() > BRACE_TARGET_MAX {
            return Err(());
        }
    }
    Ok(out)
}

/// `{x..y}` / `{x..y..step}` groups of one word (integers or single ASCII
/// letters). A `{...}` that is not a sequence group stays as written.
fn expand_sequence_groups(w: &str) -> Result<Vec<String>, ()> {
    let live = live_open_braces(w);
    let mut from = 0;
    while let Some(i) = live.iter().copied().find(|&p| p >= from) {
        let Some(close) = w.get(i + 1..).and_then(|s| s.find('}')) else {
            break;
        };
        let j = i + 1 + close;
        let inner = &w[i + 1..j];
        if let Some(items) = sequence_items(inner)? {
            let mut out = Vec::new();
            for rest in expand_sequence_groups(&w[j + 1..])? {
                for item in &items {
                    out.push(format!("{}{}{}", &w[..i], item, rest));
                    if out.len() > BRACE_TARGET_MAX {
                        return Err(());
                    }
                }
            }
            return Ok(out);
        }
        from = i + 1;
    }
    Ok(vec![w.to_string()])
}

/// Byte offsets of the `{` the shell would expand: not backslash-escaped, not
/// inside single or double quotes (review 14c F4: `~/\{1..100}` is one literal
/// name, and expanding it over-limit denied it as `~/.zshrc`).
fn live_open_braces(w: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut quote: Option<char> = None;
    let mut it = w.char_indices();
    while let Some((i, c)) = it.next() {
        match (quote, c) {
            (None, '\\') | (Some('"'), '\\') => {
                it.next();
            }
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (None, '{') => out.push(i),
            _ => {}
        }
    }
    out
}

fn sequence_items(inner: &str) -> Result<Option<Vec<String>>, ()> {
    let parts: Vec<&str> = inner.split("..").collect();
    if parts.len() != 2 && parts.len() != 3 {
        return Ok(None);
    }
    let step = match parts.get(2) {
        None => 1i64,
        Some(s) => match s.parse::<i64>() {
            Ok(0) | Err(_) => return Ok(None),
            Ok(n) => n.abs(),
        },
    };
    let (a, b) = (parts[0], parts[1]);
    let mut items = Vec::new();
    if let (Ok(x), Ok(y)) = (a.parse::<i64>(), b.parse::<i64>()) {
        let dir = if y >= x { 1 } else { -1 };
        let mut n = x;
        while (dir > 0 && n <= y) || (dir < 0 && n >= y) {
            items.push(n.to_string());
            if items.len() > BRACE_TARGET_MAX {
                return Err(());
            }
            n += dir * step;
        }
        return Ok(Some(items));
    }
    let (mut ca, mut cb) = (a.chars(), b.chars());
    if let (Some(x), None, Some(y), None) = (ca.next(), ca.next(), cb.next(), cb.next()) {
        if x.is_ascii_alphabetic() && y.is_ascii_alphabetic() {
            let (x, y) = (i64::from(u32::from(x)), i64::from(u32::from(y)));
            let dir = if y >= x { 1 } else { -1 };
            let mut n = x;
            while (dir > 0 && n <= y) || (dir < 0 && n >= y) {
                if let Some(c) = u32::try_from(n).ok().and_then(char::from_u32) {
                    items.push(c.to_string());
                }
                n += dir * step;
            }
            return Ok(Some(items));
        }
    }
    Ok(None)
}

/// One piece of a brace word: literal text, or a brace group with the
/// alternatives worth judging ([`reduced_group_alternatives`]).
pub(super) enum BracePiece {
    Lit(String),
    /// `alts`: spellings the group really produces (an over-limit numeric run is
    /// reduced to its two ends). `may_be_empty`: the group is a numeric run at the
    /// top component of an absolute path, whose digits are NOT interchangeable
    /// with "nothing" -- no alternative spells the empty run, but the target's place
    /// is undetermined. That spelling is an over-approximation: it is never judged
    /// as a candidate path (it would claim a write the line does not make, review
    /// 14c J1) and is read only by [`super::brace_reach`], which refuses the form
    /// under policy section 0 step 2.
    Group {
        alts: Vec<String>,
        may_be_empty: bool,
    },
}

/// The spellings to judge for a brace word whose full expansion is past
/// [`BRACE_TARGET_MAX`] (review 14b BR-3/BR-4). `None`: no brace group was read.
///
/// Each group is reduced to representative alternatives: a comma list keeps
/// EVERY alternative (the author wrote each one: `{etc,x}`), an alphabetic
/// sequence keeps every letter (`/{a..z}tc/x` reaches `etc`), a numeric
/// sequence keeps its two end values (a digit run is interchangeable in a path
/// component: no protected name hangs on which digits it holds). When the
/// product of those alternatives fits [`BRACE_TARGET_MAX`] it is judged whole;
/// otherwise each group's alternatives are judged independently in their
/// position, the other groups at their first alternative. So a target is judged
/// protected when any ONE group's choice can make it so wherever the group
/// stands (prefix, directory, name), and a target whose every alternative stays a
/// plain file under a non-protected dir stays unprotected. Bounded by the sum
/// of the groups' alternatives.
///
/// This judges only spellings the word really has. A JOINT choice across
/// several groups is not enumerated past the bound: [`super::brace_reach`]
/// answers "can ANY combination spell something protected" with a
/// polynomial automaton pass and refuses the form (review 14c F1).
fn reduced_brace_words(raw: &str) -> Option<Vec<String>> {
    let pieces = parse_brace_pieces(raw);
    let groups: Vec<&Vec<String>> = pieces
        .iter()
        .filter_map(|p| match p {
            BracePiece::Group { alts, .. } => Some(alts),
            BracePiece::Lit(_) => None,
        })
        .collect();
    if groups.is_empty() {
        return None;
    }
    let product = groups
        .iter()
        .try_fold(1usize, |acc, g| acc.checked_mul(g.len()))
        .unwrap_or(usize::MAX);
    let spell = |choice: &[usize]| -> String {
        let mut g = 0;
        let mut out = String::new();
        for p in &pieces {
            match p {
                BracePiece::Lit(s) => out.push_str(s),
                BracePiece::Group { alts, .. } => {
                    out.push_str(&alts[choice[g]]);
                    g += 1;
                }
            }
        }
        out
    };
    let mut words: Vec<String> = Vec::new();
    let mut push = |w: String| {
        if !words.contains(&w) {
            words.push(w);
        }
    };
    if product <= BRACE_TARGET_MAX {
        let mut choice = vec![0usize; groups.len()];
        loop {
            push(spell(&choice));
            let mut k = 0;
            while k < choice.len() {
                choice[k] += 1;
                if choice[k] < groups[k].len() {
                    break;
                }
                choice[k] = 0;
                k += 1;
            }
            if k == choice.len() {
                break;
            }
        }
    } else {
        push(spell(&vec![0usize; groups.len()]));
        for (i, g) in groups.iter().enumerate() {
            for a in 1..g.len() {
                let mut choice = vec![0usize; groups.len()];
                choice[i] = a;
                push(spell(&choice));
            }
        }
    }
    Some(words)
}

/// Split a brace word into literal text and brace groups. A `{` that opens no
/// group (no matching `}`, a single alternative, not a sequence) is literal text,
/// as the shell leaves it. Nested groups flatten into the outer group's
/// alternatives.
pub(super) fn parse_brace_pieces(w: &str) -> Vec<BracePiece> {
    let chars: Vec<char> = w.chars().collect();
    let mut pieces: Vec<BracePiece> = Vec::new();
    let mut lit = String::new();
    let mut i = 0;
    // The quote the scan is inside: the shell brace-expands neither a quoted `{`
    // nor an escaped one (review 14c F4: `~/\{1..100}` is one literal name).
    let mut quote: Option<char> = None;
    while i < chars.len() {
        if let Some(q) = quote {
            lit.push(chars[i]);
            if chars[i] == '\\' && q == '"' {
                if let Some(&n) = chars.get(i + 1) {
                    lit.push(n);
                }
                i += 2;
                continue;
            }
            if chars[i] == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match chars[i] {
            '"' | '\'' => {
                quote = Some(chars[i]);
                lit.push(chars[i]);
                i += 1;
            }
            '\\' => {
                lit.push('\\');
                if let Some(&n) = chars.get(i + 1) {
                    lit.push(n);
                }
                i += 2;
            }
            '{' => {
                let Some(j) = matching_brace(&chars, i) else {
                    lit.push('{');
                    i += 1;
                    continue;
                };
                let inner: String = chars[i + 1..j].iter().collect();
                if let Some(alts) = reduced_group_alternatives(&inner) {
                    // A digit run is interchangeable in a path component EXCEPT
                    // when the component is the top-level entry of an absolute
                    // path (`/{1..100}etc/x`): the target's whole place is then
                    // undetermined, so the run is also read as empty -- but only
                    // by `brace_reach` (a refusal of the form), never as a
                    // spelling to judge (J1: no alternative spells `/etc/x`).
                    let may_be_empty =
                        is_numeric_sequence(&inner) && in_top_component(&pieces, &lit);
                    if !lit.is_empty() {
                        pieces.push(BracePiece::Lit(std::mem::take(&mut lit)));
                    }
                    pieces.push(BracePiece::Group { alts, may_be_empty });
                    i = j + 1;
                } else {
                    lit.push('{');
                    i += 1;
                }
            }
            c => {
                lit.push(c);
                i += 1;
            }
        }
    }
    if !lit.is_empty() {
        pieces.push(BracePiece::Lit(lit));
    }
    pieces
}

/// `{N..M}` / `{N..M..S}` with integer ends.
fn is_numeric_sequence(inner: &str) -> bool {
    let ends: Vec<&str> = inner.split("..").collect();
    (ends.len() == 2 || ends.len() == 3)
        && ends[0].parse::<i64>().is_ok()
        && ends[1].parse::<i64>().is_ok()
}

/// Is the text before the group (`pieces` then `lit`, earlier groups at their
/// first alternative) an absolute path's `/` plus part of its first component?
fn in_top_component(pieces: &[BracePiece], lit: &str) -> bool {
    let mut before = String::new();
    for p in pieces {
        match p {
            BracePiece::Lit(s) => before.push_str(s),
            BracePiece::Group { alts, .. } => {
                before.push_str(alts.first().map_or("", String::as_str));
            }
        }
    }
    before.push_str(lit);
    before
        .strip_prefix('/')
        .is_some_and(|rest| !rest.contains('/'))
}

/// The index of the `}` closing the `{` at `chars[open]`, skipping escapes.
fn matching_brace(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// The alternatives worth judging for the group body `inner` (between `{`
/// and `}`), or `None` when it is not a group (one alternative, no sequence).
fn reduced_group_alternatives(inner: &str) -> Option<Vec<String>> {
    let chars: Vec<char> = inner.chars().collect();
    let mut parts: Vec<String> = vec![String::new()];
    let (mut depth, mut i) = (0usize, 0);
    while i < chars.len() {
        match chars[i] {
            '\\' => {
                if let Some(last) = parts.last_mut() {
                    last.push('\\');
                    if let Some(&n) = chars.get(i + 1) {
                        last.push(n);
                    }
                }
                i += 2;
                continue;
            }
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(String::new());
                i += 1;
                continue;
            }
            _ => {}
        }
        if let Some(last) = parts.last_mut() {
            last.push(chars[i]);
        }
        i += 1;
    }
    if parts.len() > 1 {
        let mut alts: Vec<String> = Vec::new();
        for part in parts {
            let reduced = reduced_brace_words(&part).unwrap_or_else(|| vec![part]);
            for r in reduced {
                if !alts.contains(&r) {
                    alts.push(r);
                }
            }
        }
        return Some(alts);
    }
    let ends: Vec<&str> = inner.split("..").collect();
    if ends.len() != 2 && ends.len() != 3 {
        return None;
    }
    if ends[0].parse::<i64>().is_ok() && ends[1].parse::<i64>().is_ok() {
        let mut alts = vec![ends[0].to_string()];
        if ends[1] != ends[0] {
            alts.push(ends[1].to_string());
        }
        return Some(alts);
    }
    // An alphabetic sequence is at most 58 letters; one that is not read as
    // such is not a group (the shell does not expand it either).
    sequence_items(inner).ok().flatten()
}

/// [`redirect_target_candidates`] for the redirect arms of `detect_bash`, with
/// ONE deliberate exception to "never empty" (backlog 19d77004): a target
/// spelled `=word` found in program text proven to be Python data
/// ([`super::interpreter::ProgramTextSink::redirects_are_data`]) AND whose every
/// literal `>=` is Python operator syntax outside string literals
/// ([`super::interpreter::ProgramTextSink::equals_word_is_operator`]) AND whose
/// whole command line sends the python stage's output only to the terminal or a
/// chain of pure text filters ([`Ctx::python_output_is_filtered`], R79-1) yields
/// NO candidate. zsh equals expansion (`>=word` -> `/usr/bin/word`) is a SHELL
/// rule; there the `>=` is Python's comparison operator (or `>>=` augmented
/// assignment), so no path is written. A `>=word` inside a string literal keeps
/// its candidate, and so does any program whose output goes elsewhere: Python
/// may BUILD `>=word` at runtime (`'>'+'=ls'`, `chr(62)`), which is undecidable
/// to rule out, and print it for a shell to run. The program text is re-scanned
/// as shell only when it is kept (a non-final pipeline stage is not retired to
/// `pass`).
/// Every other target, and every `=word` outside such program text (a real
/// outer-shell `>=word`), goes through [`redirect_target_candidates`] unchanged.
pub(super) fn redirect_target_candidates_in(
    ctx: &Ctx<'_>,
    cmd: &str,
    seg_idx: Option<usize>,
    seg_cwds: &[CwdState],
    raw: String,
) -> Vec<String> {
    if raw.starts_with('=')
        && ctx.python_output_is_filtered
        && ctx
            .program_text_redirects
            .is_some_and(|s| s.redirects_are_data && s.equals_word_is_operator)
    {
        return Vec::new();
    }
    redirect_target_candidates(cmd, seg_idx, seg_cwds, raw)
}

fn redirect_target_candidates_one(
    cmd: &str,
    seg_idx: Option<usize>,
    seg_cwds: &[CwdState],
    raw: String,
) -> Vec<String> {
    // zsh equals expansion (ruling 2026-11-30): `> =word` writes the PATH
    // program `word`; judge the stand-in `/usr/bin/word` (a system directory).
    if let Some(name) = raw.strip_prefix('=').filter(|n| !n.is_empty()) {
        return vec![format!("/usr/bin/{name}")];
    }
    let resolved = seg_idx
        .and_then(|seg_idx| resolve_redirect_target_at(cmd, seg_idx, &raw))
        .unwrap_or_else(|| raw.clone());
    let unplaced = has_unresolvable_expansion(&resolved)
        || place_redirect_target(cmd, seg_idx, seg_cwds, resolved.clone()).is_err();
    if unplaced {
        use super::ast::targets::{resolve, Role};
        // The evaluator does not model every hook that rebinds a name
        // (`PS4` with `set -x`, `setopt posix_builtins` with a prefix
        // assignment, an alias body): on such a line its value is not
        // believed either (backlog f3301770).
        let modes = super::vars::shell_modes(cmd);
        if (!modes.alias || super::inert::alias_comes_only_from_source(cmd)) && !modes.posix {
            if let Some(paths) = resolve(&raw, Role::RedirectTarget) {
                return paths;
            }
        }
    }
    vec![resolved]
}

/// Split a redirect target into the single variable reference it BEGINS with
/// and the literal suffix that follows, when the word has exactly that shape.
///
/// `None` means "not that shape", which the caller treats as unresolvable —
/// never as "no suffix". The two are different answers and collapsing them
/// would hand the caller a path the shell will not produce.
///
/// What the suffix may be is deliberately narrow, because the value is
/// CONCATENATED onto a resolved path and anything the shell would further
/// transform makes that concatenation a different file:
///
/// * no `$` or backtick (via [`has_unresolvable_expansion`]) — a second
///   expansion is a second unknown, and resolving half of a two-unknown target
///   would answer about a path that does not exist;
/// * no quote character and no backslash — `"$P"'/x'` really does concatenate
///   in bash, but reading alternating quote runs is a second parser and this
///   function is not it, so the shape is refused rather than guessed at;
/// * no glob metacharacter (`*`, `?`, `[`) — a glob can name MANY files or
///   none, so there is no single path to hand the axes. `bash -c 'ls /etc/*'`
///   expanding to many words is the whole point of a glob; a verdict about one
///   of them would be a verdict about the wrong file.
///
/// The unbraced/braced distinction is not cosmetic and was measured rather than
/// assumed (`bash -c`, 2026-10-02):
///
/// ```text
/// P=/tmp; echo $Pfoo    -> (empty)    # a reference to `Pfoo`, NOT $P + "foo"
/// P=/tmp; echo $P_x     -> (empty)    # `_` continues the name too
/// P=/tmp; echo $P/foo   -> /tmp/foo
/// P=/tmp; echo $P.bak   -> /tmp.bak
/// P=/tmp; echo ${P}foo  -> /tmpfoo    # the braces end the name
/// ```
///
/// So for the unbraced form the name is the LONGEST identifier run after `$`,
/// which makes the suffix start with a non-identifier character by
/// construction — there is no separate rule to get wrong. For the braced form
/// the suffix may start with anything, including a letter.
pub(super) fn reference_with_literal_suffix(word: &str) -> Option<(String, String)> {
    // One level of double quoting, stripped the way `referenced_variable_name`
    // strips it: `"$P/x"` and `"$P"/x` expand identically, so both must reach
    // the same answer. An interior quote is refused above.
    if word.len() >= 2 && word.starts_with('"') && word.ends_with('"') {
        let mid = &word[1..word.len() - 1];
        if mid.contains('"') {
            return None;
        }
        return reference_with_literal_suffix(mid);
    }
    // `"$P"/x`: the reference is quoted and the suffix is not. Split at the
    // closing quote and let the recursive call above judge the quoted half.
    if let Some(rest) = word.strip_prefix('"') {
        let close = rest.find('"')?;
        let quoted_reference = &word[..close + 2];
        let suffix = &rest[close + 1..];
        let name = referenced_variable_name(quoted_reference)?;
        return literal_suffix(suffix).map(|sfx| (format!("${name}"), sfx));
    }
    let after = word.strip_prefix('$')?;
    if let Some(braced) = after.strip_prefix('{') {
        let close = braced.find('}')?;
        let name = &braced[..close];
        if !is_shell_identifier(name) {
            return None;
        }
        let suffix = &braced[close + 1..];
        return literal_suffix(suffix).map(|sfx| (format!("${{{name}}}"), sfx));
    }
    let end = after
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(after.len());
    let name = &after[..end];
    if !is_shell_identifier(name) {
        return None;
    }
    literal_suffix(&after[end..]).map(|sfx| (format!("${name}"), sfx))
}

/// The suffix, when it is text the shell will pass through unchanged.
///
/// An EMPTY suffix returns `None` on purpose: that is the whole-word case, and
/// [`resolve_redirect_target_at`] has already handled it with the raw token.
/// Returning `Some("")` here would send the same word down the suffix path with
/// a synthesised reference token, which is a second spelling of one case for no
/// gain.
///
/// A `..` COMPONENT is refused because concatenation cannot name the file the
/// write lands in. `..` is resolved by the KERNEL against the directory a
/// component REALLY is, not against the text, so one symlink before it makes the
/// lexical spelling point somewhere else entirely. Measured non-destructively
/// (`scratchpad/meas_kernel_dotdot.py`, 2026-10-02) with `proj/esc` a symlink to
/// `other/deep`:
///
/// ```text
/// printf WRITTEN > <base>/proj/esc/../victim.txt
///   lexical spelling names <base>/proj/victim.txt   -> UNTOUCHED
///   the write landed in    <base>/other/victim.txt  <- the physical parent
/// ```
///
/// And the gap that follows from it is live, in the LITERAL path, independent of
/// this function (`scratchpad/meas_symlink_dotdot.py`, same day, deployed 0.2.97
/// and this build agreeing):
///
/// ```text
/// esc -> /
/// : > <base>/proj/esc/../../etc/fstab   realpath /etc/fstab  -> Allow   <-- hole
/// : > <base>/proj/esc/etc/fstab         (no `..`)            -> Deny    <-- caught
/// ```
///
/// So `no_symlink_below` catches a symlink in the spelling but not a symlink
/// consumed by a following `..`, and resolving a `..` suffix would carry that
/// Allow onto the variable spelling, turning a Deny into an Allow on a command
/// that truncates `/etc/fstab` for real. That is the one direction this change
/// must never move, so the suffix stays unresolved and keeps the verdict the
/// unexpanded token already earns (backlog 3ca56588 tracks the literal-path
/// hole; when it is closed this refusal is worth revisiting).
///
/// What this paragraph said in its first draft was WRONG and is recorded here
/// because the wrong version is the more tempting one: it claimed "the
/// downstream axes compare paths without normalising it". They do normalise —
/// `scope::normalize_abs` collapses `..`, `SafeRoots::lexical_absolute` answers
/// `undetermined` on any residue, and a purely lexical `..` is judged
/// identically whether it is spelled literally or through a variable. The cost
/// of this refusal is therefore a genuine false positive, not a free win:
/// `P=<dir>/sub; : > $P/../out.log` stays Deny while the literal is Allow. That
/// is spelling-dependence in the STRICT direction, which §3 prefers to the
/// permissive one, and it is the whole of what is being traded away.
pub(super) fn literal_suffix(suffix: &str) -> Option<String> {
    if suffix.is_empty() {
        return None;
    }
    if has_unresolvable_expansion(suffix) {
        return None;
    }
    if suffix.contains(['"', '\'', '\\', '*', '?', '[']) {
        return None;
    }
    if suffix.split('/').any(|component| component == "..") {
        return None;
    }
    Some(suffix.to_string())
}

/// Pair every truncating-redirect target on the line with the index of the
/// segment it occurs in, so each occurrence is resolved against the bindings
/// that actually reach IT.
///
/// Resolving by token text alone is a fail-open, found by adversarial review
/// with bash evidence that both writes land:
///
///   P=<proj>/ok.log; echo a > "$P"; P=/etc/fstab; echo b > "$P"   -> Allow
///
/// Every occurrence of the same spelling received the FIRST occurrence's
/// answer, so a line that rebinds the name between two redirects had its
/// second redirect judged as the first one's file. A here-document BODY
/// supplies such a decoy first hit too (a body is data, not a redirect), so
/// the decoy need not even be a live command.
///
/// Returns `None` - meaning "resolve nothing on this line, keep the
/// pre-existing verdict for every target" - unless the per-segment scan
/// reproduces the line-level scan ([`line_targets`]) exactly, in
/// order.
/// The two scanners can disagree (segment splitting cuts on `&`, `|`, `;` and
/// newlines, which also delimit fd-dup syntax), and a per-segment scan that
/// dropped or reordered a target would hand an occurrence the wrong segment's
/// bindings - the very defect this function exists to close. Per CLAUDE.md
/// section 3, a scan that cannot be corroborated is not a permissive scan.
/// Pinned by tests/redirect_target_resolution.rs.
pub(super) fn redirect_target_occurrences(cmd: &str) -> Option<Vec<(usize, String)>> {
    target_occurrences_by(cmd, redirect_targets)
}

/// The APPEND-redirect twin of [`redirect_target_occurrences`], with the same
/// corroboration contract (`None` = the per-segment scan disagrees with the
/// line-level one, so resolve nothing).
///
/// a83802ad: the append path used to judge the RAW token only, so
/// `P=/etc/fstab; echo x >> $P` was Allowed while `> $P` on the same line was
/// denied by the system-directory axis — the defect class
/// [`resolve_redirect_target_at`] closed for truncation, left open on its twin.
pub(super) fn append_target_occurrences(cmd: &str) -> Option<Vec<(usize, String)>> {
    target_occurrences_by(cmd, append_redirect_targets)
}

/// The append-redirect targets of the whole line `cmd`, read by
/// [`line_targets`] (the `>>` axes iterate this list; the `>` axes iterate
/// `line_targets(cmd, redirect_targets)`).
pub(super) fn line_append_targets(cmd: &str) -> Vec<String> {
    line_targets(cmd, append_redirect_targets)
}

/// `scan` of the whole line `cmd`, with every here-document BODY segment
/// ([`here_document_layout`]) scanned on its own and every maximal run of
/// shell-text segments between bodies scanned as one text, in line order.
///
/// Why: `scan` tracks quotes, and a body is data in which an apostrophe
/// (`hook's`) is not a quote. Scanning the line in one pass let a body
/// apostrophe open a single-quoted span that ran past the delimiter line, so
/// every redirect AFTER the here-document was invisible to the line-level
/// list the `>` / `>>` axes iterate (measured 2026-11-18 on the deployed
/// 0.2.702: `cat > /tmp/x <<'EOF'` / `it's` / `EOF` / `echo x >
/// /etc/<sentinel>` answered Allow in main and subagent mode, while the
/// literal `echo x > /etc/<sentinel>` alone is a system-harm Deny), and the
/// line-level list no longer matched the per-segment one, so
/// [`target_occurrences_by`] resolved nothing on such a line (`S=<p>; cat >
/// $S/f <<'EOF'` / `the hook's` / `EOF` / … stayed the expansion Deny).
/// The segmenters already read a body this way ([`super::here_doc_body_spans`]):
/// each body line is a segment of its own, so a body segment scanned alone
/// is exactly what the per-segment scan reads, and a body `>` is still judged
/// as a redirect (the pre-existing conservative treatment of a body).
///
/// The shell-text runs are scanned exactly as the line was before, so the
/// corroboration of [`target_occurrences_by`] still compares two independent
/// readings of all shell text. When the segments cannot be mapped back onto
/// `cmd` ([`segment_spans`]) or no segment is body, the line is scanned in
/// one pass, as before.
pub(super) fn line_targets(cmd: &str, scan: fn(&str) -> Vec<String>) -> Vec<String> {
    let segs = split_segments_with_separators(cmd);
    let (is_body, _) = here_document_layout(&segs);
    if !is_body.iter().any(|&b| b) {
        return scan(cmd);
    }
    let Some(spans) = segment_spans(cmd, &segs) else {
        return scan(cmd);
    };
    let mut out = Vec::new();
    // Byte range of the current run of shell-text segments.
    let mut run: Option<(usize, usize)> = None;
    for (idx, &(start, end)) in spans.iter().enumerate() {
        if is_body.get(idx).copied().unwrap_or(false) {
            if let Some((s, e)) = run.take() {
                out.extend(scan(&cmd[s..e]));
            }
            out.extend(scan(&segs[idx].text));
        } else {
            run = Some(run.map_or((start, end), |(s, _)| (s, end)));
        }
    }
    if let Some((s, e)) = run {
        out.extend(scan(&cmd[s..e]));
    }
    out
}

pub(super) fn target_occurrences_by(
    cmd: &str,
    scan: fn(&str) -> Vec<String>,
) -> Option<Vec<(usize, String)>> {
    let line_level = line_targets(cmd, scan);
    let mut per_segment: Vec<(usize, String)> = Vec::new();
    for (seg_idx, seg) in split_segments_with_separators(cmd).iter().enumerate() {
        for target in scan(&seg.text) {
            per_segment.push((seg_idx, target));
        }
    }
    if per_segment.len() != line_level.len() {
        return None;
    }
    if per_segment
        .iter()
        .zip(line_level.iter())
        .any(|((_, a), b)| a != b)
    {
        return None;
    }
    Some(per_segment)
}

/// Where a redirect-adjacent token ends.
///
/// Used by BOTH scans inside [`redirect_targets`] — the fd-dup token scan
/// (`>&<tok>`) and the redirect *target* scan — because they must agree on the
/// token boundary. They did not: only the target scan stopped at `)`, so
/// `x=$(printf hi 2>&1)` yielded the fd token `1)` (not all digits, therefore
/// "not an fd dup") but the target `1`, and blastguard denied a command that
/// touches no file. Any terminator added here applies to both by construction.
///
/// `)` is a terminator because `$(cmd 2>/dev/null)` / `$(cmd 2>&1)` are the
/// universal idioms for redirecting inside a command substitution; the closing
/// paren is shell syntax, never part of the filename or the fd number.
pub(super) fn is_redirect_token_end(b: u8) -> bool {
    b.is_ascii_whitespace() || b == b';' || b == b'|' || b == b'&' || b == b'>' || b == b')'
}

/// End (exclusive) of the redirect word that starts at `start`: the first
/// unescaped [`is_redirect_token_end`] byte, or the end of the text.
///
/// An unquoted backslash escapes the next character (POSIX 2.2.1), so the
/// pair is part of the word and never ends it: in `>\)` the word is `\)` (the
/// file `)`), not `\` followed by a closing paren. Reading that `)` as a
/// terminator was backlog ebbd1074: the shell pass over a `perl -e` program
/// text read `<.\_>\)` as a truncating redirect onto a file named `\` and
/// denied a regex rewrite. Only the WORD's extent changes; whether a `>` is a
/// redirect at all is still decided by the caller's scan.
///
/// A quote inside the word quotes the terminators up to its close (POSIX
/// 2.2.2 / 2.2.3): in `> "a b"` the word is `"a b"` (the file `a b`), not
/// `"a` followed by a stray `b"` whose quote then reads the rest of the line
/// as quoted. Inside `"…"` a backslash still escapes the next byte; inside
/// `'…'` nothing does. An UNCLOSED quote extends the word to the end of the
/// text: the shell would not end the word there either, and the caller's
/// dequoting ([`dequoted_redirect_word`]) answers `Undetermined` for it.
///
/// Slicing callers stay on char boundaries: the loop only stops on an ASCII
/// terminator, after an ASCII quote, or at the end, so stepping into a
/// multi-byte character just continues over its continuation bytes.
pub(super) fn redirect_word_end(bytes: &[u8], start: usize) -> usize {
    let mut j = start;
    while j < bytes.len() {
        match bytes[j] {
            b'\\' if j + 1 < bytes.len() => {
                j += 2;
                continue;
            }
            b'\'' => {
                j += 1;
                while j < bytes.len() && bytes[j] != b'\'' {
                    j += 1;
                }
                j = (j + 1).min(bytes.len());
                continue;
            }
            b'"' => {
                j += 1;
                while j < bytes.len() && bytes[j] != b'"' {
                    j += if bytes[j] == b'\\' && j + 1 < bytes.len() {
                        2
                    } else {
                        1
                    };
                }
                j = (j + 1).min(bytes.len());
                continue;
            }
            b if is_redirect_token_end(b) => break,
            _ => j += 1,
        }
    }
    j
}

/// Step over the blanks between a redirect operator and its word, starting at
/// `j`. Only the shell's blanks (space, tab) are crossed, NEVER a newline:
/// a redirect word cannot sit on the next line (`echo x >` + newline +
/// `f` is a syntax error in bash and zsh, so nothing is opened).
///
/// Crossing the newline was backlog 0fccf1eb: a here-document body line
/// ending in `>` (`Co-Authored-By: A <n@a.com>`) followed by the closing
/// delimiter line was read as the redirect `> EOF`, and on a line with an
/// earlier `cd` the per-segment scan (which splits at that newline) could not
/// corroborate it, so the bogus target was reported as unplaceable.
pub(super) fn skip_redirect_word_gap(bytes: &[u8], mut j: usize) -> usize {
    while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
        j += 1;
    }
    j
}

/// True when the redirect word `bytes[start..end]` is empty because the line
/// ends right there (a newline, or the end of the text). That `>` names no
/// file: it is either here-document / quoted data or a shell syntax error, and
/// in neither case does the shell open anything. Any other empty word (`> ;`,
/// `> |`, `>\r`) keeps the empty target it always produced.
pub(super) fn redirect_word_missing_at_line_end(bytes: &[u8], start: usize, end: usize) -> bool {
    start == end && bytes.get(end).is_none_or(|b| *b == b'\n')
}

/// Every single `>` truncating-redirect target on the line, in order, outside
/// quotes. Skips `>>`, `&>>`, `>&<digit>` (fd dup), quoted `>`, Rust
/// arrows (`->`) and angle-bracket placeholders (`<value>`); catches every
/// explicit-fd truncating form (`2>f`, `0>f`, `3>f`, `1>f`) and the
/// truncating `>&<filename>` mirror of `&>`. Scanning the *whole* line (rather
/// than pre-split segments) keeps the fd-dup context (`2>&1`, `>&2`) intact
/// while still catching a truncating redirect in any later segment.
pub(super) fn redirect_targets(seg: &str) -> Vec<String> {
    let bytes = seg.as_bytes();
    let (mut in_s, mut in_d) = (false, false);
    let mut targets = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\'' && !in_d {
            in_s = !in_s;
            i += 1;
            continue;
        }
        if c == b'"' && !in_s {
            in_d = !in_d;
            i += 1;
            continue;
        }
        // An escaped quote/backslash (`\"`, `\\`) is one literal character
        // and changes no quote state (backlog bfbb50ac).
        if quote_escape_byte_pair(bytes, i, in_s, in_d) {
            i += 2;
            continue;
        }
        if c == b'>' && !in_s && !in_d {
            let prev = if i > 0 { bytes[i - 1] } else { 0 };
            let next = *bytes.get(i + 1).unwrap_or(&0);
            // BG-2 (fail-open regression, fixed): explicit-fd redirects whose fd
            // is NOT stdout (`2>file`, `0>file`, `3>file`, `11>file`) used to be
            // skipped outright. That is WRONG — `N>file` truncates `file` for
            // EVERY fd N, exactly like bare `>file`; only the fd the program
            // writes through differs, not the effect on the target. Skipping them
            // let `shred --help 2> /some/path` and `echo x 2> /some/path` through.
            // There is deliberately no fd-based skip left here: `2>&1` / `>&2`
            // (fd DUP, no file touched) and `2>/dev/null` are still allowed, but
            // via the `fd_dup_amp` clause and `redirect_target_is_safe`
            // respectively — i.e. by what the redirect DOES, not by which fd
            // number precedes the `>`.
            //
            // `>&<target>` is an fd DUPLICATION / fd-CLOSE (safe to skip) ONLY
            // when the ENTIRE target token is all ASCII digits (`>&2`, `>&1`,
            // `>&02`, `1>&2`) or the fd-close `-` (`>&-`, bash touches no file).
            // A target that merely STARTS with a digit but contains ANY
            // non-digit (`>&2x`, `>&2.txt`, `>&10.log`) is a FILENAME — the
            // bash MIRROR of `&>` — and truncates BOTH stdout and stderr into
            // that file, so it must NOT be skipped. Scan the FULL token after
            // `&` (the WHOLE token, not just its first byte) and require it
            // to terminate at whitespace / a
            // command terminator / end-of-token.
            let fd_dup_amp = next == b'&' && {
                let tstart = i + 2;
                // Same word scan as the target scan below — see
                // `redirect_word_end`. The two MUST agree: when this
                // scan ran longer than that one, `2>&1)` produced the
                // fd token `1)` (not all-digits, so "not a dup") while the
                // target scan produced the filename `1`, and a command
                // that only dups a file descriptor was denied.
                let k = redirect_word_end(bytes, tstart);
                let tok = &bytes[tstart..k];
                // All-digit fd number (>=1 digit) => dup; bare `-` => fd close.
                (!tok.is_empty() && tok.iter().all(u8::is_ascii_digit)) || tok == b"-"
            };
            // Skip append `>>`, fd dup forms, and stderr/other-fd forms.
            // NOTE: `&>` (prev == `&`, single `>`) is NOT an fd-dup form — it is
            // the combined stdout+stderr TRUNCATING redirect (`echo x &> f` /
            // `&>f`), so it must fall through and be read as a real truncating
            // target. Only the APPEND form `&>>` (caught here by `next == b'>'`)
            // is non-truncating and stays skipped. (`2>&1`, `>&2` are still
            // skipped via the `fd_dup_amp` fd-dup clause.)
            if next == b'>' || prev == b'>' || fd_dup_amp {
                i += 1;
                continue;
            }
            // Not a redirect: the second char of a Rust return-type arrow `->`.
            if prev == b'-' {
                i += 1;
                continue;
            }
            // Not a redirect: the close of an angle-bracket identifier
            // placeholder like `<value>` / `<id>` / `<RID>` — a `>` reached by
            // scanning back over identifier chars to an opening `<`.
            if is_angle_placeholder_close(bytes, i) {
                i += 1;
                continue;
            }
            // Single truncating redirect — read the target token.
            // Byte-scan the target token. Only ASCII bytes are treated as
            // whitespace/delimiters: ASCII bytes are always UTF-8 char
            // boundaries, so `seg[start..j]` never slices inside a multi-byte
            // char. (Casting a continuation byte `as char` could read as
            // U+00A0 no-break-space and break mid-character → panic.)
            let mut j = i + 1;
            // `>&<filename>` (the `&>` mirror): the `&` immediately follows `>`.
            // Step over it so we read the FILENAME target, not an empty token.
            // (`>&<digit>` fd DUPs were already skipped above via `fd_dup_amp`.)
            j += words::operator_modifier_len(bytes, j);
            j = skip_redirect_word_gap(bytes, j);
            let start = j;
            j = redirect_word_end(bytes, start);
            let tok = &seg[start..j];
            // A bare `-` target is an fd CLOSE (`>&-` / `>& -`), not a file —
            // bash touches no file, so it is non-destructive.
            //
            // An EMPTY word at a line end (`x>` + newline, or `x>` at the end
            // of the text) is no redirect either: see `skip_redirect_word_gap`.
            if tok != "-" && !redirect_word_missing_at_line_end(bytes, start, j) {
                targets.push(tok.to_string());
                // zsh `>!` clobber: the real target follows the `!`.
                if let Some((real, end)) = words::clobber_bang_target(seg, bytes, start, j) {
                    targets.push(real);
                    j = end;
                }
            }
            i = j;
            continue;
        }
        i += 1;
    }
    targets
}

/// Every APPEND redirect target on the line (`>> f`, `&>> f`), in order,
/// outside quotes. The exact complement of [`redirect_targets`], which skips
/// these because appending does not truncate.
///
/// Callers must NOT treat a hit as destructive on its own — an append is
/// non-truncating and stays allowed for ordinary targets. It exists so that a
/// PROTECTED target (a settings/hook/policy file) is still reachable by the
/// gate: smuggling one extra line into `.githooks/pre-commit` needs no
/// truncation at all.
pub(super) fn append_redirect_targets(seg: &str) -> Vec<String> {
    let bytes = seg.as_bytes();
    let (mut in_s, mut in_d) = (false, false);
    let mut targets = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\'' && !in_d {
            in_s = !in_s;
            i += 1;
            continue;
        }
        if c == b'"' && !in_s {
            in_d = !in_d;
            i += 1;
            continue;
        }
        // Same escape rule as `redirect_targets` (backlog bfbb50ac).
        if quote_escape_byte_pair(bytes, i, in_s, in_d) {
            i += 2;
            continue;
        }
        if c == b'>' && !in_s && !in_d && bytes.get(i + 1) == Some(&b'>') {
            // Same target-token scan as `redirect_targets`: ASCII-only
            // delimiters, so `seg[start..j]` never splits a multi-byte char.
            let start =
                skip_redirect_word_gap(bytes, i + 2 + words::operator_modifier_len(bytes, i + 2));
            let j = redirect_word_end(bytes, start);
            let mut j = j;
            if start < j {
                targets.push(seg[start..j].to_string());
                // zsh `>>!` clobber: the real target follows the `!`.
                if let Some((real, end)) = words::clobber_bang_target(seg, bytes, start, j) {
                    targets.push(real);
                    j = end;
                }
            }
            i = j.max(i + 2);
            continue;
        }
        i += 1;
    }
    targets
}

/// True when the `>` at `bytes[gt]` closes an angle-bracket identifier
/// placeholder like `<value>` / `<id>` / `<RID>` / `<run-id>`: scan back over
/// identifier chars (`[A-Za-z0-9_-]`, at least one, plus any non-ASCII UTF-8
/// byte so non-English placeholders like `<同一key>` / `<セッションID>` are
/// recognized too) and find an opening `<`. Such prose is a placeholder token,
/// not a truncating redirect target. Hyphens are included because kebab-case
/// placeholders (`<run-id>`, `<session-id>`, `<pdo-unit-id>`) are pervasive in
/// this repo's prose; allowing them (and non-ASCII bytes) only matches when a
/// real opening `<` is found, so genuine redirects like `foo-bar>file` (no
/// preceding `<`) are still detected. Every byte `>= 0x80` is either a
/// multi-byte UTF-8 lead byte or a continuation byte (never a bare ASCII
/// delimiter like `<`/whitespace/`;`), so treating them all as
/// identifier-continuing never runs past a real `<` or swallows a delimiter —
/// `bytes` comes from a `&str` so this scan never lands mid-character.
pub(super) fn is_angle_placeholder_close(bytes: &[u8], gt: usize) -> bool {
    let mut k = gt;
    while k > 0
        && (bytes[k - 1].is_ascii_alphanumeric()
            || bytes[k - 1] == b'_'
            || bytes[k - 1] == b'-'
            || bytes[k - 1] >= 0x80)
    {
        k -= 1;
    }
    // Require ≥1 identifier char between the `<` and the `>`.
    k < gt && k > 0 && bytes[k - 1] == b'<'
}

#[cfg(test)]
mod brace_reduce_tests {
    use super::reduced_brace_words;

    #[test]
    fn a_comma_group_keeps_every_alternative_in_its_position() {
        let w = reduced_brace_words("/{etc,x}/{1..100}").unwrap();
        assert!(w.contains(&"/etc/1".to_string()) && w.contains(&"/x/1".to_string()));
        assert!(w.len() <= 4);
    }

    #[test]
    fn a_numeric_run_is_two_ends_and_never_empty_below_the_top_component() {
        let w = reduced_brace_words("~/work/{1..100}.txt").unwrap();
        assert_eq!(w, ["~/work/1.txt", "~/work/100.txt"]);
    }

    #[test]
    fn a_numeric_run_in_the_top_component_is_never_judged_as_empty() {
        let w = reduced_brace_words("/{1..100}etc/x").unwrap();
        assert!(!w.contains(&"/etc/x".to_string()), "{w:?}");
        assert_eq!(w, ["/1etc/x", "/100etc/x"]);
    }

    #[test]
    fn an_escaped_or_quoted_brace_is_not_expanded() {
        assert!(super::expand_redirect_braces("~/\\{1..100}").unwrap().len() == 1);
        assert!(super::expand_redirect_braces("~/'{1..100}'").unwrap().len() == 1);
        assert!(
            super::expand_redirect_braces("~/\"{1..100}\"")
                .unwrap()
                .len()
                == 1
        );
        assert!(super::expand_redirect_braces("~/{1..100}").is_err());
    }

    #[test]
    fn a_large_product_is_judged_per_group_not_dropped() {
        let w = reduced_brace_words("/{etc,x}/{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}").unwrap();
        assert!(w.iter().any(|s| s.starts_with("/etc/")));
        assert!(w.len() < 20);
    }

    #[test]
    fn a_word_without_a_group_is_not_read() {
        assert!(reduced_brace_words("${HOME}/x").is_none());
    }
}
