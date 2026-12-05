//! Destructive-operation detection: `(tool_name, tool_input) -> Decision`, no
//! globals beyond the static allowlist in [`crate::exclude`]. The rules are
//! lexical, with filesystem reads only where the verdict depends on what a
//! path really names: the recoverability probe ([`crate::reversible`]), the
//! symlink-resolved landing ([`physical_landing`]) of a write to a system
//! directory and of a write to a protected or workflow path.
//!
//! The bias is deliberately asymmetric: we only Deny on *clearly* destructive,
//! hard-to-undo patterns (recursive/wildcard deletion, full-file truncation,
//! disk-level writes, working-tree discards) — and, since the egress/
//! remote-exec closure landed, the exfil/remote-exec exit of the
//! prompt-injection "lethal trifecta". This is NOT scoped to a literal `|`
//! pipe: a fetch (`curl`/`wget`/`fetch`/httpie) or a decode stage (`base64
//! -d`, or its `openssl base64 -d`/`openssl enc -base64 -d`/`-a -d` mirror)
//! reaching a shell/interpreter is denied whether the two are joined by a
//! `|` pipeline (`curl … | bash`, `curl … | base64 -d | sh`, [`analyze_pipe_egress`]),
//! bridged through `xargs`'s trailing command (`curl … | xargs -0 bash -c`,
//! [`stage_is_interpreter_terminal`]), or reached via a process-substitution
//! ARGUMENT with no top-level pipe on the line at all (`bash <(curl …)`,
//! `source <(curl …)`, [`analyze_process_substitution_egress`]), or via a
//! here-string (`bash <<<"$(curl …)"`, [`analyze_here_string_egress`]) — the
//! `<<<` mirror of the same sink, since a shell/interpreter reads a
//! here-string operand as its own script exactly like it reads a process
//! substitution's stdout. The process-substitution scan is itself RECURSIVE,
//! not a single direct-word check: it descends through every `|` stage
//! inside the substitution's body AND through any `<(...)` nested inside
//! that body ([`scan_body_for_fetch_or_decode`]), so `bash <(curl … |
//! base64 -d)` and `bash <(bash <(curl …))` are denied exactly like
//! `bash <(curl …)` — a trailing pipe stage or a nested substitution is not
//! a way to hide the fetch. A wrapper prefix
//! (`command curl …`, `env curl …`) cannot hide the fetch from any of these —
//! every stage's effective command word is resolved through the same
//! wrapper-aware [`command_candidates`] the destructive-operation rules
//! already use, so the un-wrapped and wrapped spellings of a fetch or an
//! interpreter are recognised identically ([`stage_is_fetch_or_decode`]).
//! Separately, `curl`/`wget` uploading a file reference to a URL
//! ([`analyze_fetch`]), `nc`/`netcat` fed a file on stdin ([`analyze_nc`]),
//! and bash's `/dev/tcp/`/`/dev/udp/` raw-socket pseudo-devices
//! ([`contains_dev_tcp_or_udp`]) close the exfil side. Plain source-control
//! upload (`git push`) is deliberately OUT of this scope — that outbound-comms
//! tier is separate.
//!
//! There are three answers, not two. A command blastguard positively knows to
//! be destructive is DENIED; one it positively knows to be ordinary is ALLOWED;
//! and a construct it genuinely CANNOT ANALYSE is ASKED
//! ([`crate::model::Decision::Ask`]) rather than waved through. "Unknown" here
//! means specifically *unanalysable* — an unresolvable expansion sitting in a
//! position that gets executed, an unrecognised wrapper in front of a
//! destructive command line, or a command too complex to finish analysing.
//! It does NOT mean "not on an allowlist": there is no allowlist, and an
//! ordinary command this module has no rule for still falls through to Allow.
//!
//! An `Ask` is only emitted by the hook when a human is actually there to
//! answer it (see [`crate::interactive`]); otherwise it is hardened to a Deny.

use serde_json::Value;

use crate::exclude;
use crate::model::Decision;
use crate::scope::{Placement, SafeRoots};
use harness_core::verdict::Determination;
pub(crate) mod ast;
pub use ast::expand;
pub(crate) use ast::s5::S5_EFFECT_PREFIX;
pub(crate) use ast::{shape_facts, DENY_TARGET, TABLE_B_UNDETERMINED, TABLE_B_UNRESOLVED};
mod backtick_text;
mod blast_tier;
mod brace_words;
mod budget;
mod compound;
mod condukt_call;
mod confined;
mod cwd;
mod denoise;
mod device_call;
mod echo_script_file;
mod egress_call;
mod executors;
mod file_tool_call;
pub(crate) mod fileops;
mod find_xargs;
mod function_calls;
mod gh_call;
mod git;
#[cfg(test)]
mod git_apply_patch_tests;
mod git_call;
mod harm_mark;
mod here_string_file;
pub(crate) mod heredoc;
mod heredoc_data;
mod inert;
mod interpreter;
pub mod list_split;
mod option_words;
mod payload;
mod printf_eval;
mod privilege_call;
mod program_shape;
mod protected_call;
mod readings;
mod readonly;
mod script_file_decide;

/// True for a compound line with at least one non-read-only segment (spec §8.1;
/// see `readonly::is_compound_with_non_readonly_segment`).
pub(crate) fn readonly_line_is_compound_with_non_readonly_segment(command: &str) -> bool {
    readonly::is_compound_with_non_readonly_segment(command)
}

/// Three-valued split of a line into list segments (`;` / newline / `&&` / `||` / `&`;
/// a pipeline is one segment). `Undetermined` carries a reason that contains the
/// word 分割不能. See `list_split`.
pub(crate) fn split_command_list(
    command: &str,
) -> harness_core::verdict::Determination<Vec<String>> {
    list_split::split_list(command)
}

/// Readonly-family facts for the top-level command string (shadow composition).
/// See `facts::readonly::extract`.
pub(crate) fn readonly_top_level_facts(
    command: &str,
) -> Option<crate::facts::readonly::ReadonlyFacts> {
    readonly::top_level_facts(command)
}
mod analysis_call;
pub(crate) mod redirect;
mod redirect_call;
mod relink;
mod rm;
mod runner_wrapper;
mod scratch_tree;
pub(crate) mod segment;
mod shell_lex;
mod sinks;
mod stdin_program_call;
mod substitution;
mod system_paths;
mod tee;
pub(crate) mod vars;
mod verdict_acc;
mod words;

use confined::{confined_ask, shape_deny_or_confined_ask};
use verdict_acc::VerdictAcc;

#[cfg(test)]
use budget::VISIT_PROBE;
use budget::{depth_exhausted, ANALYSIS_BUDGET, MAX_ANALYSIS_NODES, MAX_SHELL_DEPTH};

pub(crate) use crate::facts::condukt::AUTONOMY_SELF_GRANT;
use crate::scope::managed_places;
use blast_tier::{analyze_high_blast_tier, high_blast_outside_tree_rm};
use denoise::denoised_eval_rescan;
use file_tool_call::{detect_edit, detect_write, unreadable_operand};
use gh_call::gh_verdict;
use readings::detect_bash_every_reading;

use sinks::{
    analyze_fetch, analyze_here_string_egress, analyze_nc, analyze_pipe_egress,
    analyze_process_substitution_egress, contains_dev_tcp_or_udp, here_string_operands,
    here_string_spans, split_statements_into_pipe_stages, upload_flag_operand,
};

use git::{git_subcommand_index, git_worktree_eligible};
pub(crate) use git_call::git_argv_facts;
use git_call::git_verdict;

use find_xargs::{
    find_decision, parallel_decision, xargs_command_start, xargs_decision,
    xargs_input_becomes_program, xargs_reads_arg_file,
};

use rm::{
    checkout_exempt_eligible, deletion_rm_eligible, has_unquoted_glob, literal_cd_and_rest,
    worktree_rm_eligible, DeletionEligibility,
};

use fileops::{
    analyze_sed, analyze_sort, analyze_uniq, chmod_mode_and_targets, chown_owner_and_targets,
    dotgit_link_deny, has_glob_meta, home_asset_deny, positional_operands,
};

use readonly::{
    is_recognized_command, operands_are_data, unknown_verb_protected_ask,
    unknown_verb_protected_ask_after,
};

use protected_call::{
    glob_literal_prefix, protected_disarm_deny, protected_glob_deny, protected_landing_block,
    protected_path_block, protected_path_block_at, protected_path_lexical_observed,
    protected_path_observed_at, protected_real_parent_undetermined, protected_reown_ask,
    protected_tree_deny, real_system_path_block, real_system_path_observed, system_path_block,
    system_path_observed, transcript_path_block,
};
use redirect_call::{judge_observed, op_of};

use interpreter::{
    analyze_code_interpreter, interpreter_code_verdict, irreversible_git_subcommand,
    is_code_interpreter, quoted_string_literals, strip_version_suffix, PythonReader,
};

use payload::{
    analyze_interpreter_stdin_exec, dash_c_payloads, faithful_tail, inline_command_payloads,
    inline_eval_program_word, interpreter_payloads_after, interpreter_stdin_operand,
    payloads_after, split_substitution_opening_assignments, strip_wrapping_quotes,
    word_separators_lost,
};

use compound::{
    analyze_expanded_data, compound_views, loop_variants, LoopBinding, LoopVariants, SegmentView,
    MAX_LOOP_VARIANTS,
};
#[cfg(test)]
use cwd::verb_targets;

use cwd::{
    advance_cwd_and_rewrite, cwd_rewrite_was_lost, is_relative_operand, line_changes_cwd_before,
    segment_cwd_states, verb_operands_are_rewritten, CwdState, CwdWalks,
};

use substitution::{
    backtick_body_as_run, command_substitution_payloads, executed_substitution_payloads,
    process_substitution_payloads, scan_balanced, scan_balanced_strict, Stop,
};

use heredoc::{
    first_line_quoted_here_document_body, here_document_delimiter_is_quoted, here_document_layout,
    here_document_openers, interpreter_program_body_segments, opens_here_document,
    python_program_body_segments, quoted_here_document_body_walks,
    redirect_view_without_quoted_here_document_body, segment_closes_here_document,
    strip_data_here_document_bodies,
};
#[cfg(test)]
use heredoc::{opener_consumer, permitted_prefix_line};

use segment::{
    assignment_execution_is_guarded_only_by_and_or, assignment_execution_is_unconditional,
    assignments_reach_parent_shell, closed_substitution_end, here_doc_body_spans, split_segments,
    split_segments_paren_aware, split_segments_with_separators, SegmentSep, SeparatedSegment,
};

use words::{
    basename, command_candidates, first_shell_word, foreign_shell_runs_code, has_operand,
    has_short, is_assignment, is_bare_redirect_op, is_exec_wrapper, is_foreign_shell,
    is_redirect_token, is_shell, is_short_flag, normalized_command, takes_shell_command_flag,
    unclosed_quote_char, wrapped_command_heads, xargs_shell,
};

use vars::{
    has_unresolvable_expansion, is_shell_identifier, opens_unmodelled_construct, quote_aware_words,
    referenced_variable_name, resolve_expanded_command_word, unquote_literal_value,
    unresolvable_command_word, CommandWordOrigin,
};

use redirect::{
    append_target_occurrences, dequoted_target_recovery, line_append_targets, line_targets,
    physical_redirect_spelling, place_redirect_target, redirect_target_candidates,
    redirect_target_is_safe, redirect_target_occurrences, redirect_target_undeterminable,
    redirect_targets, temp_disposable_redirect_target,
};

/// Top-level entry WITH a location model: same dispatch as [`detect`], but the
/// destructive-shape rules may resolve their targets and, for targets provably
/// confined to a safe root, return an `Ask` instead of a `Deny`.
///
/// The hook binary calls this one (it knows the session's cwd and can
/// canonicalise paths); [`detect`] is the no-model form every other consumer
/// keeps using. See [`crate::scope`] for why the relaxation cannot leak into
/// unattended execution.
pub fn detect_scoped(tool_name: &str, tool_input: Option<&Value>, scope: &SafeRoots) -> Decision {
    crate::shadow::detect_scoped_with_diff(tool_name, tool_input, scope).0
}

pub(crate) fn detect_scoped_legacy(
    tool_name: &str,
    tool_input: Option<&Value>,
    scope: &SafeRoots,
) -> Decision {
    match tool_name {
        "Bash" => {
            let cmd = tool_input
                .and_then(|v| v.get("command"))
                .and_then(|c| c.as_str());
            match cmd {
                Some(c) => detect_bash_every_reading(c, scope),
                // A Bash call IS in jurisdiction, and the command could not be
                // read out of it (absent key, non-string value, schema drift).
                // That is "failed to determine", not "nothing to judge" — see
                // [`UNREADABLE_OPERAND`].
                None => unreadable_operand("Bash", "tool_input.command"),
            }
        }
        "Write" => detect_write(tool_input, &Ctx::new(scope, "")),
        // Edit / MultiEdit / NotebookEdit are partial edits, not full-file
        // destruction, so they are allowed for ordinary files. They are NOT
        // unconditionally allowed: a one-line edit is all it takes to disarm a
        // gate (`.claude/settings.json`, `.githooks/pre-commit`, a shell rc),
        // and "partial" says nothing about blast radius. Classifying the TARGET
        // is what distinguishes the two.
        "Edit" | "MultiEdit" | "NotebookEdit" => detect_edit(tool_input, &Ctx::new(scope, "")),
        // An UNMATCHED TOOL is a different situation and stays a silent Allow:
        // blastguard claims no jurisdiction over Read/Grep/WebFetch/Task, so
        // there is genuinely nothing here to judge. Do not fold this arm into
        // the unreadable-operand case above — turning it into an Ask would
        // prompt on every read in the session, which is a broken gate, not a
        // stricter one.
        _ => Decision::Allow,
    }
}

/// [`detect_scoped_legacy`], also returning the most restrictive engine
/// outcome (decision, rule id) over the `tee` segments it analysed
/// ([`tee::collect_tee_outcome`]); `None` when no `tee` segment was reached.
pub(crate) fn detect_scoped_legacy_collecting(
    tool_name: &str,
    tool_input: Option<&Value>,
    scope: &SafeRoots,
) -> (Decision, Option<(Decision, Option<String>)>) {
    tee::collect_tee_outcome(|| detect_scoped_legacy(tool_name, tool_input, scope))
}

/// The tee outcome for a bare command string, analysed with the location model
/// [`detect`] uses. For callers that have no legacy decision of their own.
pub(crate) fn tee_outcome_for_command(command: &str) -> Option<(Decision, Option<String>)> {
    let scope = SafeRoots::none().with_managed_places(managed_places::process_place_model());
    let input = serde_json::json!({ "command": command });
    detect_scoped_legacy_collecting("Bash", Some(&input), &scope).1
}

/// Top-level entry: dispatch on the tool name, with NO location model.
///
/// Every destructive-shape rule answers exactly as it did before
/// [`crate::scope`] existed, because [`SafeRoots::none`] makes every placement
/// question `Undetermined`. This is the entry point for every library consumer
/// that hands commands to `sh -c` with no human present (condukt's check
/// runner, specguard's forge, daily's task runner): they get the strict gate.
/// Except the scratch-place rule, judged against the PROCESS's managed places
/// (env + filesystem; `scope/managed_places.rs`, GitHub #1637).
pub fn detect(tool_name: &str, tool_input: Option<&Value>) -> Decision {
    let scope = SafeRoots::none().with_managed_places(managed_places::process_place_model());
    detect_scoped(tool_name, tool_input, &scope)
}

/// The location model, plus the working directory the CURRENT segment resolves
/// its relative operands against.
///
/// # Why there are two bases and not one
///
/// [`rewrite_relative_operands`] already rewrites the relative operands of the
/// verbs [`verb_targets`] knows (`rm`, `unlink`/`rmdir`, `chmod`) into
/// `<tracked dir>/<operand>` before any rule sees them — so for THOSE verbs the
/// operand is already expressed relative to the session's own cwd, and using
/// the tracked directory as the base again would double-prefix it. Every other
/// verb (`find`, `truncate`, `shred`, `git clean`) is left untouched by that
/// rewrite, so its relative operand really is relative to the tracked
/// directory.
///
/// Getting this wrong is not cosmetic in either direction, which is why it is
/// modelled explicitly rather than approximated:
///
///   * one base for everything (the session cwd) would judge
///     `cd /usr && truncate -s 0 lib/x` against the project tree and call it
///     confined — a weakening;
///   * one base for everything (the tracked dir) would judge the REWRITTEN
///     `cd crates && rm -rf ../../etc` (rewritten to `crates/../../etc`)
///     against `<project>/crates` and land on `<project>/etc` — also a
///     weakening, and a subtler one.
#[derive(Clone)]
struct Ctx<'a> {
    scope: &'a SafeRoots,
    /// Base for operands `rewrite_relative_operands` has already re-expressed
    /// (the [`verb_targets`] verbs). `None` = not known, so relative operands
    /// of those verbs cannot be placed.
    rewritten_base: Option<&'a str>,
    /// Base for operands that rewrite left alone. `None` = not known.
    raw_base: Option<String>,
    /// The scratch-place rule's bases ([`managed_places::PlaceBases`]).
    places: managed_places::PlaceBases<'a>,
    /// Whether the TOP-LEVEL command may use the worktree-storage `Allow` at
    /// all — see [`worktree_rm_eligible`]. Computed once from the whole command
    /// line in [`Ctx::new`] and carried unchanged into every derived context.
    worktree_rm_eligible: bool,
    /// Whether the TOP-LEVEL command may use the deletion-principle verdicts
    /// at all — literal ([`deletion_rm_eligible`]), literal with `.`/`..`
    /// operand components resolved physically, and `/tmp` wildcard — see
    /// [`DeletionEligibility`]. Computed once in [`Ctx::new`], carried unchanged.
    deletion_rm_eligible: DeletionEligibility,
    /// Whether the TOP-LEVEL command may lift the protected-path rule for a
    /// path inside a linked worktree checkout at all — see
    /// [`Ctx::in_worktree_checkout`] and [`checkout_exempt_eligible`].
    /// Computed once in [`Ctx::new`], carried unchanged into derived contexts.
    checkout_exempt_eligible: bool,
    /// `Some(words after git)` ONLY when the TOP-LEVEL command line (or the
    /// `REST` of a [`literal_cd_and_rest`] line) is ONE plain `git` command
    /// ([`git_worktree_eligible`]): the precondition of the git
    /// working-tree-discard `Allow` inside a linked worktree checkout (user
    /// ruling 2026-11-07). The git arm compares it with the words it is
    /// judging, so a NESTED git invocation (an alias body, `bisect run git …`)
    /// never inherits it. Computed once in [`Ctx::new`], carried unchanged.
    git_eligible_rest: Option<String>,
    /// `Some` ONLY while [`interpreter_code_verdict`] runs its shell pass over
    /// interpreter PROGRAM TEXT (user ruling R2, 2026-10-14). A truncating
    /// redirect whose target cannot be determined (it carries a shell
    /// expansion, or is relative with no known base — see
    /// [`redirect_target_undeterminable`]) and that would otherwise be denied
    /// is recorded here instead of denied; the caller turns the record into an
    /// Ask carrying [`RECOMMEND_NO`] unless something else in the program is a
    /// Deny. In program text such a `>` is far more often an operator inside a
    /// string or expression (`print(1 > 0)`, `'x > \`y\`'`) than a redirect,
    /// but it cannot be shown NOT to be one, so it is never cleared to Allow.
    /// `None` everywhere else (today's Deny). See [`interpreter::ProgramTextSink`] (#1626).
    program_text_redirects: Option<&'a interpreter::ProgramTextSink>,
    /// `cd <dir> && ` that [`analyze_shell_payload`] puts before its payload: the
    /// directory a here-document's Python program runs in (`python_file_body_verdict`).
    cwd_prefix: Option<String>,
    /// Whether the user's line and every text derived on the way here leave
    /// `echo` / `seq` / `cat` / `sort` unrebound (backlog 40dc52c0): read by
    /// [`Ctx::new`] from [`readings::chain_names_fixed`], then only NARROWED by
    /// [`detect_bash`] with `resolution_fixed` of each text it judges, so a
    /// middle layer that rebinds a name disables it below; `false` outside Bash.
    names_fixed: bool,
    /// The shell functions the user's line and every text derived on the way
    /// here may define (backlogs 1e9da081 / f06ecb05): read by [`Ctx::new`]
    /// from [`readings::chain_functions`], then only WIDENED by
    /// [`detect_bash`] with the definitions of each text it judges, so a
    /// function defined (and exported) before a `bash -c` body is seen inside
    /// it. The stdin-program reader refuses to take an `echo` / `printf`
    /// stage's literals as its whole program when that name may be one; see
    /// [`payload::function_shadow`].
    functions: payload::function_shadow::Functions,
}

use words::recommend_against; // (moved to `words` for the file-growth cap)

impl<'a> Ctx<'a> {
    /// The context for a segment at the start of a command line: no `cd` seen
    /// yet, so both bases are the session's own working directory.
    ///
    /// Each eligibility predicate is read on the whole `command` and, when the
    /// line is `cd D && REST` with `D` a literal, existing, absolute directory
    /// tied to `REST` by `&&` alone ([`literal_cd_and_rest`]), ALSO on `REST`;
    /// either acceptance makes the line eligible. The second reading only
    /// removes the tying `cd` from the text the predicate sees — `REST`'s
    /// relative operands are still judged at `D/<operand>`.
    fn new(scope: &'a SafeRoots, command: &str) -> Ctx<'a> {
        let tied_rest = literal_cd_and_rest(scope, command);
        let eligible = |pred: fn(&str) -> bool| pred(command) || tied_rest.is_some_and(pred);
        Ctx {
            scope,
            rewritten_base: scope.session_cwd(),
            raw_base: scope.session_cwd().map(str::to_string),
            places: managed_places::PlaceBases::new(scope),
            worktree_rm_eligible: eligible(worktree_rm_eligible),
            deletion_rm_eligible: DeletionEligibility::of(eligible(deletion_rm_eligible), eligible),
            checkout_exempt_eligible: eligible(checkout_exempt_eligible),
            git_eligible_rest: git_worktree_eligible(command)
                .or_else(|| tied_rest.and_then(git_worktree_eligible)),
            program_text_redirects: None,
            cwd_prefix: None,
            names_fixed: readings::chain_names_fixed(),
            functions: readings::chain_functions(),
        }
    }

    /// The context after a `cd`/`pushd` this analysis RESOLVED to `dir`.
    fn after_cd(&self, dir: &str) -> Ctx<'a> {
        let raw_base = if dir.starts_with('/') {
            Some(dir.to_string())
        } else {
            self.rewritten_base
                .map(|base| format!("{}/{}", base.trim_end_matches('/'), dir))
        };
        // Every other field (the bases, the TOP-LEVEL eligibilities, …) is carried unchanged.
        Ctx {
            raw_base,
            places: self.places.after_cd(dir),
            ..self.clone()
        }
    }

    /// The context after a directory change this analysis could NOT resolve
    /// (`cd $VAR`, `cd -`, `popd`): no relative operand can be placed any more.
    /// Absolute operands are unaffected — their placement never depended on a
    /// base.
    fn after_unknown_cd(&self) -> Ctx<'a> {
        // Every other field is carried unchanged.
        Ctx {
            rewritten_base: None,
            raw_base: None,
            places: managed_places::PlaceBases::unknown(),
            ..self.clone()
        }
    }

    /// The base to resolve a relative operand of `verb` against.
    fn base_for(&self, verb: &str) -> Option<&str> {
        if verb_operands_are_rewritten(verb) {
            self.rewritten_base
        } else {
            self.raw_base.as_deref()
        }
    }

    /// The safe root that contains EVERY one of `operands` as a strict
    /// descendant, or `None` if any operand is elsewhere, is a root itself, or
    /// could not be resolved.
    ///
    /// `None` is the fail-closed answer for all three of those, and the caller
    /// must keep the Deny it already had. An empty operand list is `None` too:
    /// "nothing to place" is not "placed inside".
    fn confined_root<S: AsRef<str>>(&self, verb: &str, operands: &[S]) -> Option<String> {
        self.confined(verb, operands, false)
    }

    /// Like [`Ctx::confined_root`], but a safe root ITSELF is acceptable.
    ///
    /// Only for verbs whose operand is not the thing destroyed: `git clean`
    /// never removes tracked files or `.git`, and a `find` search root is
    /// walked rather than deleted (and `find` adds its own condition on top —
    /// see `find_is_narrowed`). `rm` must never use this: `rm -rf <project>`
    /// takes `.git` with it, which is precisely what [`Placement::IsRoot`]
    /// exists to keep distinguishable.
    fn confined_root_or_root_itself<S: AsRef<str>>(
        &self,
        verb: &str,
        operands: &[S],
    ) -> Option<String> {
        self.confined(verb, operands, true)
    }

    fn confined<S: AsRef<str>>(
        &self,
        verb: &str,
        operands: &[S],
        root_itself_ok: bool,
    ) -> Option<String> {
        if operands.is_empty() {
            return None;
        }
        let base = self.base_for(verb);
        let mut found: Option<String> = None;
        for operand in operands {
            let operand = operand.as_ref();
            // The single choke point for "location cannot buy anything here".
            // Every protected path IS inside this project tree, so a placement
            // check alone would hand `truncate -s 0 .claude/settings.json` an
            // Ask on the grounds that the file is conveniently nearby. The
            // verb-specific rules above still emit their own, more precise
            // Deny; this line is what stops the relaxation from reaching them
            // at all, for every verb, including ones added later.
            if exclude::touches_protected(operand) {
                return None;
            }
            let placement = match self.scope.classify(operand, base) {
                Determination::Known(p) => p,
                Determination::Undetermined(_) => return None,
            };
            let root = match placement {
                Placement::Inside { root, .. } => root,
                Placement::IsRoot { root } if root_itself_ok => root,
                Placement::IsRoot { .. } | Placement::Outside { .. } => return None,
            };
            // Different safe roots on one command line is fine (a `/tmp`
            // target next to a project one); the reason string names the first.
            found.get_or_insert(root);
        }
        found
    }
}

/// The shared wording for "this call is mine to judge and I could not read its
/// operand", so [`crate::rule_id`] gives the whole class ONE stable signature.
///
/// Deliberately ONE id across Bash/Write/Edit: they are the same recurring
/// failure — blastguard's idea of the payload schema no longer matches what it
/// is being sent — and splitting by tool would fragment the very signature that
/// makes the drift visible when it recurs.
pub(crate) const UNREADABLE_OPERAND: &str = "blastguard could not read";

/// The phrase every `unknown_wrapper_ask` reason carries, so the recursion can
/// recognise its OWN ask coming back from the tail.
///
/// # Why this is a permission list, and what that costs
///
/// The safer-looking polarity is the opposite one: forward every nested Ask
/// except a named few. It was tried first, and it over-blocks. Two measured
/// false positives killed it:
///
///   * `echo $(date 2>&1)` became an Ask. In tail position the analyser reads
///     `$(date` as a command word and raises the unresolvable-expansion Ask —
///     a real doubt when an expansion is in COMMAND position, a misread when it
///     is in ARGUMENT position, and this frame cannot tell which.
///   * `echo hi` wrapped in 7 quote-only `sh -c` layers became an Ask, via the
///     depth-exhaustion Ask. `tests/backslash_escape_nesting_fail_open.rs`
///     pins that as ALLOW, and is right to: blocking there means gating on the
///     over-escaped SHAPE rather than on any destructive command word.
///
/// So the forward set is deliberately the ONE class that is unambiguous: an
/// unrecognised verb with a destructive line behind it. That is the sentence
/// this function itself emits, and dropping it was the whole defect.
///
/// The cost is stated rather than hidden: every OTHER nested Ask class still
/// collapses to `Allow` in this frame, including depth exhaustion. That is not
/// a regression — before this change the recursion tested `.is_deny()` and so
/// dropped all of them — but it is a KNOWN PERMISSIVE SET, not a cleared one,
/// and a new Ask class added later will be dropped here silently. Closing it
/// needs the expansion Ask to distinguish command position from argument
/// position, which is a different piece of work.
///
/// Matching on the reason string is how `rule_id` already classifies decisions
/// in this crate, so this is the existing idiom rather than a new mechanism, and
/// `two_unknown_wrappers_are_not_safer_than_one` pins it — a reword that broke
/// the match fails a test rather than failing open.
pub(crate) const UNKNOWN_VERB_ASK: &str = "is not a command blastguard recognises";

// ---------------------------------------------------------------------------
// Bash handling
// ---------------------------------------------------------------------------

/// Re-analyse a payload string that a shell-evaluation position will EXECUTE
/// (`sh -c <payload>`, `eval <payload>`, `flock -c <payload>`).
///
/// Two outcomes beyond the ordinary rules:
///   * the payload analyses as destructive → propagate that `Deny` unchanged;
///   * the payload's command word is an unresolvable expansion → `Ask`. The
///     text that will actually be executed is not in the command line at all,
///     so "no rule matched" here means "nothing was examined", not "safe".
///
/// Deny is checked FIRST so a payload that is both destructive and partly
/// unresolvable (`sh -c "rm -rf $DIR"` — command word `rm`, resolvable) keeps
/// its Deny.
/// Tail of the "command word is an expansion" Ask. The interpreter embedded-string
/// pass drops exactly this Ask (a literal such as `"$HOME"` is data, not a
/// command); see `interpreter::is_expansion_head_ask`.
pub(super) const EXPANSION_HEAD_TAIL: &str = " is an expansion whose value only exists at run time — blastguard cannot tell what program this runs";

fn analyze_shell_payload(payload: &str, depth: usize, ctx: &Ctx<'_>) -> Decision {
    // The shell that runs `payload` is not named at these call sites
    // (`flock -c`, `$(…)`, interpreter `system()` calls, …): treat it as one
    // that performs zsh equals expansion, the strict side (user ruling
    // 2026-11-18, see `words::equals_command_word`).
    analyze_shell_payload_in(payload, depth, ctx, true)
}

/// [`analyze_shell_payload`] for a payload run by a shell whose equals
/// expansion is known: `zsh_equals` is `false` only when that shell is
/// positively bash (`bash -c`) or inherits such a shell (`eval` inside it).
fn analyze_shell_payload_in(
    payload: &str,
    depth: usize,
    ctx: &Ctx<'_>,
    zsh_equals: bool,
) -> Decision {
    let _equals = words::equals_scope(zsh_equals);
    let prefixed = ctx.cwd_prefix.as_ref().map(|p| format!("{p}{payload}"));
    let payload = prefixed.as_deref().unwrap_or(payload);
    // With and without its line continuations (backlog 040b959b).
    let d = readings::shell_payload_verdict(payload, depth, ctx);
    if d.is_blocking() {
        return d;
    }
    if let Some(word) = unresolvable_command_word(payload) {
        let mut facts = crate::facts::analysis_limit::AnalysisLimitFacts::new(
            crate::facts::analysis_limit::class::COMMAND_WORD_UNRESOLVABLE,
        );
        facts.word = word.to_string();
        return analysis_call::judge(&facts);
    }
    Decision::Allow
}

fn detect_bash(cmd: &str, depth: usize, ctx: &Ctx<'_>) -> Decision {
    #[cfg(test)]
    VISIT_PROBE.with(|p| {
        if let Some(c) = p.borrow().as_ref() {
            c.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
    // D4: when the budget is exhausted we never Allow. A command too complex to
    // analyse within a bounded amount of work must not be waved through
    // unanalysed — an unanalysed destructive command is exactly the fail-open
    // this module exists to prevent.
    //
    // Budget exhaustion is the definition of "unknown": we did not finish
    // looking, so we have no verdict about the command. That is an ASK, which
    // hardens to the pre-existing DENY whenever no human is available to answer
    // (see `crate::interactive` and `Decision::hardened`) — so the fallback is
    // exactly as safe as the deny this replaced, never weaker.
    budget::admit(cmd, depth, || detect_bash_admitted(cmd, depth, ctx))
}

/// `cmd` with the quoted heredoc bodies the shell parser shows are inert data
/// (fed to `cat` / `tee` / `git commit -F -`, landing in no file any command of
/// the line runs) removed; `None` when none can be removed or when an
/// undetermined word may name the landing file (then the whole line must be
/// judged). Used by the variable-expansion overlay so that words inside such a
/// body do not count as shell re-entry words (backlog d83ff7b3).
pub fn inert_heredoc_view(cmd: &str) -> Option<String> {
    let view = heredoc_data::without_data_heredoc_bodies(cmd)?;
    view.text_if_determined().map(str::to_string)
}

/// [`detect_bash`] after its budget checks.
fn detect_bash_admitted(cmd: &str, depth: usize, ctx: &Ctx<'_>) -> Decision {
    if let Some(deny) = privilege_call::zsh_only_deny(cmd) {
        return deny;
    }
    let _ast_depth = ast::targets::enter_depth(depth); // AST values are depth 0's only.
    let narrowed = ctx.names_fixed_narrowed_by(cmd); // backlog 40dc52c0 (`names_fixed`)
    let ctx = narrowed.as_ref().unwrap_or(ctx);
    let widened = ctx.functions_widened_by(cmd); // backlogs 1e9da081 / f06ecb05
    let ctx = widened.as_ref().unwrap_or(ctx);
    // 0a. QUOTED heredoc bodies the shell parser shows are data (fed to `cat`
    // / `tee` / `git commit -F -`, landing in no file any command of the line
    // runs) are removed, and the rest is judged by every rule below; an
    // undetermined word that may name the landing file floors an Allow at Ask
    // unless the whole line is Allow too (backlog f6102045 / 19baba2f). Shape
    // rule: `heredoc_data`.
    if depth == 0 {
        if let Some(view) = heredoc_data::without_data_heredoc_bodies(cmd) {
            let judged = detect_bash(&view.text, depth, ctx);
            return view.floor(judged, || detect_bash_whole(cmd, depth, ctx));
        }
    }
    detect_bash_whole(cmd, depth, ctx)
}

/// Steps 0 and 0d of [`detect_bash`] on `cmd` with no body removed by 0a.
fn detect_bash_whole(cmd: &str, depth: usize, ctx: &Ctx<'_>) -> Decision {
    // 0. When the command is effectively ONE here-document fed to a data-only
    // reader (`cat > notes.txt <<'EOF'`, `git commit -F - <<'EOF'`), with no
    // other command around it (a quoted `git commit -F -` may be followed by
    // commands that cannot run the stored .git/COMMIT_EDITMSG; those stay
    // judged), its body is removed before EVERY rule below, so its text is not
    // judged as a command (backlog fa1fce21 / 7037df97). In every other shape
    // the body stays and is judged as code. RESIDUAL, not covered: a data file
    // written here can still be run by a LATER, separate tool call. Shape rule: `strip_data_here_document_bodies`.
    let stripped = strip_data_here_document_bodies(cmd);
    let cmd: &str = &stripped;
    let judged = heredoc_data::judged_with_python_body_replaced(cmd, depth, ctx);
    // 0d. `git apply` / `git am` fed a patch by a here-document writes the
    // patch's added files, and a later command can run them. The body's `+`
    // (and context) prefix hides its commands from every rule above, so a
    // shell view (one `+`/space prefix removed from each body line the module
    // recognises) is judged too, Deny over Ask over Allow. A section writing a
    // data / non-shell-code file keeps its lines as written when nothing can
    // run or names it; any undetermined header keeps the body stripped (module
    // doc). Only the shapes listed in the module doc are refused (Ask); the KNOWN
    // GAPS listed there (`|&`, subshell/group readers, a pipe continued on the
    // next line, `<<-` TAB-indented bodies, a heredoc of another command on
    // the reader's line, named patch files, non-plain `git`) are NOT judged by
    // this step and may stay Allow. See `git_apply_patch` (backlog 42741ea3).
    match crate::facts::git_apply_patch::read_patch_readers(cmd) {
        None => judged,
        Some(reading) => {
            let mut d = stronger(judged, detect_bash_rules(&reading.shell_view, depth, ctx));
            if let Some(reason) = reading.refusal {
                d = stronger(
                    d,
                    git_call::adj_decision(crate::facts::git::adj_class::PATCH_REFUSAL, reason),
                );
            }
            d
        }
    }
}

/// The stronger of two verdicts under `Deny > Ask > Allow`. On a tie the first
/// is kept.
fn stronger(a: Decision, b: Decision) -> Decision {
    match (&a, &b) {
        (Decision::Deny(_), _) => a,
        (_, Decision::Deny(_)) => b,
        (Decision::Ask(_), _) => a,
        (_, Decision::Ask(_)) => b,
        _ => a,
    }
}

/// Steps 0b onward of [`detect_bash`]: the rules that run after the data-only
/// here-document body was removed (see there), on `cmd` as given.
fn detect_bash_after_data_bodies(cmd: &str, depth: usize, ctx: &Ctx<'_>) -> Decision {
    // 0b. A QUOTED here-document body written to a literal `.py` file is judged
    // as Python, not as shell lines (user ruling 2026-11-08); the rest of the
    // command (inert heads before the reader, backlog 87661417, and later lines
    // included) is judged here without it — or, when the body may also be read
    // as shell (`also_shell`), the whole command, body included. `None` keeps
    // the body in the text. See `heredoc::python_file_here_document`.
    if let Some(parts) = heredoc::python_file_here_document(cmd) {
        if let Some(py) = interpreter::python_file_body_verdict(&parts, depth, ctx) {
            if py.verdict.is_deny() {
                return py.verdict;
            }
            // Neither branch can recurse here again: the body is empty, or
            // the rules below are entered past this step.
            let rest = if py.also_shell {
                detect_bash_rules(cmd, depth, ctx)
            } else {
                detect_bash(&parts.without_body, depth, ctx)
            };
            return match (py.verdict, rest) {
                (_, d @ Decision::Deny(_)) | (d @ Decision::Ask(_), _) => d,
                (_, rest) => rest,
            };
        }
    }
    // 0c. A QUOTED body written only to non-shell code files (`.rs`, …) is not
    // shell lines (user ruling 2026-11-08, #1602); no later line may run it.
    if let Some(rest) = heredoc::non_shell_code_file_here_document(cmd) {
        return detect_bash(&rest, depth, ctx);
    }
    detect_bash_rules(cmd, depth, ctx)
}

/// Every rule of [`detect_bash`] after its budget guard and here-document
/// steps 0 / 0b, on `cmd` as given.
fn detect_bash_rules(cmd: &str, depth: usize, ctx: &Ctx<'_>) -> Decision {
    // 1. Fork bomb (whitespace-insensitive signature). The signature is read in
    // `device_call`; `rules/destructive_device.toml` decides.
    if let Some(deny) = device_call::fork_bomb(cmd) {
        return deny;
    }

    // 1a. `.` / `source` after a command off the allowlist (ruling 2026-12-05).
    if let Some(why) = ast::rustup::source_unlisted(cmd, ctx.raw_base.as_deref(), ctx.scope) {
        return Decision::deny(why);
    }

    // 1b. Egress: bash's `/dev/tcp/`/`/dev/udp/` pseudo-devices open a raw
    // network socket in ANY position (redirect, `exec N<>`, bare read), not
    // only the `>`-redirect form rule 2 below happens to catch. See
    // `contains_dev_tcp_or_udp`.
    if contains_dev_tcp_or_udp(cmd) {
        return egress_call::dev_tcp();
    }

    // 2. Truncating `>` redirects (quote-aware, ignores >>, &>> and fd dups
    //    like `2>&1`/`>&2`; but catches EVERY `N>file` truncating form for any
    //    fd N, plus the combined stdout+stderr truncating form `&>`). Scan
    // *every* redirect on the line, not just the first: a safe early redirect
    // (`> /dev/null`) must not blind the gate to a later truncating redirect in
    // a subsequent `;`/`&&`/`|` segment.
    // Asks recorded by the two line-level scans below (they run before the
    // `VerdictAcc` the per-segment loop uses exists). They must NOT
    // short-circuit: `echo x > target/log && rm -rf /usr` has a confined
    // redirect AND an unconfined delete, and the Deny has to win.
    let mut line_level_asks: Vec<Decision> = Vec::new();
    // The redirect scans of 2 and 2b read `rcmd`, not `cmd`: the body of a
    // QUOTED here-document fed to `cat`/`tee`/`git commit -F -` is removed there
    // whatever the opener writes to, because the shell never reads a `>` in
    // that body as a redirect (backlog 1fd5a731). The opener line stays, so its
    // own target is still judged. Every rule from 2c on reads `cmd`. See
    // `redirect_view_without_quoted_here_document_body` for the shape rule.
    let redirect_view = redirect_view_without_quoted_here_document_body(cmd);
    let rcmd: &str = &redirect_view;
    // Per-occurrence segment indices, or `None` when the per-segment scan could
    // not be corroborated against this line-level one. `None` resolves nothing
    // and judges every raw token exactly as before this existed.
    let redirect_segments = redirect_target_occurrences(rcmd);
    // The cwd in force before each segment, so a RELATIVE redirect target can
    // be judged where it actually lands (f1c170ab). See `place_redirect_target`.
    let seg_cwds = segment_cwd_states(rcmd);
    // Which segments are interpreter program text (4a1cf1ad); see
    // `interpreter_program_body_segments`.
    let program_body = interpreter_program_body_segments(rcmd);
    for (occurrence, raw_target) in line_targets(rcmd, redirect_targets).into_iter().enumerate() {
        let seg_idx = redirect_segments
            .as_ref()
            .and_then(|occ| occ.get(occurrence))
            .map(|(seg_idx, _)| *seg_idx);
        // A `>` that ends a line of interpreter PROGRAM TEXT (a quoted
        // here-document body the shell never parses; backlog 62f55091) names
        // no word at all: the scan cut the segment at the newline, and a
        // redirect needs its target word on the same line. Nothing is
        // written, so there is nothing to place or judge -- unlike the
        // target-bearing `>` of the same body, which stays judged below
        // (R2). The same holds when this pass is the program-text pass of a
        // PYTHON program (`ProgramTextSink::program_is_python`): the text it
        // re-scans as shell is Python source, not shell code. It does NOT hold
        // for a shell program (`bash <<< '…'`, `echo '…' | bash`, where the
        // same sink is set but the text really runs), for an interpreter not
        // known to be Python, or outside program text: there an empty target
        // is a redirect whose target cannot be determined and stays
        // fail-closed.
        if raw_target.is_empty()
            && (ctx
                .program_text_redirects
                .is_some_and(|s| s.program_is_python)
                || seg_idx.is_some_and(|i| program_body.get(i) == Some(&true)))
        {
            continue;
        }
        // Resolve `> "$P"` to the path(s) it will actually name BEFORE any
        // axis judges it: every check below asks a question about a path, and
        // the unresolved token answers none of them. Each candidate is judged
        // by the whole body; one the line's text and the AST evaluator cannot
        // place stays the raw token, keeping the pre-existing verdict (see
        // `redirect_target_candidates`).
        for target in redirect_target_candidates(rcmd, seg_idx, &seg_cwds, raw_target) {
            // `..` kept for the symlink resolver (see `physical_redirect_spelling`).
            let physical = physical_redirect_spelling(seg_idx, &seg_cwds, &target);
            let target = match place_redirect_target(rcmd, seg_idx, &seg_cwds, target) {
                Ok(placed) => placed,
                Err(raw) => {
                    // Unplaced: no base to resolve symlinks against, so lexical
                    // only; the unplaceable Ask below covers the rest.
                    if let Some(o) = protected_path_lexical_observed(ctx, "redirect", &raw) {
                        return judge_observed(op_of(false), o);
                    }
                    line_level_asks.push(redirect_call::unplaceable(">", &raw));
                    continue;
                }
            };
            if let Some(o) = protected_path_observed_at(ctx, "redirect", &target, &physical) {
                return judge_observed(op_of(false), o);
            }
            if let Some(deny) = ast::redirect_glob_deny_target(&target, false, ctx.scope) {
                return deny;
            }
            // Command-running config the lifted protected axis does not stop
            // (own checkout: settings only, ruling 2026-11-20): never looser
            // than `>>` (rule 2b; 2e704124).
            if tee::redirect_names_command_running_config(&target, ctx) {
                let ask = redirect_call::command_config(">", "overwrites", &target);
                line_level_asks.push(ask);
            }
            // Relinked earlier on the line: judge where it really lands (relink.rs).
            let landing =
                relink::redirect_landing(ctx, ">", rcmd, seg_idx, &seg_cwds, target, physical);
            let (target, physical) = match landing {
                relink::Step::Judge(t, p) => (t, p),
                relink::Step::Decided(d) => return d,
                // Recorded, and the spelled target is still judged below: an
                // unmodelled relinker must not mask a system-path Deny.
                relink::Step::Ask(a, t, p) => {
                    line_level_asks.push(a);
                    (t, p)
                }
            };
            if !redirect_target_is_safe(&target, ctx) {
                // SYSTEM-DIRECTORY axis, checked BEFORE recoverability for the same
                // reason the protected-path axis above is: the recoverability probe
                // reports `NothingToDestroy` for a path that does not exist yet, and
                // `continue`s past it into Allow. That is the correct answer to the
                // question it was asked and the wrong question for `/etc/sudoers.d`.
                if let Some(o) = system_path_observed("redirect", &target, ctx) {
                    return judge_observed(op_of(false), o);
                }
                // The same axis on the path the kernel really writes (2287ebae):
                // a symlink in the text can land a NEW file in `/etc` that the
                // lexical check above never sees.
                let landing_undetermined =
                    match real_system_path_observed("redirect", &physical, ctx) {
                        Ok(Some(o)) => return judge_observed(op_of(false), o),
                        Ok(None) => None,
                        Err(why) => Some(why),
                    };
                // RECOVERABILITY runs FIRST (operator ruling 2026-09-09). The two
                // verdicts this precedes — the confined ask and the flat deny —
                // fired 63 times across 25 transcripts, and neither had ever asked
                // the only question that decides whether the write costs anything:
                // are these bytes recoverable afterwards? The deny even asserted
                // `truncates and overwrites an existing file` while NOTHING in the
                // crate checked existence — a §4 divergence between the reason a
                // human reads and the finding actually made.
                //
                // Order matters. Confinement is a LOCATION answer ("inside your
                // own tree"), which is weaker than a RECOVERY answer ("git holds
                // these bytes"): a scratch file with an hour of uncommitted work in
                // it is confined and still unrecoverable, while a tracked, clean
                // file outside the session root is recoverable and worth nobody's
                // attention. Asking recovery first lets the strong answer win.
                //
                // The protected-path check above already ran and is a SEPARATE
                // axis: a gate/config file is surfaced however recoverable it is,
                // because a silently disabled gate voids every later verdict. Only
                // targets that cleared it reach here.
                // Probed under the name the kernel opens, not the spelling, and
                // the LOCATION axes below ask about that same name
                // (`dequoted_target_recovery`, backlog 021e6161).
                let (located, recovery) =
                    dequoted_target_recovery(&target, ctx.raw_base.as_deref());
                // An unquoted glob is not one absent path: placed by its parent
                // (literal-dir glob ruling 2026-11-19, as `tee`; 2e704124).
                let recovery = if !has_unquoted_glob(&target) {
                    recovery
                } else {
                    match tee::redirect_glob_placement(&target, ctx) {
                        tee::GlobPlacement::AllowCell => recovery,
                        tee::GlobPlacement::Legacy => crate::reversible::Recovery::Undetermined(
                            format!("`{target}` is a glob that may expand to an existing file"),
                        ),
                        tee::GlobPlacement::Unresolved => {
                            line_level_asks.push(redirect_call::glob_unplaced(">", &target));
                            continue;
                        }
                    }
                };
                // RECOVERABLE **AND MINE**. Recoverability alone used to allow, and
                // that was a fail-open across project boundaries: any git-tracked
                // file in ANY checkout on this machine probes as recoverable, so
                // `echo x > <other project>/CLAUDE.md` was silently ALLOWED while
                // the same write inside this session's own tree was merely asked
                // about. Measured 2026-09-14 against 0.2.63.
                //
                // Operator ruling (2026-09-14): work inside THIS project that git
                // can restore may run unattended; another project is someone
                // else's tree and is an Ask whose recommended answer is "do not
                // run". "git can undo it" answers the COST question, not the
                // WHOSE-TREE question, so both must hold to skip the prompt.
                let runs_unattended = match recovery {
                    // Nothing to lose, and that is true in ANY tree: a file that
                    // does not exist has no prior bytes for the write to destroy.
                    // Gating this on confinement was wrong and regressed
                    // `bg2_system_dir_rule_does_not_swallow_ordinary_absent_targets`
                    // — the location question only arises once there are bytes.
                    // ...unless where it really lands could not be determined: then
                    // the system-directory axis above did not actually look, and
                    // "could not check" is not "clean" (CLAUDE.md §3).
                    crate::reversible::Recovery::NothingToDestroy => {
                        if let Some(why) = &landing_undetermined {
                            line_level_asks.push(redirect_call::judge(
                                op_of(false),
                                crate::facts::redirect::class::LANDING_UNDETERMINED,
                                format!(
                                    "'> {target}' creates a file, and {why} — blastguard cannot \
tell whether it lands in a system directory"
                                ),
                            ));
                            continue;
                        }
                        true
                    }
                    // THIS is the whose-tree case. Any git-tracked file in ANY
                    // checkout on the machine probes as restorable, so before this
                    // gate `echo x > <other project>/CLAUDE.md` was silently
                    // ALLOWED while the same write inside this session's own tree
                    // was merely asked about (measured 2026-09-14 against 0.2.63).
                    // "git can undo it" answers the COST question, not the
                    // WHOSE-TREE one, so both must hold to skip the prompt.
                    //
                    // A linked worktree checkout under this session's worktree
                    // storage roots is this session's tree too (user ruling
                    // 2026-10-03: refusing edits inside a worktree is itself the
                    // defect), even when the session runs in the main tree and the
                    // checkout is therefore not one of its safe roots. Judged by
                    // `Ctx::in_worktree_checkout_for_redirect`: absolute target, one plain command
                    // or an inert `&&` prefix (#1625), no symlink below the checkout.
                    crate::reversible::Recovery::RecoverableFromGit => {
                        ctx.confined_root("redirect", &[located.as_str()]).is_some()
                            || ctx.in_worktree_checkout_for_redirect(&located, rcmd, seg_idx)
                    }
                    // An existing file whose bytes git does not hold, but which
                    // sits in a fixed temp root (`/tmp`, `/private/tmp`; never
                    // `$TMPDIR`) outside any git tree: disposable work (user ruling
                    // 2026-10-28: a truncating redirect inside /private/tmp is
                    // recoverable work and must not ask). Only for a fully
                    // determined placement — see `temp_disposable_redirect_target`;
                    // and never when where it really lands could not be determined.
                    crate::reversible::Recovery::Unrecoverable(_) => {
                        landing_undetermined.is_none()
                            && temp_disposable_redirect_target(&located, ctx)
                    }
                    // Undetermined keeps falling through, per CLAUDE.md §3, and so
                    // does every Unrecoverable target the arm above refuses.
                    _ => false,
                };
                if runs_unattended {
                    continue;
                }
                // NOT SPLIT THREE WAYS HERE, deliberately. `Undetermined` and
                // `Unrecoverable` both fall through to the Deny below, so this arm
                // blocks exactly the set 0.2.58 blocked minus the recoverable ones
                // — it never turns a former Deny into something weaker.
                //
                // Splitting them was tried and backed out. By `model.rs`'s own
                // doctrine an undetermined answer is a refusal and refusals are
                // `Ask`, which would also make an unplaceable `$TMPDIR` target
                // passable instead of a dead end. But every relative target in an
                // unscoped `detect::detect` call is undetermined for want of a cwd,
                // so the split moved about a dozen established denies to asks —
                // relitigating deny-vs-ask for a whole class this change had no
                // need to touch, and buying nothing measurable (2067 real commands:
                // 163 non-allow either way, the split only shifting 24 of them from
                // deny to ask). The distinction is still visible: the reason text
                // says which answer was reached, and `rule_id` files them under
                // different ids.
                // LOCATION axis. Safe to consult for every target that reaches
                // here: `place_redirect_target` has already re-expressed a relative
                // target against the cwd its segment runs in (or refused it above),
                // so `cd /usr && echo x > lib/f` is judged as `/usr/lib/f` and can
                // no longer come out "confined" to the session tree.
                if let Some(root) = ctx.confined_root("redirect", &[located.as_str()]) {
                    line_level_asks.push(redirect_call::judge(
                        op_of(false),
                        crate::facts::redirect::class::CONFINED,
                        confined::confined_ask_reason(
                            "truncating redirect",
                            &root,
                            &[located.as_str()],
                        ),
                    ));
                    continue;
                }
                // A recoverable target only reaches here when the whose-tree check
                // above failed, so the reason names that — it is why this refuses
                // (backlog 2dc70bc5: the bare description used to say the gate
                // "does not refuse or ask about" the very path it was refusing).
                let observed = match recovery {
                    crate::reversible::Recovery::RecoverableFromGit => format!(
                        "{}, but not one of this session's trees (neither inside its safe roots \
nor a recognised worktree checkout), so git being able to restore it does not make the \
overwrite this session's to make",
                        recovery.describe()
                    ),
                    _ => recovery.describe(),
                };
                let reason = redirect_call::existing_detail(&target, &observed);
                // User ruling R2 (2026-10-14): inside interpreter PROGRAM TEXT a
                // redirect whose target cannot be determined is not denied here;
                // it is handed back to `interpreter_code_verdict`, which resolves
                // it to an Ask (never Allow) unless the program holds a Deny. Only
                // the undeterminable-target rows qualify — an existing
                // unrecoverable target (`/etc/hosts`) is a definite finding and
                // still denies. See `Ctx::program_text_redirects`.
                if let Some(sink) = ctx.program_text_redirects {
                    if matches!(recovery, crate::reversible::Recovery::Undetermined(_))
                        && redirect_target_undeterminable(&target, ctx.raw_base.as_deref())
                    {
                        sink.rows.borrow_mut().push(reason);
                        continue;
                    }
                    if sink.redirects_are_data {
                        continue; // #1626: Python data, see `ProgramTextSink`
                    }
                }
                // The same ruling at LINE level (4a1cf1ad): this `>` sits in the
                // body of a quoted here-document handed to a code interpreter, so
                // it is program text the shell never parses. Ask with the marker,
                // never Allow; a Deny elsewhere on the line still wins.
                if matches!(recovery, crate::reversible::Recovery::Undetermined(_))
                    && redirect_target_undeterminable(&target, ctx.raw_base.as_deref())
                    && seg_idx.is_some_and(|i| program_body.get(i) == Some(&true))
                {
                    line_level_asks.push(recommend_against(redirect_call::judge(
                        op_of(false),
                        crate::facts::redirect::class::INTERPRETER_BODY,
                        format!(
                    "the body of a quoted here-document fed to a code interpreter contains a `>` \
that a shell would read as a redirect whose target cannot be determined ({reason}); the shell \
does not parse that body, but blastguard cannot show the program does not use it as one."
                        ),
                    )));
                    continue;
                }
                return redirect_call::judge(
                    op_of(false),
                    crate::facts::redirect::class::EXISTING,
                    reason,
                );
            }
        }
    }

    // 2b. APPEND redirects (`>>`, `&>>`). Appending does not truncate, so it is
    //     ordinarily allowed and deliberately skipped by `redirect_targets` —
    //     but "does not truncate" is a statement about the file's old bytes,
    //     not about blast radius. One appended line is enough to add a hook
    //     entry to a settings file or a command to `.githooks/pre-commit`, so a
    //     PROTECTED target is denied regardless of the append/truncate
    //     distinction. Ordinary appends (`echo x >> /tmp/log`) stay allowed.
    //
    //     The target is resolved exactly like the truncating one above
    //     (a83802ad): `P=/etc/fstab; echo x >> $P` names `/etc/fstab`, and
    //     judging the raw `$P` token instead let it through every axis.
    let append_segments = append_target_occurrences(rcmd);
    for (occurrence, raw_target) in line_append_targets(rcmd).into_iter().enumerate() {
        let seg_idx = append_segments
            .as_ref()
            .and_then(|occ| occ.get(occurrence))
            .map(|(seg_idx, _)| *seg_idx);
        for target in redirect_target_candidates(rcmd, seg_idx, &seg_cwds, raw_target) {
            let physical = physical_redirect_spelling(seg_idx, &seg_cwds, &target);
            let target = match place_redirect_target(rcmd, seg_idx, &seg_cwds, target) {
                Ok(placed) => placed,
                Err(raw) => {
                    // Unplaced: lexical only, as for `>` above.
                    if let Some(o) = protected_path_lexical_observed(ctx, "append redirect", &raw) {
                        return judge_observed(op_of(true), o);
                    }
                    line_level_asks.push(redirect_call::unplaceable(">>", &raw));
                    continue;
                }
            };
            if let Some(o) = protected_path_observed_at(ctx, "append redirect", &target, &physical)
            {
                return judge_observed(op_of(true), o);
            }
            if let Some(deny) = ast::redirect_glob_deny_target(&target, true, ctx.scope) {
                return deny;
            }
            // ...and command-running config the lifted protected axis does not
            // stop (outside the own checkout; there only settings, user ruling
            // 2026-11-20; the `tee -a` twin is in `tee.rs`).
            if tee::redirect_names_command_running_config(&target, ctx) {
                line_level_asks.push(redirect_call::command_config(">>", "appends to", &target));
            }
            let landing =
                relink::redirect_landing(ctx, ">>", rcmd, seg_idx, &seg_cwds, target, physical);
            let (target, physical) = match landing {
                relink::Step::Judge(t, p) => (t, p),
                relink::Step::Decided(d) => return d,
                // Recorded, and the spelled target is still judged below (see `>`).
                relink::Step::Ask(a, t, p) => {
                    line_level_asks.push(a);
                    (t, p)
                }
            };
            // The system-directory axis does not care about the truncate/append
            // distinction either: `>>` is how a `paths.d` entry or an
            // `authorized_keys` line gets added, and one appended line is the
            // whole payload.
            if let Some(o) = system_path_observed("append redirect", &target, ctx) {
                return judge_observed(op_of(true), o);
            }
            // ...and on the path the kernel really writes (2287ebae): a symlink in
            // the text hides the system directory from the lexical check.
            match real_system_path_observed("append redirect", &physical, ctx) {
                Ok(Some(o)) => return judge_observed(op_of(true), o),
                Ok(None) => {}
                Err(why) => line_level_asks.push(redirect_call::judge(
                    op_of(true),
                    crate::facts::redirect::class::LANDING_UNDETERMINED,
                    format!(
                        "'>> {target}' appends to a path whose real location is unknown ({why}) — \
blastguard cannot tell whether it lands in a system directory"
                    ),
                )),
            }
            // A target that is STILL an expansion after resolution names no path
            // either axis above could place, so both answered "not mine" without
            // having looked (`echo x >> $SOMEWHERE` with `SOMEWHERE` from the
            // environment). "Could not check" is not "clean" (CLAUDE.md §3): Ask,
            // recorded rather than returned so a Deny elsewhere on the line wins.
            if has_unresolvable_expansion(&target) {
                line_level_asks.push(redirect_call::judge(
                    op_of(true),
                    crate::facts::redirect::class::RUNTIME_TARGET,
                    format!(
                        "'>> {target}' appends to a path that only exists at run time — blastguard \
cannot tell whether it is a protected gate/config file or a system directory"
                    ),
                ));
            }
        }
    }

    // 3. Per-command-segment analysis. Ranked: a Deny in ANY segment outranks
    //    an Ask in any other (see `VerdictAcc`).
    //
    // BG-cwd (verified bypass, ea1355f5): every rule above (and every rule
    // `analyze_segment` reaches) judges ONE segment's operands as literal
    // path TEXT, with no memory of what an EARLIER segment on the same line
    // did to the shell's working directory. Every protected pattern in
    // `exclude.rs` is path-shaped, so `cd .githooks && rm pre-commit` never
    // matched any of them: `.githooks` alone (the `cd` operand) touches a
    // protected path and is read-only, so it is exempt; `pre-commit` alone
    // (the `rm` operand) is a bare basename — and `./pre-commit`/
    // `sub/../pre-commit` are relative operands of the same shape — that
    // match no protected glob on their own. Neither segment, judged
    // independently, is the direct-path form
    // `rm .githooks/pre-commit` that every rule above already denies.
    //
    // `cwd`/`aliases` are threaded through the loop below (not recomputed per
    // segment) so a `cd`/`pushd` — or a `ln -s` alias resolved through one —
    // in an EARLIER segment is visible to a LATER one; see
    // `advance_cwd_and_rewrite`.
    let mut acc = VerdictAcc::default();
    // Fold in the line-level Asks collected above, now that there is an
    // accumulator to rank them against.
    for ask in line_level_asks {
        if let Some(deny) = acc.record(ask) {
            return deny;
        }
    }

    // 2c. Egress across `|` pipelines: a fetch/decode stage feeding a
    // shell/interpreter stage downstream of it. Run BEFORE the per-segment
    // loop below (which judges each segment in isolation and cannot see this
    // cross-segment relationship) so a Deny here outranks whatever the
    // per-segment loop finds, per `VerdictAcc`. See `analyze_pipe_egress`.
    if let Some(deny) = acc.record(analyze_pipe_egress(cmd)) {
        return deny;
    }

    // 2c-bis. The stdin MIRRORS of an inline-eval invocation: a here-document
    // body or a pipe delivering the program. Cross-segment for the same reason
    // 2c is — the per-segment loop sees tokens only, so the body and the
    // upstream stage are invisible to it. See `analyze_interpreter_stdin_exec`.
    if let Some(deny) = acc.record(analyze_interpreter_stdin_exec(cmd, depth, ctx)) {
        return deny;
    }

    // 2d. Egress via process substitution (`bash <(curl …)`): the same
    // remote-exec sink as 2c's `|` pipeline, reached through an ARGUMENT
    // instead of a pipe, so 2c cannot see it. See
    // `analyze_process_substitution_egress`.
    if let Some(deny) = acc.record(analyze_process_substitution_egress(cmd)) {
        return deny;
    }

    // 2e. Egress via here-string (`bash <<<"$(curl …)"`): the here-string
    // mirror of 2d's process-substitution scan, reached through the `<<<`
    // redirection operator instead of a `<(...)` argument. See
    // `analyze_here_string_egress`.
    if let Some(deny) = acc.record(analyze_here_string_egress(cmd)) {
        return deny;
    }

    // ENUMERATED, so `unknown_wrapper_ask` can ask `resolve_expanded_command_word` what an
    // expansion-valued command word in THIS segment was assigned by an EARLIER one; `seg_idx` is
    // the index in `split_segments(ln)`. Compound syntax (`for … in`, `do`, `{`, `case`
    // patterns) is separated from the command each segment runs (`compound_views`). `ln` is
    // `cmd`, or for a `python3 - <<'EOF'` body its prose string text blanked (b0de2710, see
    // `heredoc::python_stdin_segment_view`); every rule above and below this loop reads `cmd`.
    let line_view = heredoc::python_stdin_segment_view(cmd);
    let ln: &str = line_view.as_deref().unwrap_or(cmd);
    let views = compound_views(ln);
    // The cwd, alias table and subshell-group bookkeeping, one walk for the line and one per
    // quoted here-document body (backlog 547cf2f6); see `CwdWalks` and `segment_cwd_states`.
    let mut walks = CwdWalks::new(ln, &views);
    // `for`/`select` variables bound so far on this line; see `loop_variants`.
    let mut bindings: Vec<LoopBinding> = Vec::new();
    let line_cwds = segment_cwd_states(ln);
    // Once per line, not per segment (backlog 3c1a3f35): see
    // `relink::line_names_relink_verb`.
    let line_relinks = relink::line_names_relink_verb(ln);
    for (seg_idx, seg) in split_segments(ln).into_iter().enumerate() {
        let walk = walks.walk_for(seg_idx);
        let cwd = walk.cwd.clone();
        // The base for THIS segment's relative operands is the cwd state as it
        // stands BEFORE the segment runs — the same state
        // `advance_cwd_and_rewrite` rewrites the segment against — so it is
        // computed before `cwd` is advanced. See `Ctx` for why a resolved `cd`
        // moves only one of the two bases.
        let seg_ctx = match &cwd {
            CwdState::Root => ctx.clone(),
            CwdState::Known(dir) => ctx.after_cd(dir),
            CwdState::Unknown => ctx.after_unknown_cd(),
        };
        // A view that does not line up with this segment would mean the two
        // splitters disagree; judge the raw segment exactly as before rather
        // than a view of some other text.
        let (command, data, binding) = match views.get(seg_idx) {
            Some(v) => (v.command.as_str(), v.data.as_str(), v.binding.clone()),
            None => (seg.as_str(), "", None),
        };
        if !data.trim().is_empty() {
            if let Some(deny) = acc.record(analyze_expanded_data(data, depth, &seg_ctx)) {
                return deny;
            }
        }
        if let Some(b) = binding {
            bindings.push(b);
        }
        let cwd_before = cwd;
        let aliases_before = walk.aliases.clone();
        walk.scopes.enter(views.get(seg_idx));
        let (effective_seg, extra, next_cwd) =
            advance_cwd_and_rewrite(command, &cwd_before, &mut walk.aliases);
        walk.cwd = walk
            .scopes
            .leave(views.get(seg_idx), &cwd_before, next_cwd)
            .0;
        // The same segment once more for every value its loop variables take
        // (see `loop_variants`), IN ADDITION to the judgement of the text as
        // written below — so this can only add verdicts, never remove one.
        match loop_variants(command, &bindings) {
            LoopVariants::Unbound => {}
            LoopVariants::TooMany { name, count } => {
                let mut facts = crate::facts::analysis_limit::AnalysisLimitFacts::new(
                    crate::facts::analysis_limit::class::LOOP_VARIANTS_TOO_MANY,
                );
                facts.name = name.to_string();
                facts.count = count.to_string();
                facts.limit = MAX_LOOP_VARIANTS.to_string();
                if let Some(deny) = acc.record(analysis_call::judge(&facts)) {
                    return deny;
                }
            }
            LoopVariants::Variants(variants) => {
                for variant in variants {
                    let mut variant_aliases = aliases_before.clone();
                    let (variant_seg, variant_extra, _) =
                        advance_cwd_and_rewrite(&variant, &cwd_before, &mut variant_aliases);
                    if let Some(d) = variant_extra {
                        if let Some(deny) = acc.record(d) {
                            return deny;
                        }
                    }
                    if let Some(deny) =
                        acc.record(analyze_segment(&variant_seg, depth, ln, seg_idx, &seg_ctx))
                    {
                        return deny;
                    }
                    if let Some(d) = high_blast_outside_tree_rm(&variant_seg) {
                        if let Some(deny) = acc.record(d) {
                            return deny;
                        }
                    }
                }
            }
        }
        if let Some(extra_decision) = extra {
            if let Some(deny) = acc.record(extra_decision) {
                return deny;
            }
        }
        // Target operands another segment relinks, judged where they land
        // (relink.rs); first, so a landing's Deny names that landing.
        let landed = if line_relinks {
            relink::operand_landing_verdict(command, ln, seg_idx, &line_cwds, depth, ctx, &seg_ctx)
        } else {
            Decision::Allow
        };
        if let Some(deny) = acc.record(landed) {
            return deny;
        }
        if let Some(deny) = acc.record(analyze_segment(
            &effective_seg,
            depth,
            ln,
            seg_idx,
            &seg_ctx,
        )) {
            return deny;
        }
        // High-blast Ask tier (C): an outside-tree rm/unlink. Judged on
        // `effective_seg` (the cwd-resolved segment, same input
        // `analyze_segment` just used above), not the raw one — see
        // `high_blast_outside_tree_rm`'s doc comment for why that matters.
        if let Some(d) = high_blast_outside_tree_rm(&effective_seg) {
            if let Some(deny) = acc.record(d) {
                return deny;
            }
        }
    }

    // 4. High-blast Ask tier (A, B): novel, narrowly-bounded
    // destructive/irreversible shapes with no rule arm above (git
    // force-push, schemeless curl/wget upload). Run LAST so any Deny already
    // recorded above (including from this same loop) outranks it — see
    // `analyze_high_blast_tier`.
    if let Some(deny) = acc.record(analyze_high_blast_tier(cmd)) {
        return deny;
    }

    acc.finish()
}

/// Judge ONE `;`/`&&`/`|`-separated segment of a command line.
///
/// `line`/`seg_idx` locate this segment inside the command line it came from,
/// and exist for two consumers: [`unknown_wrapper_ask`]'s head check (reads an
/// expansion-valued command word back off EARLIER segments, see
/// [`resolve_expanded_command_word`]) and `find_xargs::xargs_feed_decision` (reads
/// the stage that feeds an `xargs rm`). Nothing else here uses them.
fn analyze_segment(seg: &str, depth: usize, line: &str, seg_idx: usize, ctx: &Ctx<'_>) -> Decision {
    analyze_segment_with(seg, depth, line, seg_idx, ctx, false)
}

/// [`analyze_segment`]; `skip_word_deny` skips the whole-word range-Deny
/// (`privilege_call::word_deny`) so the wrapped command is judged on its own.
fn analyze_segment_with(
    seg: &str,
    depth: usize,
    line: &str,
    seg_idx: usize,
    ctx: &Ctx<'_>,
    skip_word_deny: bool,
) -> Decision {
    // The shell brace-expands before it runs anything: judge the expanded word
    // list (backlog 66e7a741, 46145358). The one place; see `brace_words`.
    let braces = brace_words::expand_segment(seg);
    if let brace_words::SegmentBraces::Expanded(expanded) = &braces {
        return analyze_segment(expanded, depth, line, seg_idx, ctx);
    }
    let raw_tokens = split_substitution_opening_assignments(seg.split_whitespace().collect());
    // Every rule below reads quoted option words as their unquoted twins
    // (`'--output=/x'` is `--output='/x'`); see `option_words`.
    let option_words = option_words::OptionWords::new(&raw_tokens);
    let tokens = option_words.tokens();
    let mut acc = VerdictAcc::default();
    if !skip_word_deny {
        if let Some(deny) = privilege_call::word_deny(&tokens) {
            // A whole-word Deny (sudo/su/doas, ...) hides the wrapped command.
            // Judge that command on its own too: when IT is a system-harm Deny
            // the harm mark must survive (a marked Deny is never downgraded on
            // repeat). Otherwise the whole-word Deny stands unchanged.
            if !deny.is_system_harm() {
                let inner = analyze_segment_with(seg, depth, line, seg_idx, ctx, true);
                if inner.is_system_harm() {
                    return inner;
                }
            }
            return deny;
        }
    }
    if let Some(ask) = option_words.undetermined() {
        let _ = acc.record(ask);
    }
    if matches!(braces, brace_words::SegmentBraces::TooMany) {
        let _ = acc.record(brace_words::too_many_ask());
    }

    // D2: a wrapper that takes a shell command string via `-c` (flock) runs that
    // string through `sh -c`. Re-analyse it exactly like a shell's own `-c`
    // payload. Scanned position-independently so both `flock FILE -c '…'` and
    // `flock -c '…' FILE` are covered.
    if depth < MAX_SHELL_DEPTH {
        for (i, t) in tokens.iter().enumerate() {
            if takes_shell_command_flag(&normalized_command(t)) {
                let rest = &tokens[i + 1..];
                // Both spellings of flock's command flag: the short `-c` (via
                // `dash_c_payloads`) and the long `--command`/`--command=…`.
                let mut payloads = dash_c_payloads(rest, Some(seg));
                if let Some(pos) = rest
                    .iter()
                    .position(|t| *t == "--command" || t.starts_with("--command="))
                {
                    // Detached long form `--command <payload>`: payload is the
                    // token(s) AFTER the flag.
                    payloads.extend(payloads_after(rest, pos, Some(seg)));
                    // Attached long form `--command=<payload>`: the value is
                    // glued to the flag token by `=`. Reconstruct it so the
                    // same candidate logic applies — otherwise the inline value
                    // is never extracted and `flock /l --command='rm -rf /'`
                    // stayed Allow at depth 0 (138607bc).
                    if let Some(eq) = rest[pos].find('=') {
                        let inline = &rest[pos][eq + 1..];
                        payloads.extend(inline_command_payloads(rest, pos, inline, Some(seg)));
                    }
                }
                for payload in payloads {
                    // Shell-eval position: an unresolvable command word here is
                    // an Ask, not a silent Allow.
                    if let Some(deny) = acc.record(analyze_shell_payload(&payload, depth, ctx)) {
                        return deny;
                    }
                }
                // Backstop for backslash-over-escaped `flock -c` payloads that
                // defeat the structured extraction above (99b506b7, twin of the
                // shell `-c` arm). See `denoised_eval_rescan`.
                if let Some(deny) = acc.record(denoised_eval_rescan(&rest.join(" "), depth, ctx)) {
                    return deny;
                }
            }
        }
        // daf7611b: `env -S "<line>"` splits ONE quoted operand into a command
        // line and execs it; `command_candidates` never reads that operand as
        // a command word, so it is extracted here. Only where `env` is a
        // program word as parsed (`program_word_positions`): `env` inside a
        // quoted argument (`--title "x env -S"`) is text, never run.
        for i in words::program_word_positions(&tokens) {
            if normalized_command(tokens[i]) != "env" {
                continue;
            }
            let Some(verdict) =
                executors::env_split_string_verdict(&tokens[i + 1..], seg, depth, ctx)
            else {
                continue;
            };
            if let Some(deny) = acc.record(verdict) {
                return deny;
            }
        }
        // 675eb991: `GIT_PAGER='rm -rf ~/x' git log` — an environment
        // variable whose value a program runs as a command line. See
        // `executors::env_exec_var_verdict`.
        if let Some(deny) = acc.record(executors::env_exec_var_verdict(seg, line, depth, ctx)) {
            return deny;
        }
        // 06345780: a `$(...)`/backtick body is EXECUTED to produce its text,
        // wherever it stands — command word, operand, assignment value or
        // inside double quotes. Judge each body with the full analyser, so
        // `echo $(rm -rf ~/work)` gets the verdict `rm -rf ~/work` gets. The
        // egress scans (`command_substitution_payloads`) only ever asked
        // "does it fetch/decode?", which left every other destructive body
        // unexamined. See `executed_substitution_payloads`.
        for payload in executed_substitution_payloads(seg) {
            if let Some(deny) = acc.record(analyze_shell_payload(&payload, depth, ctx)) {
                return deny;
            }
        }
    } else {
        // Cap reached: the recursion above did NOT run, so this segment was not
        // fully analysed. Record the unfinished-analysis Ask into `acc` rather
        // than returning early, so a Deny found by a later non-recursive rule in
        // this same function still outranks it (see `VerdictAcc::record`).
        let _ = acc.record(depth_exhausted());
    }

    // Memory rule: backticks in a double-quoted note / commit message are
    // command-substituted and silently eaten. Recorded (not returned) so a
    // Deny elsewhere on the segment still outranks this Ask.
    if let Some(ask) = backtick_text::backtick_in_double_quoted_text(seg) {
        let _ = acc.record(ask);
    }

    // `seg` too: commands inside its `$(…)` bodies see this line's variables (e5a8fcc2).
    if let Some(deny) = acc.record(rm::known_path_harm(&tokens, seg, line, seg_idx, ctx)) {
        return deny;
    }
    // The feed verdicts come BEFORE the command-word loop: a feed from a system
    // directory is a MARKED Deny, and the loop's plain shape Deny of the same
    // `xargs rm -rf` (which cannot see the producer) would otherwise win and
    // lose the mark.
    if let Some(deny) = acc.record(find_xargs::xargs_feed_decision(&tokens, line, seg_idx, ctx)) {
        return deny;
    }
    if let Some(deny) = acc.record(find_xargs::parallel_feed_decision(&tokens, line, seg_idx)) {
        return deny;
    }
    // D3: every candidate command word; deny if ANY is destructive (`command_candidates`).
    for idx in command_candidates(&tokens) {
        if let Some(ask) = readonly::ack_exported_ask(&tokens, idx, line, seg_idx) {
            if let Some(deny) = acc.record(ask) {
                return deny; // a700901f: an earlier segment set ACK_PAGER
            }
        }
        if let Some(deny) = acc.record(harm_mark::analyze_command_at(
            &tokens,
            idx,
            depth,
            Some(seg),
            ctx,
        )) {
            return deny;
        }
    }

    // ASK-2: an UNRECOGNISED wrapper standing in front of a destructive command
    // line. See `unknown_wrapper_ask`.
    if let Some(deny) = acc.record(unknown_wrapper_ask(&tokens, seg, depth, line, seg_idx, ctx)) {
        return deny;
    }

    interpreter::python_body_segment_verdict(line, seg_idx, acc.finish())
}

/// ASK-2: an unrecognised command word standing in front of something that
/// parses as a DESTRUCTIVE command line.
///
/// `command_candidates` only widens the candidate set behind a KNOWN wrapper
/// name (`sudo`, `env`, `timeout`, …). Behind anything else it returns the head
/// position alone, so `my-cleanup-wrapper rm -rf /some/path` resolved to the
/// single word `my-cleanup-wrapper`, matched no rule arm, and was ALLOWED with
/// its payload never examined. The wrapper list cannot be completed — a local
/// script, a `just` recipe or a `Makefile` shim is a wrapper blastguard has
/// never heard of.
///
/// It is NOT a Deny: unlike `sudo`, we do not know that this program execs its
/// arguments at all. It genuinely is the unknown middle, so it asks.
///
/// Narrowness, which is the whole difficulty here:
///   * the head must be UNRECOGNISED — every rule arm and every known wrapper
///     has already had its say above, and a Deny from there outranks this.
///     A read-only head (`grep`, `echo`, `cat`, …; see
///     `readonly::argv_is_data_only`) is not an unknown head for this purpose:
///     its operands are data, so it never asks;
///   * only ONE tail is examined: the first token after the head that is not a
///     flag, not empty, and not the opening fragment of a quoted STRING
///     (`opens_unclosed_quote`, so `mytool -x 'rm -rf' file` reads `'rm` as the
///     DATA it is and never asks);
///   * that tail must itself analyse to a full DENY. `mytool report.txt`,
///     `cargo test`, `npm run build`, `gh pr list` all analyse to Allow and are
///     silent. Only a genuinely destructive command line behind an unknown word
///     asks.
///
/// Examining exactly one tail (rather than every position, as
/// `command_candidates` does behind a known wrapper) also keeps the fan-out at
/// one child per segment. That matters: fanning out per position is what made
/// the recursion tree exponential in D4.
///
/// Missing an ask because the real payload sat at a position this scan skipped
/// is not a regression — that case was, and remains, the pre-existing Allow.
fn unknown_wrapper_ask(
    tokens: &[&str],
    seg: &str,
    depth: usize,
    line: &str,
    seg_idx: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    if depth >= MAX_SHELL_DEPTH {
        return depth_exhausted();
    }
    // Resolve the head exactly as `analyze_segment` did, minus the candidates
    // inside a leading assignment's command substitution (`y=$(a; b) cmd …`,
    // backlog d068ef20): that body is judged as its own command line by
    // `executed_substitution_payloads`, and the head this rule is about is the
    // simple command's own. See `words::outer_command_candidates`.
    let candidates = words::outer_command_candidates(tokens);
    // Behind a known wrapper `command_candidates` returns many positions; this
    // rule is only about the single-candidate (non-wrapper head) shape.
    let [idx] = candidates[..] else {
        return Decision::Allow;
    };
    // CA-blastguard-017 (verified bypass): the command word ITSELF may be an
    // unresolvable expansion (`$RM`, `${RM}`, backtick/`$()` substitution).
    // Falling through to the tail-only destructiveness check below silently
    // assumed a benign program: the tail is only the ARGUMENTS (`-rf /path`),
    // and a bare path/flag list rarely parses as destructive on its own, so
    // `$RM -rf /path` reached Allow with the actual program never examined.
    // This is exactly the condition `unresolvable_command_word` already asks
    // about for shell-eval payloads (`sh -c "$CMD"`) — the top-level command
    // word deserves the same treatment, checked on the RAW token for the same
    // reason `unresolvable_command_word` does (see its own comment).
    //
    // "Unresolvable" is where this arm STARTS, not where it ends: the same
    // command line very often assigns the name a literal a few segments
    // earlier (`BIN=/path/to/tool` … `"$BIN" status`), and then the program
    // this runs IS in the text. `resolve_expanded_command_word` answers that
    // in three values, and only its `Literal` is permissive enough to act on.
    //
    // NOT a command word at all (FP2, backlog ef015a66): a backtick-headed word
    // on a BODY line of a quoted-delimiter here-document read by Python
    // (`python3 - <<'PY'` … `s.replace('a','Run \`x y\`')` … `PY`). The shell
    // does not parse that body, and Python never runs a backtick as a shell
    // command, so nothing ever executes this "command word". The word is then
    // judged like any other unrecognised head below, and the program itself
    // is still audited by `interpreter_code_verdict`. Perl/Ruby/PHP bodies,
    // where a backtick IS a shell substitution, are not covered and keep the
    // Ask.
    let literal_backtick_in_python_body = tokens[idx].starts_with('`')
        && python_program_body_segments(line).get(seg_idx) == Some(&true);
    if has_unresolvable_expansion(tokens[idx]) && !literal_backtick_in_python_body {
        match resolve_expanded_command_word(line, seg_idx, tokens[idx]) {
            // SUBSTITUTIVE, never a skip. The resolved program replaces the
            // expansion token and the rewritten segment goes back through the
            // full rule engine, so `RM=/bin/rm; $RM -rf /path` reaches the same
            // DENY that `rm -rf /path` does.
            //
            // Suppressing the ask here instead — "a literal was found, so stop
            // asking" — would re-open CA-blastguard-017 under a new name: the
            // tail this function goes on to examine is only the ARGUMENTS, and
            // `-rf /path` is a flag and a bare path that does not parse as
            // destructive on its own. That is precisely how the unexamined head
            // reached Allow in the first place.
            //
            // The recursion terminates: `Literal` is only returned for a value
            // that `has_unresolvable_expansion` rejected, so the rewritten head
            // cannot re-enter this arm. `depth + 1` respects `MAX_SHELL_DEPTH`
            // like every other re-analysis in this file, and the guard at the
            // top of this function is the one that stops the descent.
            CommandWordOrigin::Literal(program) => {
                let mut rewritten: Vec<&str> = tokens.to_vec();
                rewritten[idx] = program.as_str();
                let resolved = rewritten.join(" ");
                // The rewritten text is one whole segment, so it is its own
                // line and sits at index 0 of it. Passing the ORIGINAL
                // `(line, seg_idx)` would be wrong: the tokens no longer come
                // from that position.
                let verdict = analyze_segment(&resolved, depth + 1, &resolved, 0, ctx);
                // …but one thing the tokens DID carry from that position is
                // gone, and it is not recoverable here. `advance_cwd_and_rewrite`
                // rewrites a segment's relative operands against the cwd an
                // earlier `cd`/`pushd` established, and it does so only for a
                // head `verb_targets` recognises. `$BIN` is not one, so by the
                // time the head is resolved the operand has already lost its
                // directory prefix. Verified: `cd .githooks; rm pre-commit` is
                // DENIED, while `cd .githooks; BIN=/bin/rm; $BIN pre-commit`
                // re-judges the bare `rm pre-commit` and reached Allow —
                // resolving the head made the verdict WEAKER than spelling it
                // out. The cwd state lives in `detect_bash`'s loop and is not
                // threaded this far, so this arm cannot redo that rewrite; what
                // it can do is refuse to call the result clean. A Deny still
                // wins (it was found on strictly less information than the real
                // command has); anything softer falls back to the Ask this arm
                // owed before the head was resolved.
                if !verdict.is_deny()
                    && cwd_rewrite_was_lost(tokens, &rewritten)
                    && line_changes_cwd_before(line, seg_idx)
                {
                    let head = tokens[idx];
                    let mut facts = crate::facts::analysis_limit::AnalysisLimitFacts::new(
                        crate::facts::analysis_limit::class::CD_REWRITE_LOST,
                    );
                    facts.head = head.to_string();
                    facts.program = program.to_string();
                    return analysis_call::judge(&facts);
                }
                return verdict;
            }
            // Both restrictive answers keep the pre-existing Ask. They are
            // reported separately by the resolver because they are different
            // facts, but this arm owes the same thing to each: it still cannot
            // name the program.
            // MEASURED FRICTION, DELIBERATELY LEFT IN PLACE. This is the single
            // largest ask class in the field — 67 of 223 non-allow verdicts
            // across 25 transcripts (2026-09-09) — and every one of them was a
            // local tool held in a variable: `$B brief --json …`,
            // `"$C/bin/specforge" --help`, `$SF draft --help`. Not one
            // destroyed anything, so by the operator's ruling the gate is
            // spending attention it should not.
            //
            // It is NOT flattened to Allow, because the arm is over-firing, not
            // superfluous: the eleven tests around
            // `a_head_whose_value_the_line_does_not_pin_down_still_asks` show
            // it is what catches `$RM -rf /some/path`, and a delete is not one
            // of the reads and writes the ruling freed. Two narrowings were
            // considered and rejected here rather than shipped:
            //   * allow when the operands are recoverable — makes the verdict
            //     depend on whether a path happens to exist today, so
            //     `$RM -rf ~/work` would be asked about only until the first
            //     time it succeeded;
            //   * allow when no force/recursive flag appears — a denylist of
            //     flags, which is the same unsound shape as the v0.2.57 effect
            //     tokens.
            // The real repair is upstream, in what `CommandWordOrigin` can
            // resolve: most of the 67 are `AssignedButUnknowable` because the
            // value came from `$(mktemp -d)` or contained `$HOME`, and those
            // are paths, not verbs. That is its own measurement and its own
            // change.
            CommandWordOrigin::NoReachingAssignment | CommandWordOrigin::AssignedButUnknowable => {
                let head = tokens[idx];
                return analysis_call::judge_head(
                    crate::facts::analysis_limit::class::COMMAND_WORD_EXPANSION,
                    head,
                );
            }
        }
    }
    if is_recognized_command(&normalized_command(tokens[idx])) {
        return Decision::Allow;
    }
    // A read-only head never runs its operands, so there is no command line
    // behind it to examine: `grep -rn truncate <glob>` has `truncate` as its
    // PATTERN, not as a command. See `readonly::argv_is_data_only`.
    if operands_are_data(&normalized_command(tokens[idx]), &tokens[idx + 1..]) {
        return Decision::Allow;
    }
    // First plausible command-line start behind the unknown head. Redirect
    // punctuation is skipped here and truncates the tail below; see the note on
    // `end` for why.
    //
    // A token that OPENS an unclosed quote begins a quoted STRING, and the
    // whole string — not just that first token — is data. Skipping only the
    // opening token left the scan free to resume INSIDE the string, so
    // `echo 'eval rm -rf /'` skipped `'eval` and then started the tail at `rm`,
    // asking about `echo` over text that is an argument, never a command. So
    // the string runs to the token where the SHELL closes the quote, which
    // `payload::shell_word_token_span` decides by lexing the tokens with
    // backslash escapes honoured (`\"` inside double quotes is a literal `"`,
    // not the closing quote). Backlog 2026-11-14 (printf operand FP): the
    // former scan closed the string at the first token merely CONTAINING the
    // quote char, so the operand `"… \\\"\$PY\\\" -c, find -exec sh -c …"`
    // "closed" at the escaped `\"`, the scan resumed inside the string, and
    // `find -exec sh -c …` — printed text — was judged as a command line.
    //
    // When the lexer cannot close the quote at all (`None`: still open at the
    // end of the segment), the end of the string is undetermined, and the
    // former token-contains-quote reading is kept so this answer is never
    // more permissive than it was before the lexer was consulted.
    let mut start = None;
    let mut j = idx + 1;
    while j < tokens.len() {
        let t = tokens[j];
        if let Some(q) = unclosed_quote_char(t) {
            j += match payload::shell_word_token_span(tokens, j) {
                // The whole shell word (opening fragment through closing
                // fragment) is data.
                Some(span) => span,
                // Unbalanced under the real lexer: the former reading. The
                // closing token ends the string and is data itself; a quote
                // that never closes leaves the whole rest of the line data.
                None => {
                    1 + tokens[j + 1..]
                        .iter()
                        .position(|t| t.contains(q))
                        .map_or(tokens.len() - j - 1, |p| p + 1)
                }
            };
            continue;
        }
        if t.is_empty() || t.starts_with('-') || is_redirect_token(t) {
            j += 1;
            continue;
        }
        start = Some(j);
        break;
    }
    let Some(start) = start else {
        return Decision::Allow;
    };
    // The tail STOPS at the first redirect token (and at a bare operator's
    // target, which is punctuation too). Redirects belong to the outer command
    // line and were already judged in full by the caller before this rule ran;
    // re-analysing them here attributes the OUTER line's redirect to the head,
    // which turned `cargo test 2>&1`, `make >&2` and `echo x >&2` into asks
    // about `cargo` / `make` / `echo`; a destructive REDIRECT is a deny from the
    // outer analysis anyway. The tail is read off `seg` with its newlines
    // (e4523bfd: a one-space re-join let a `#` comment swallow the next line).
    let end = tokens
        .iter()
        .enumerate()
        .skip(start)
        .find(|(_, t)| is_redirect_token(t))
        .map_or(tokens.len(), |(j, _)| j);
    let tail = match payload::reanalysis_text(Some(seg), &tokens[..end], start, tokens[idx]) {
        Ok(tail) => tail,
        Err(undetermined) => return undetermined,
    };
    if tail.trim().is_empty() {
        return Decision::Allow;
    }
    // A DESTRUCTIVE tail asks — and so does an UNDETERMINED one.
    //
    // This used to read `if detect_bash(&tail, depth + 1, ctx).is_deny()`, with the
    // comment: "An Ask from the tail is not propagated: it would already have
    // been reported by whichever construct produced it if that construct were
    // reachable." That is a claim about reachability, and it is false.
    // Measured on 0.2.38, before this change:
    //
    //     dlx rm -rf /                   -> ask
    //     pnpm dlx rm -rf /              -> ALLOW
    //     cargo run rm -rf /             -> ALLOW
    //     myrunner myrunner rm -rf /     -> ALLOW
    //     a b rm -rf /                   -> ALLOW
    //
    // Nothing reports the inner Ask, because the only construct that would have
    // is THIS one, one frame down, and its answer was being discarded here. So
    // prefixing any unrecognised token defeated the unknown-wrapper rule
    // outright, and the comment above documented that as deliberate.
    //
    // The nested Ask is not a weaker signal than a Deny. It is the same
    // sentence this function itself emits — "there is a destructive command
    // line here and I cannot tell whether this verb runs it" — so collapsing it
    // to Allow converts "could not determine" into "fine" (CLAUDE.md 3),
    // through the crate's own recursion rather than through a raw IO edge.
    //
    // An `Allow` tail is still an Allow: `a b ls` analyses `b ls`, gets Allow,
    // and stays Allow. Only the undetermined answer propagates, so this widens
    // what is questioned without widening what is refused.
    //
    // NOT every nested Ask propagates, and the first attempt at this fix showed
    // why. Propagating all of them made `echo $(date 2>&1)` an Ask: the tail
    // `$(date 2>&1)` raises the UNRESOLVABLE-EXPANSION Ask, because in tail
    // position the analyser reads `$(date` as a command word. That doubt is
    // real when an expansion sits in COMMAND position and a misread when it
    // sits in ARGUMENT position, and this frame cannot tell which — so
    // forwarding it would ask about ordinary work on the strength of a
    // distinction not being made. A nested ask from THIS SAME RULE propagates; see `UNKNOWN_VERB_ASK` for
    // why the forward set is that one class and what the other classes still
    // cost.
    let tee_mark = tee::tee_outcome_mark();
    let judge = |t: &str| detect_bash(t, depth, ctx);
    let tail_verdict = words::harm_first_tail(&tail, &tokens[..end], (start, idx), seg, judge);
    tee::drop_unknown_head_tee_outcomes(tee_mark);
    match tail_verdict {
        d if d.is_system_harm() || words::is_exhaustion_ask(&d) => d,
        Decision::Deny(_) => {
            let head = tokens[idx];
            analysis_call::judge_head(
                crate::facts::analysis_limit::class::UNKNOWN_HEAD_DESTRUCTIVE_TAIL,
                head,
            )
        }
        Decision::Ask(inner) if inner.contains(UNKNOWN_VERB_ASK) => {
            let head = tokens[idx];
            let mut facts = crate::facts::analysis_limit::AnalysisLimitFacts::new(
                crate::facts::analysis_limit::class::UNKNOWN_HEAD_UNKNOWN_TAIL,
            );
            facts.head = head.to_string();
            facts.detail = inner;
            analysis_call::judge(&facts)
        }
        Decision::Ask(_) | Decision::Allow => Decision::Allow,
    }
}
mod command_at;
use command_at::analyze_command_at;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod budget_tests;

#[cfg(test)]
mod heredoc_subst_tests;

#[cfg(test)]
mod hookspath_read_tests;

#[cfg(test)]
mod restore_content_tests;
