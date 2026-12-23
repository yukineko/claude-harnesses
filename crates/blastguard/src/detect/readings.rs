use super::ast::targets;
use super::function_calls::function_call_reading;
use super::payload::function_shadow::Functions;
use super::shell_lex::{
    bash32_lexed_reading, line_continuation_reading, shell_lexed_reading, Bash32Lexed, ShellLexed,
};
use super::substitution::{
    assuming_comment_hides_quotes, under_bash32_reading, under_bash32_reading_diverged,
};
use super::{
    detect_bash, Ctx, Decision, SafeRoots, VerdictAcc, ANALYSIS_BUDGET, MAX_ANALYSIS_NODES,
};
use crate::facts::analysis_limit::class as al;

mod git_env_range;
mod git_line_words;
mod static_bindings;

/// The top-level Bash analysis: [`detect_bash`] under the modern reading and,
/// when the command could be parsed differently by macOS `/bin/bash` 3.2 /
/// `/bin/sh`, again under [`under_bash32_reading`], the MOST restrictive
/// verdict winning (`Deny > Ask > Allow`, via [`VerdictAcc`]).
///
/// The two readings differ for a here-document inside a command substitution
/// (bash 3.2 reads the body as command text, so a `)` in it can close the
/// substitution and run what follows), so the second pass runs only when the
/// text holds `<<` together with `$(` or a backtick. Where bash 3.2 provably
/// closes a substitution elsewhere, the second pass analyses that parse. Where
/// bash 3.2 provably runs out of input (a syntax error: that command and
/// everything after it never run), it analyses the modern end again, which is
/// no less than the first pass. Where the bash 3.2 parse is not modelled, the
/// answer is at least Ask: "cannot determine" is never folded into Allow.
///
/// A third pass (backlog e2b9ffb1) judges the SHELL-LEXED spelling of the
/// text — `#` comments removed, backslash-escaped quotes spelt `_` — whenever
/// it differs from the text, because the splitters track quotes without
/// knowing comments (and the other line-level quote trackers know neither
/// comments nor escapes), and a quote in a comment or an escaped quote hid
/// the next line from them. The same pass spells the literal `'`/`"` of
/// an UNQUOTED here-document body `_` and lexes its `$(...)`/backtick spans as
/// the live code they are, so a stray quote in such a body no longer hides a
/// later substitution (backlog 5916d385); an unquoted body whose expansion the
/// lexer does not model is Ask. See [`shell_lexed_reading`].
///
/// A further pass (backlog 040b959b) judges [`line_continuation_reading`] —
/// the text with only its line continuations (backslash-newline) removed where
/// the shell removes them — whenever it differs from the text: every splitter
/// splits at the newline of such a pair, which hid a command word or operand
/// cut in two by it. The shell-lexed pass above removes them too, but it also
/// re-spells escaped quotes, which a backslash-escaped program operand needs
/// intact. Undetermined is Ask.
///
/// A fourth pass (backlog 089bedd4) does the same for the bash 3.2 reading:
/// where bash 3.2 closes a substitution early at a here-document body `)`,
/// the text after that close is top-level code, and the naive trackers again
/// read a quote in its comment (or an escaped quote) as opening a span that
/// hid the next line. [`bash32_lexed_reading`] spells the command the way
/// bash 3.2 tokenises it, and that text is judged under
/// [`under_bash32_reading`] too; a shape that lexer does not model is Ask.
///
/// A further pass (backlog bdce0261) judges [`function_call_reading`] — the
/// text with every call of a function defined on the line replaced by that
/// function's body at the call site, where bash expands it with the variables
/// in effect at the CALL (the plain reading judges a body, if at all, with the
/// variables of its DEFINITION). Undetermined is Ask.
///
/// When either bash 3.2 pass is undetermined, the answer is at least Ask, and
/// both passes run once more under a candidate parse of the unmodelled
/// comment-with-quote shape ([`bash32_comment_candidate`], issue #1614): a
/// Deny there is returned, anything else leaves the Ask standing.
///
/// D4: each pass starts from a full per-command node budget, so a later
/// reading cannot be starved by an earlier one; budget exhaustion in any pass
/// is that pass's own Ask.
///
/// Every pass runs with the AST index of the (statically resolved) text
/// active ([`targets::with_index`], task `migrate-path`): the path-resolution
/// rules judge a target their string reading cannot place on the values the
/// AST evaluator proved it names. A bash 3.2 pass whose parse differs from
/// the modern one, and the comment-hides-quotes candidate, run without it
/// ([`bash32_pass`]).
///
/// The verdict of all those (legacy) readings is then raised by the Table B.5
/// layer (stage S4, [`super::ast::b5::raise`]): `max(B.5, legacy)`, never
/// lower than the legacy verdict.
///
/// Stage S5 ([`super::ast::s5::prepare`]) runs first: every inline Python
/// program is parsed and its effects judged by this function on their shell
/// spelling (that verdict is folded in like the others), and the legacy
/// readings judge a text in which each program the parser read as Known is
/// `pass` — so they no longer read its string literals as commands. A program
/// the parser cannot read keeps its legacy readings.
///
/// Each call also narrows whether nothing on the derivation chain so far can
/// change what the names a determined producer pipeline uses run
/// ([`chain_names_fixed`], backlog 40dc52c0): the OUTERMOST call (the user's
/// line) sets it to `resolution_fixed(c)`; a re-entry on derived text (the
/// b5 / S5 `judge` re-entries) to the enclosing value AND `resolution_fixed`
/// of its own text, restored on return. Derived text only ever narrows it, so
/// a middle layer that rebinds a name (`bash -c 'PATH=…; bash -c "…"'`)
/// disables static resolution for every layer below it.
pub(super) fn detect_bash_every_reading(c: &str, scope: &SafeRoots) -> Decision {
    struct Restore(Option<bool>, Option<bool>, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            CHAIN_NAMES_FIXED.with(|t| t.set(self.0));
            CHAIN_NAMES_FIXED_BUT_ONE_EVAL.with(|t| t.set(self.1));
            TOP_LEVEL_LINE.with(|t| t.set(self.2));
        }
    }
    let outer = CHAIN_NAMES_FIXED.with(std::cell::Cell::get);
    let outer_but_one_eval = CHAIN_NAMES_FIXED_BUT_ONE_EVAL.with(std::cell::Cell::get);
    // Only the outermost detection judges the user's line; every re-entry
    // (a `-c` / stdin body, a derived text) is a body.
    // The per-command node total (b37bc26c): installed by the outermost
    // detection only, cleared when it ends.
    let _command_nodes = super::budget::CommandNodesGuard::install();
    let top_before = TOP_LEVEL_LINE.with(|t| t.replace(outer.is_none()));
    let _restore = Restore(outer, outer_but_one_eval, top_before);
    let enclosing = outer.unwrap_or(true);
    let fixed = enclosing && super::payload::determined_output::resolution_fixed(c);
    CHAIN_NAMES_FIXED.with(|t| t.set(Some(fixed)));
    // The enclosing chain is the STRICT value: an `eval` in an enclosing text
    // still turns this off; only `c`'s own single `eval` is let through.
    let fixed_but_one_eval =
        enclosing && super::payload::determined_output::resolution_fixed_but_one_eval(c);
    CHAIN_NAMES_FIXED_BUT_ONE_EVAL.with(|t| t.set(Some(fixed_but_one_eval)));
    // The shell functions the chain may define (backlogs 1e9da081 /
    // f06ecb05): the enclosing value WIDENED by `c`'s own definitions,
    // restored on return like `CHAIN_NAMES_FIXED`.
    struct RestoreFunctions(Option<Functions>);
    impl Drop for RestoreFunctions {
        fn drop(&mut self) {
            let prev = self.0.take();
            CHAIN_FUNCTIONS.with(|t| *t.borrow_mut() = prev);
        }
    }
    let outer_functions = CHAIN_FUNCTIONS.with(|t| t.borrow().clone());
    let own = super::payload::function_shadow::defined_functions(c);
    let chain = outer_functions
        .as_ref()
        .map_or_else(|| own.clone(), |o| o.union(&own));
    let _restore_functions = RestoreFunctions(outer_functions);
    CHAIN_FUNCTIONS.with(|t| *t.borrow_mut() = Some(chain));
    // User ruling 2026-11-19 ①: the AST evaluator holds the hook's cwd (the
    // payload cwd) as a known value, so a relative `cd` is resolved.
    super::ast::with_hook_dir(scope.session_cwd(), || every_reading_scoped(c, scope))
}

thread_local! {
    /// The call-time texts [`every_reading_on_line`] is currently reading
    /// (outermost first); see backlog af3b6c57.
    static INLINED_TEXTS: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// `Some(v)` while a Bash detection runs on this thread: `v` is
    /// [`super::payload::determined_output::resolution_fixed`] of the user's
    /// top-level line AND of every derived text [`detect_bash_every_reading`]
    /// was re-entered on around the current call.
    static CHAIN_NAMES_FIXED: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
    /// Like `CHAIN_NAMES_FIXED`, but the innermost text (the current call's)
    /// is read with
    /// [`super::payload::determined_output::resolution_fixed_but_one_eval`]
    /// (the enclosing texts still with `resolution_fixed`). Backlog d766b5fe.
    static CHAIN_NAMES_FIXED_BUT_ONE_EVAL: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
    /// `Some(f)` while a Bash detection runs on this thread: `f` is the union
    /// of [`super::payload::function_shadow::defined_functions`] of the
    /// user's top-level line and of every derived text
    /// [`detect_bash_every_reading`] was re-entered on around the current call.
    static CHAIN_FUNCTIONS: std::cell::RefCell<Option<Functions>> =
        const { std::cell::RefCell::new(None) };
    /// True while the OUTERMOST Bash detection runs (the user's line). False
    /// outside a detection and inside every re-entry (a body).
    static TOP_LEVEL_LINE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The shell functions the user's top-level line and every enclosing derived
/// text may define, as widened by [`detect_bash_every_reading`] (backlogs
/// 1e9da081 / f06ecb05). Read by [`super::Ctx::new`].
///
/// Outside a Bash detection (a `Ctx` built for Write / Edit, a unit test)
/// there is no enclosing line, so none: that is the observed state, not a
/// default. The text such a `Ctx` judges still reaches the stdin-program
/// reader only through `detect_bash`, which adds that text's own definitions
/// ([`super::Ctx::functions_widened_by`]).
pub(in crate::detect) fn chain_functions() -> Functions {
    CHAIN_FUNCTIONS
        .with(|t| t.borrow().clone())
        .unwrap_or_else(Functions::none)
}

/// Whether a bare exec wrapper on `c` may be read as the producer it runs
/// (`b5::producer_output`, and the legacy stdin reading's Ask in
/// `payload/upstream_stage.rs`): `c` is the user's top-level line
/// ([`TOP_LEVEL_LINE`]) and that line is one bare-wrapper pipeline
/// ([`super::ast::b5::bare_wrapper_pipeline`]). Outside a detection, or in a
/// body, it is `false` (the restrictive reading).
pub(in crate::detect) fn bare_wrappers_as_written(c: &str) -> bool {
    TOP_LEVEL_LINE.with(std::cell::Cell::get) && super::ast::b5::bare_wrapper_pipeline(c)
}

/// Whether the user's top-level line and every enclosing derived text leave
/// `echo` / `seq` / `cat` / `sort` unrebound (no function definition, no
/// assignment, only allowlisted commands), as narrowed by
/// [`detect_bash_every_reading`]. Outside a Bash detection (a `Ctx` built for
/// Write / Edit, a unit test) it is `false`: no line was read, so nothing is
/// shown to be fixed. Read by [`super::Ctx::new`] and by the Table B.5 layer.
pub(in crate::detect) fn chain_names_fixed() -> bool {
    CHAIN_NAMES_FIXED
        .with(std::cell::Cell::get)
        .unwrap_or(false)
}

/// [`chain_names_fixed`], except that the current text may hold ONE bare
/// `eval` (`determined_output::resolution_fixed_but_one_eval`); every
/// enclosing text is still read strictly. Read only by the Table B.5 `eval W`
/// reading (backlog d766b5fe). `false` outside a Bash detection.
pub(in crate::detect) fn chain_names_fixed_but_one_eval() -> bool {
    CHAIN_NAMES_FIXED_BUT_ONE_EVAL
        .with(std::cell::Cell::get)
        .unwrap_or(false)
}

fn every_reading_scoped(c: &str, scope: &SafeRoots) -> Decision {
    // Whether a glob on this line may match dot-names (`shopt -s dotglob`,
    // `setopt globdots`, …) is read once, from the outermost line, for every
    // layer and nested reading below (`ast::judge::dot_match`).
    super::ast::with_line_dot_match(c, || every_reading_on_line(c, scope))
}

fn every_reading_on_line(c: &str, scope: &SafeRoots) -> Decision {
    let judged = every_reading_on_resolved_pair(c, scope);
    if judged.is_system_harm() {
        return judged;
    }
    // The call-time reading of the line AS WRITTEN. The bindings resolved below
    // are the ones in force where the text stands, so a function body written
    // before `L=/etc/hosts` was read with the earlier `L=a` and the call
    // (`L=a; f() { echo x > $L; }; L=/etc/hosts; f`) judged what the body said,
    // not what the call runs. Each call is inlined at its call site from the
    // unresolved text and that text gets its own bindings resolved.
    if let ShellLexed::Text(inlined) = function_call_reading(c) {
        if inlined != c {
            // Backlog af3b6c57: a call inside a command substitution is not
            // replaced (the definition in the substitution stays), so reading
            // the inlined text inlines the same call again and the text grows
            // by one prefix per round, forever (each round refills the budget
            // below). The inlining is complete in one pass, so a text this very
            // reading produced is not inlined again: it is judged as it stands
            // (`judged`), and it is already the call-time reading of the line.
            let produced_here = INLINED_TEXTS.with(|s| s.borrow().iter().any(|t| t == c));
            if produced_here {
                return judged;
            }
            INLINED_TEXTS.with(|s| s.borrow_mut().push(inlined.clone()));
            struct Pop;
            impl Drop for Pop {
                fn drop(&mut self) {
                    INLINED_TEXTS.with(|s| {
                        s.borrow_mut().pop();
                    });
                }
            }
            let _pop = Pop;
            ANALYSIS_BUDGET.with(|b| b.set(MAX_ANALYSIS_NODES));
            let at_call = detect_bash_every_reading(&inlined, scope);
            // The call-time reading goes first: it is the one that knows the
            // values a call sees, so on a tie it is the verdict.
            return super::stronger(at_call, judged);
        }
    }
    judged
}

/// [`every_reading_on_resolved_line`], read twice when the only verdict it gives is the brace
/// expansion refusal. That refusal is the form alone (`analysis-limit-brace-expansion`; a complex
/// form with no danger is Allow, ruling 2026-12-11), and returning it at once hid the layers
/// below it, which read the same line's expanded words (`for i in /etc/{a,b}; do touch $i; done`
/// is `touch /etc/a` and `touch /etc/b`). The second reading leaves that refusal out, so the
/// layers that judge what the words write get their say; when they find nothing the refusal
/// stands as before.
fn is_brace_refusal(d: &Decision) -> bool {
    matches!(d, Decision::Deny(r) if r.starts_with(BRACE_REFUSAL_PREFIX))
}

/// The start of the reason of `analysis-limit-brace-expansion` (rules/analysis_limit.toml).
const BRACE_REFUSAL_PREFIX: &str = "unquoted brace expansion (";

/// True when the line is one command that only writes a QUOTED here-document body to a file
/// (`cat > f <<'EOF' ... EOF`) and nothing else on the line sources or runs it: the body is data
/// as far as this line goes, so the brace readings below leave it alone (they judge what the
/// line's own words write, not text a later command might run).
fn only_writes_quoted_here_document(c: &str) -> bool {
    let view = super::heredoc::redirect_view_without_quoted_here_document_body(c);
    if view.as_ref() == c {
        return false;
    }
    // What is left is the opener line and the terminator line(s): one word each, no command.
    let mut lines = view.trim().lines();
    let opener = lines.next().unwrap_or("");
    !opener.is_empty()
        && !opener.contains([';', '&', '|', '`', '$', '(', ')'])
        && lines
            .all(|l| !l.is_empty() && l.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_'))
}

fn every_reading_on_resolved_pair(c: &str, scope: &SafeRoots) -> Decision {
    let first = every_reading_on_resolved_line(c, scope, false);
    if !is_brace_refusal(&first) {
        return first;
    }
    if only_writes_quoted_here_document(c) {
        return first;
    }
    let rest = every_reading_on_resolved_line(c, scope, true);
    if rest.is_blocking() {
        return rest;
    }
    // The words the shell makes of the braces, judged as if written out.
    if let Some(expanded) = super::brace_words::expand_line(c) {
        if expanded != c {
            ANALYSIS_BUDGET.with(|b| b.set(MAX_ANALYSIS_NODES));
            let written_out = detect_bash_every_reading(&expanded, scope);
            if written_out.is_blocking() {
                return written_out;
            }
        }
    }
    first
}

fn every_reading_on_resolved_line(
    c: &str,
    scope: &SafeRoots,
    skip_brace_refusal: bool,
) -> Decision {
    // Backlog 3a950c6c / 5ef2d51f: every reading below — and every rule inside
    // each — judges the text with the line's own literal bindings already
    // resolved (`W=/x; sed -i … $W/f` is judged as `sed -i … /x/f`). One
    // resolver, run once, before anything else; see `static_bindings`.
    let resolved = static_bindings::resolve_static_bindings(c, scope.home_real());
    // Backlog 5ab1661f (ruling 2026-11-30): the git-environment / git-config
    // range rows. A Deny from them is final; they never lower anything.
    let probe = |t: &str| -> Option<String> {
        let d = detect_bash_every_reading(t, scope);
        if !d.is_blocking() {
            return None;
        }
        Some(match d.hardened() {
            Decision::Deny(r) | Decision::Ask(r) => r,
            Decision::Allow => String::from("probe resolved to Allow after being blocking"),
        })
    };
    if let Some(deny) = git_env_range::range_deny(&resolved, scope, &probe) {
        return deny;
    }
    // Git environment an earlier statement exported, written in front of the
    // later `git` commands (`export GIT_WORK_TREE=/etc; git rm` is judged as
    // `GIT_WORK_TREE=/etc git rm`; backlog badf720d).
    let injected = static_bindings::inject_exported_git_env(&resolved);
    // `git --work-tree={a,b}` / `--work-tree /et?` as the one value git gets,
    // and what an earlier `git config` of the line sets as options of the
    // later git commands (`git config alias.hh 'reset --hard'; git hh`).
    let injected = git_line_words::normalize_work_tree_options(&injected);
    let (injected, config_ask) = git_line_words::apply_same_line_config(&injected);
    let c: &str = &injected;
    let judge = |text: &str| detect_bash_every_reading(text, scope);
    // Stage S5 (user rulings 2026-11-17): every inline Python program is read
    // with a real parser and its effects are judged by this same detector on
    // their shell spelling. A program the parser reads as Known is retired
    // from the legacy string readings (they judge `s5.neutral`, where it is
    // `pass`); an Undetermined one keeps them, raise-only.
    let s5 = super::ast::s5::prepare(c, &judge);
    let legacy_text: &str = s5.neutral.as_deref().unwrap_or(c);
    let legacy = targets::with_index(legacy_text, || every_reading(legacy_text, scope));
    // Stage S3b (user ruling 2026-11-18): the AST judge for the commands with
    // a SUBSET.md Table B B.1 row — an unlisted option or an operand the
    // evaluator cannot resolve is Ask (main) / Deny (subagent). Raise-only:
    // a legacy Deny is kept, a legacy Ask keeps its reason, and the judge
    // never lowers the legacy verdict.
    let mut acc = VerdictAcc::default();
    if let Some((config, sub)) = config_ask {
        let mut facts = crate::facts::analysis_limit::AnalysisLimitFacts::new(al::GIT_CONFIG_ALIAS);
        facts.config = config;
        facts.sub = sub;
        if let Some(deny) = acc.record(super::analysis_call::judge(&facts)) {
            return deny;
        }
    }
    let brace_refusal = skip_brace_refusal && is_brace_refusal(&legacy);
    if !brace_refusal {
        // A legacy Deny that is not system harm (the bare-`su` privilege rule)
        // is not kept by the mission filter, so it would end the line as Allow
        // before the B.5 layer ever read the piped stdin (review 5d1b R5-1):
        // the layer's system-harm Deny, which the filter keeps, wins.
        if legacy.is_deny() && !legacy.is_system_harm() {
            let b5 = super::ast::b5::raise(
                Decision::Allow,
                c,
                &super::ast::b5::Probes {
                    judge: &judge,
                    scope,
                    wrappers_bare: bare_wrappers_as_written(c),
                },
            );
            if b5.is_deny() && b5.is_system_harm() {
                return b5;
            }
        }
        if let Some(deny) = acc.record(legacy) {
            return deny;
        }
    }
    if let Some(deny) = acc.record(s5.verdict) {
        return deny;
    }
    // The AST layers read one word per target, so a brace list is judged as the
    // words the shell expands it to (`cp a sub/{x,y}.rs` is `cp a sub/x.rs
    // sub/y.rs`); an expansion past the bound keeps the line as written (Ask).
    let braced = super::brace_words::expand_line(c);
    let ast_text: &str = braced.as_deref().unwrap_or(c);
    if let Some(deny) = acc.record(super::ast::table_b_verdict(ast_text, scope)) {
        return deny;
    }
    // Backlog 7275b9d9 (user rulings 2026-11-14): the Q3/Q4 deny-target
    // table over the resolved write-target values. Raise-only. An S5 Python
    // effect reaches it through `judge` on its shell spelling.
    if let Some(deny) = acc.record(super::ast::deny_target_verdict(ast_text, scope)) {
        return deny;
    }
    // Backlog 596ef57d: cargo runs a written source / build.rs / config.
    if let Some(deny) = acc.record(super::ast::cargo_floor_verdict(c)) {
        return deny;
    }
    let before_b5 = acc.finish();
    // S4: the standalone Table B.5 layer; it only raises (`max(B.5, …)`).
    super::ast::b5::raise(
        before_b5,
        c,
        &super::ast::b5::Probes {
            judge: &judge,
            scope,
            wrappers_bare: bare_wrappers_as_written(c),
        },
    )
}

/// [`under_bash32_reading`] of `pass`. When that reading closed a construct
/// where the modern scan does not, the text is read differently from the
/// parse the AST index describes, so the pass is judged once more with the
/// index suspended and that verdict is the answer.
fn bash32_pass(pass: impl Fn() -> Decision) -> (Decision, bool) {
    let (verdict, undetermined, diverged) = under_bash32_reading_diverged(&pass);
    if !diverged {
        return (verdict, undetermined);
    }
    ANALYSIS_BUDGET.with(|b| b.set(MAX_ANALYSIS_NODES));
    targets::suspended(|| under_bash32_reading(&pass))
}

fn every_reading(c: &str, scope: &SafeRoots) -> Decision {
    ANALYSIS_BUDGET.with(|b| b.set(MAX_ANALYSIS_NODES));
    let mut acc = VerdictAcc::default();
    if let Some(deny) = acc.record(detect_bash(c, 0, &Ctx::new(scope, c))) {
        return deny;
    }
    match shell_lexed_reading(c) {
        ShellLexed::Same => {}
        ShellLexed::Undetermined => {
            // An Ask never short-circuits, so there is nothing to return here.
            let _ = acc.record(super::analysis_call::judge_class(
                al::HEREDOC_EXPANSION_UNDETERMINED,
            ));
        }
        ShellLexed::Text(lexed) => {
            ANALYSIS_BUDGET.with(|b| b.set(MAX_ANALYSIS_NODES));
            if let Some(deny) = acc.record(detect_bash(&lexed, 0, &Ctx::new(scope, &lexed))) {
                return deny;
            }
        }
    }
    match line_continuation_reading(c) {
        ShellLexed::Same => {}
        ShellLexed::Undetermined => {
            // An Ask never short-circuits, so there is nothing to return here.
            let _ = acc.record(super::analysis_call::judge_class(
                al::LINE_CONTINUATION_UNDETERMINED,
            ));
        }
        // The joined text is the program the shell runs, so it gets EVERY
        // reading the original gets (its function-call reading, its bash 3.2
        // readings, ...), not only the plain one: a reading of the original
        // that splits at a continuation (`git add \` alone, judged as adding
        // nothing; `f() { git add \` / `-A; }; f` inlined unjoined) is only
        // sound because the joined text is judged in full. The recursion
        // ends: what `line_continuation_reading` leaves joined (single
        // quotes, comments, here-document bodies) reads `Same` the second
        // time.
        ShellLexed::Text(joined) => {
            if let Some(deny) = acc.record(every_reading(&joined, scope)) {
                return deny;
            }
        }
    }
    // Backlog bdce0261: a function body judged where it is CALLED, with the
    // variables in effect there. See `function_call_reading`.
    match function_call_reading(c) {
        ShellLexed::Same => {}
        ShellLexed::Undetermined => {
            // An Ask never short-circuits, so there is nothing to return here.
            let _ = acc.record(super::analysis_call::judge_class(
                al::FUNCTION_CALL_UNDETERMINED,
            ));
        }
        ShellLexed::Text(inlined) => {
            ANALYSIS_BUDGET.with(|b| b.set(MAX_ANALYSIS_NODES));
            if let Some(deny) = acc.record(detect_bash(&inlined, 0, &Ctx::new(scope, &inlined))) {
                return deny;
            }
        }
    }
    if !(c.contains("<<") && (c.contains("$(") || c.contains('`'))) {
        return acc.finish();
    }
    ANALYSIS_BUDGET.with(|b| b.set(MAX_ANALYSIS_NODES));
    let (bash32, mut undetermined) = bash32_pass(|| detect_bash(c, 0, &Ctx::new(scope, c)));
    if let Some(deny) = acc.record(bash32) {
        return deny;
    }
    match bash32_lexed_reading(c) {
        Bash32Lexed::Same => {}
        Bash32Lexed::Undetermined => undetermined = true,
        Bash32Lexed::Text(lexed) => {
            ANALYSIS_BUDGET.with(|b| b.set(MAX_ANALYSIS_NODES));
            let (verdict, lexed_undetermined) =
                bash32_pass(|| detect_bash(&lexed, 0, &Ctx::new(scope, &lexed)));
            if let Some(deny) = acc.record(verdict) {
                return deny;
            }
            undetermined |= lexed_undetermined;
        }
    }
    if undetermined {
        // Issue #1614: an undetermined bash 3.2 parse is Ask, but a candidate
        // parse of it may expose a harmful command; that is Deny, the more
        // restrictive answer. The candidate's own verdict only adds — the Ask
        // below is recorded whatever it says.
        if let Some(deny) = bash32_comment_candidate(c, scope, &mut acc) {
            return deny;
        }
        // An Ask never short-circuits, so there is nothing to return here.
        let _ = acc.record(super::analysis_call::judge_class(al::BASH32_HEREDOC_SUBST));
    }
    acc.finish()
}

/// [`detect_bash`] on a shell payload (the code a nested shell parses —
/// `bash -c '…'`, `eval`, a program's `os.system(…)` string) and on its
/// [`line_continuation_reading`], the more restrictive verdict winning
/// (`Deny > Ask > Allow`; an undetermined reading is Ask). The nested shell
/// removes the payload's line continuations before it splits words, and the
/// outer single quotes that kept them literal are gone by then:
/// `bash -c 'chm\<NL>od …'` runs `chmod` (backlog 040b959b). The payload's
/// [`function_call_reading`] is judged too (backlog bdce0261): the nested
/// shell runs a function body at its call; an undetermined one is Ask.
pub(super) fn shell_payload_verdict(payload: &str, depth: usize, ctx: &Ctx<'_>) -> Decision {
    let mut acc = VerdictAcc::default();
    if let Some(deny) = acc.record(detect_bash(payload, depth + 1, ctx)) {
        return deny;
    }
    // The joined payload gets every reading of this function (its own
    // function-call reading included), as at the top level; the recursion
    // ends because the joined text reads `Same` the second time.
    let joined = match line_continuation_reading(payload) {
        ShellLexed::Same => Decision::Allow,
        ShellLexed::Undetermined => {
            super::analysis_call::judge_class(al::LINE_CONTINUATION_UNDETERMINED)
        }
        ShellLexed::Text(joined) => shell_payload_verdict(&joined, depth, ctx),
    };
    if let Some(deny) = acc.record(joined) {
        return deny;
    }
    // Backlog bdce0261: the nested shell runs a function body at its call.
    let inlined = match function_call_reading(payload) {
        ShellLexed::Same => Decision::Allow,
        ShellLexed::Undetermined => {
            super::analysis_call::judge_class(al::FUNCTION_CALL_UNDETERMINED)
        }
        ShellLexed::Text(inlined) => detect_bash(&inlined, depth + 1, ctx),
    };
    if let Some(deny) = acc.record(inlined) {
        return deny;
    }
    acc.finish()
}

/// A SHELL program read from stdin (a here-string or here-document fed to
/// `bash`/`sh`, or a literal piped into one): `texts` followed by the
/// [`line_continuation_reading`] of each text that has one, plus an Ask when
/// one is undetermined. The reading shell removes the program's line
/// continuations before it splits words, whatever quoting delivered the text
/// (`bash <<< 'chm\<NL>od …'` runs `chmod`, backlog 040b959b), so the caller
/// judges every returned text and the most restrictive verdict wins. A text
/// without a line continuation adds nothing.
pub(super) fn shell_program_readings(texts: &[String]) -> (Vec<String>, Option<Decision>) {
    let mut all = texts.to_vec();
    let mut undetermined = None;
    for text in texts {
        match line_continuation_reading(text) {
            ShellLexed::Same => {}
            ShellLexed::Text(joined) => all.push(joined),
            ShellLexed::Undetermined => {
                undetermined = Some(super::analysis_call::judge_class(
                    al::LINE_CONTINUATION_UNDETERMINED,
                ));
            }
        }
    }
    (all, undetermined)
}

/// The text an UNQUOTED here-document body reaches its reader with, as far as
/// backslashes go (POSIX: inside such a body a backslash quotes only `$`,
/// `` ` ``, `\` and newline): `\<LF>` is removed, `\\` `\$` `` \` `` become the
/// second character, any other backslash stays. `None` when that changes
/// nothing. Expansions (`$x`, `$(…)`) are left as spelled — the caller judges
/// them as an expansion it cannot read (backlog 47b20647: a Python program in
/// `python3 - <<EOF` with `'/etc/ho\\<LF>sts'` reaches Python as
/// `'/etc/ho\<LF>sts'`, i.e. `/etc/hosts`).
pub(super) fn unquoted_here_document_reading(body: &str) -> Option<String> {
    if !body.contains('\\') {
        return None;
    }
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('\n') => {
                chars.next();
            }
            Some(&e @ ('\\' | '$' | '`')) => {
                chars.next();
                out.push(e);
            }
            _ => out.push('\\'),
        }
    }
    (out != body).then_some(out)
}

/// The bash 3.2 passes of [`detect_bash_every_reading`] (plain and lexed)
/// re-run under [`assuming_comment_hides_quotes`]: a comment whose line holds
/// a quote is read as hiding it (observed to run what follows the early close
/// in D1-D3 of `tests/heredoc_paren_bash32_verifier_20261107.rs`). Each
/// verdict is recorded into `acc`; a Deny is returned. The passes' own
/// undetermined flags are ignored on purpose: the caller has already decided
/// the command is undetermined and records that Ask itself. A candidate parse
/// is not the one the AST index describes, so the index is suspended here.
fn bash32_comment_candidate(c: &str, scope: &SafeRoots, acc: &mut VerdictAcc) -> Option<Decision> {
    targets::suspended(|| {
        assuming_comment_hides_quotes(|| {
            ANALYSIS_BUDGET.with(|b| b.set(MAX_ANALYSIS_NODES));
            let (plain, _) = under_bash32_reading(|| detect_bash(c, 0, &Ctx::new(scope, c)));
            if let Some(deny) = acc.record(plain) {
                return Some(deny);
            }
            if let Bash32Lexed::Text(lexed) = bash32_lexed_reading(c) {
                ANALYSIS_BUDGET.with(|b| b.set(MAX_ANALYSIS_NODES));
                let (verdict, _) =
                    under_bash32_reading(|| detect_bash(&lexed, 0, &Ctx::new(scope, &lexed)));
                if let Some(deny) = acc.record(verdict) {
                    return Some(deny);
                }
            }
            None
        })
    })
}
