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
mod brace_reach;
mod brace_words;

/// See [`brace_words::expand_plain_words`].
pub fn expand_brace_line(cmd: &str) -> Option<String> {
    brace_words::expand_plain_words(cmd)
}

mod equals_line;

/// See [`equals_line::expand`].
pub fn expand_equals_line(cmd: &str) -> Option<String> {
    equals_line::expand(cmd)
}

mod budget;
mod complex;
pub use complex::{complex_form, has_mixed_script_word, interp_feed, program_has_verb, InterpFeed};

/// The inline programs (`-c` / `-e` text) of an interpreter command, for [`crate::main_delete`].
pub(crate) fn interpreter_programs<'a>(
    cmd: &str,
    rest: &[&'a str],
) -> Vec<(&'static str, &'a str)> {
    interpreter::literal_scan::programs_of(cmd, rest)
}
mod compound;
mod condukt_call;
mod confined;
mod cwd;
mod env_chdir;
use env_chdir::{env_changes_dir, env_literal_chdir};
mod denoise;
mod deps_lockfile;
mod device_call;
mod echo_script_file;
mod egress_allow;
mod egress_call;
pub mod embedded_shell;
mod executors;
mod file_tool_call;
pub(crate) mod fileops;
pub(crate) mod find_xargs;
mod function_calls;
mod gh_call;
pub(crate) mod git;
#[cfg(test)]
mod git_apply_patch_tests;
mod git_call;
mod harm_mark;
mod here_string_file;
pub(crate) mod heredoc;
mod heredoc_data;
pub mod host_devices;
mod inert;
mod interpreter;
pub mod list_split;
mod lookup_shell;
mod main_writer;
mod option_words;
mod payload;
pub mod physical_dotdot;
mod printf_eval;
mod privilege_call;
mod prod_destructive;
mod profile_layer;
mod program_shape;
mod protected_call;
mod readings;
mod readonly;
mod script_file_decide;
mod secrets;
pub(crate) mod sed_in_place;
mod sed_w;
pub(crate) use executors::env_split_argv;
pub(crate) use sed_w::w_names_use_variable;
mod shell_stages;

/// Wave 2 B4: the deny reason for a production-mutating command (kubectl / helm /
/// terraform / aws / gcloud / psql / mysql / mongosh) when a profile layer enables
/// `prod_destructive`, or when the layers cannot be composed and the line names one
/// of those programs. `None` leaves the line to the other rules. See `prod_destructive`.
/// [`profile_overlay`] over a parsed hook payload (Wave 2 B4/B2; never downgrades a Deny).
pub fn profile_overlay_input(
    decision: Decision,
    input: &harness_core::hook::HookInput,
    command: Option<&str>,
) -> Decision {
    profile_overlay(
        decision,
        input.tool_name.as_str(),
        command,
        input.tool_input.as_ref(),
        &input.cwd,
    )
}

/// Wave 2 profile-layer overlay (B4 `prod_destructive`, B2 `secrets`, B3 `egress_allow`):
/// never downgrades a [`Decision::Deny`]; an Allow/Ask becomes a Deny when an enabled (or
/// undetermined) profile category matches. B2 also covers Read/Grep/Glob; B4/B3 Bash only.
pub fn profile_overlay(
    decision: Decision,
    tool: &str,
    command: Option<&str>,
    tool_input: Option<&Value>,
    cwd: &str,
) -> Decision {
    if matches!(decision, Decision::Deny(_)) {
        return decision;
    }
    let reason = match (tool, command) {
        ("Bash", Some(c)) => profile_layer::bash_deny(c, cwd),
        ("Read" | "Grep" | "Glob", _) => tool_input.and_then(|v| secrets_deny_tool(tool, v, cwd)),
        _ => None,
    };
    match reason {
        Some(r) => Decision::Deny(r),
        None => decision,
    }
}

pub fn prod_destructive_deny(command: &str, cwd: &str) -> Option<String> {
    prod_destructive::deny(command, std::path::Path::new(cwd))
}

/// Wave 2 B2: the deny reason for a `Read` / `Grep` / `Glob` call that names a secret path
/// when a profile layer enables `secrets` (or the layers cannot be composed). `None` leaves
/// the call alone; no profile is read unless a secret path matched. See `secrets`.
pub fn secrets_deny_tool(tool: &str, input: &serde_json::Value, cwd: &str) -> Option<String> {
    secrets::deny_tool(tool, input, std::path::Path::new(cwd))
}

/// Wave 2 B2: the deny reason for a Bash line that reads a secret path or ships a secret
/// over the network under the same profile gate. See `secrets`.
pub fn secrets_deny_bash(command: &str, cwd: &str) -> Option<String> {
    secrets::deny_bash(command, std::path::Path::new(cwd))
}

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
    analyze_perl_in_place, analyze_sed, analyze_sort, analyze_uniq, chmod_mode_and_targets,
    chown_owner_and_targets, dotgit_link_deny, has_glob_meta, home_asset_deny, positional_operands,
    protected_top_deny,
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

pub(crate) use words::wrapped_command_heads;
use words::{
    basename, command_candidates, first_shell_word, foreign_shell_runs_code, has_operand,
    has_short, is_assignment, is_bare_redirect_op, is_exec_wrapper, is_foreign_shell,
    is_long_command_flag, is_redirect_token, is_shell, is_short_flag, normalized_command,
    takes_shell_command_flag, unclosed_quote_char, xargs_shell,
};

use vars::{
    has_unresolvable_expansion, is_shell_identifier, opens_unmodelled_construct, quote_aware_words,
    referenced_variable_name, resolve_expanded_command_word, unquote_literal_value,
    unresolvable_command_word, CommandWordOrigin,
};

use redirect::{
    append_target_occurrences, dequoted_target_recovery, line_append_targets, line_targets,
    physical_redirect_spelling, place_redirect_target, redirect_target_candidates_in,
    redirect_target_is_safe, redirect_target_occurrences, redirect_target_undeterminable,
    redirect_targets,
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
        "Write" => detect_write(tool_input, &Ctx::new(scope, "").for_file_tool()),
        // Edit / MultiEdit / NotebookEdit are partial edits, not full-file
        // destruction, so they are allowed for ordinary files. They are NOT
        // unconditionally allowed: a one-line edit is all it takes to disarm a
        // gate (`.claude/settings.json`, `.githooks/pre-commit`, a shell rc),
        // and "partial" says nothing about blast radius. Classifying the TARGET
        // is what distinguishes the two.
        "Edit" | "MultiEdit" | "NotebookEdit" => {
            detect_edit(tool_input, &Ctx::new(scope, "").for_file_tool())
        }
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
    /// Whether the TOP-LEVEL command may use the deletion-principle verdicts at all — literal
    /// ([`deletion_rm_eligible`]), literal with `.`/`..` operand components resolved physically,
    /// and `/tmp` wildcard — see [`DeletionEligibility`]. Computed once in [`Ctx::new`].
    deletion_rm_eligible: DeletionEligibility,
    /// Whether the TOP-LEVEL command may lift the protected-path rule for a path inside a
    /// linked worktree checkout at all — see [`Ctx::in_worktree_checkout`] and
    /// [`checkout_exempt_eligible`]. Computed once in [`Ctx::new`], carried unchanged.
    checkout_exempt_eligible: bool,
    /// `Some(words after git)` ONLY when the TOP-LEVEL command line (or the `REST` of a
    /// [`literal_cd_and_rest`] line) is ONE plain `git` command ([`git_worktree_eligible`]):
    /// the precondition of the git working-tree-discard `Allow` inside a linked worktree
    /// checkout (user ruling 2026-11-07). The git arm compares it with the words it is
    /// judging, so a NESTED git invocation (an alias body, `bisect run git …`) never
    /// inherits it. Computed once in [`Ctx::new`], carried unchanged.
    git_eligible_rest: Option<String>,
    /// True ONLY when the TOP-LEVEL line is one python stage piped through pure text filters
    /// and nothing else ([`interpreter::python_output_ends_in_filters`], R79-1).
    python_output_is_filtered: bool,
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
    /// Which kind of call site is asking. Only the file TOOLS earn the
    /// auto-memory carve-out of [`exclude::is_transcript_path_for`]; every
    /// other site (all Bash writers) keeps the default and gets none. A typed
    /// field, never a comparison of the display `action` string.
    caller: exclude::CallerKind,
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
            python_output_is_filtered: interpreter::python_output_ends_in_filters(command),
            program_text_redirects: None,
            cwd_prefix: None,
            names_fixed: readings::chain_names_fixed(),
            functions: readings::chain_functions(),
            caller: exclude::CallerKind::default(),
        }
    }

    /// The same context for a file-tool call (Write / Edit / MultiEdit /
    /// NotebookEdit), the one call-site kind that keeps the auto-memory
    /// carve-out.
    fn for_file_tool(self) -> Ctx<'a> {
        Ctx {
            caller: exclude::CallerKind::FileTool,
            ..self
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

/// `cmd` with every string literal and comment of a written Python file body blanked
/// ([`heredoc::python_file_here_document`] shape), when the parser shows no literal of that body
/// can reach a shell or a process (`python_literal_text_never_runs` / `python_program_only_prints`);
/// `None` otherwise (the caller keeps `cmd`). For the command-word rules of the mission filter
/// only (bug 071cc2c6: the text `"never run git clean -fdx"` of a printed message is not a
/// `git clean` of the main checkout); every other rule reads the full body.
pub(crate) fn written_python_literals_blanked(cmd: &str) -> Option<String> {
    let Some(parts) = heredoc::python_file_here_document(cmd) else {
        return python_c_literals_blanked(cmd);
    };
    if !(interpreter::python_program_only_prints(&parts.body)
        || interpreter::python_literal_text_never_runs(&parts.body))
    {
        return None;
    }
    let body = interpreter::python_redirect_view(&parts.body, |_| false)?;
    let (head, tail) = parts.without_body.split_at(parts.head_len);
    Some(format!("{head}{body}{tail}"))
}

/// The `python -c PROGRAM` form of [`written_python_literals_blanked`] (backlog 486c040a, policy
/// spec "interpreter -c body": the parser decides, not the raw text). Each `-c` program the shell
/// parser lists that `python_literal_text_never_runs` proves has no runner / executor / shell
/// reach has its quoted argument replaced by `''`, so the string it holds (`x = 'rm -rf src'`) is
/// not read as the words of an `rm`. `None` (caller keeps `cmd`) when nothing is replaced: the
/// line cannot be listed, the program is not proven, or its source text is not found exactly once
/// as a whole quoted word (fail-closed: the raw text stays judged).
fn python_c_literals_blanked(cmd: &str) -> Option<String> {
    let listed = crate::protected_write::commands_with_dirs(cmd, None)?;
    let mut out = cmd.to_string();
    let mut changed = false;
    for c in &listed {
        let Some(first) = c.words.first() else {
            continue;
        };
        let name = first.trim_matches(['\'', '"']);
        let name = name.rsplit('/').next().unwrap_or(name);
        if !name.starts_with("python") {
            continue;
        }
        let rest: Vec<&str> = c.words[1..].iter().map(String::as_str).collect();
        for (_, program) in interpreter::literal_scan::programs_of(name, &rest) {
            // The Python parser must read the whole program (a syntax error is Undetermined,
            // never "no effect") and find no effect at all; the lexer-level check alone accepts
            // `x = 'rm -rf src' +`.
            let parsed_inert = matches!(
                progeffect::python::analyze(program, &[Some("-c".to_string())]),
                progeffect::Analysis::Known(e) if e.is_empty()
            );
            if !parsed_inert || !interpreter::python_literal_text_never_runs(program) {
                continue;
            }
            let Some(raw) = c
                .words
                .iter()
                .zip(&c.raws)
                .find_map(|(w, r)| (w == program).then_some(r))
            else {
                continue;
            };
            let quoted = raw.len() >= 2
                && ((raw.starts_with('"') && raw.ends_with('"'))
                    || (raw.starts_with('\'') && raw.ends_with('\'')));
            if !quoted || out.matches(raw.as_str()).count() != 1 {
                continue;
            }
            out = out.replacen(raw.as_str(), "''", 1);
            changed = true;
        }
    }
    changed.then_some(out)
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
    // Bug 071cc2c6: the zsh-only Deny is not a mission (KEEP) rule, so the mission filter
    // resolves it to Allow. Returning it BEFORE the rest of the analysis therefore let a
    // `](` inside a heredoc body (`local["rm"]("-rf", "/usr/lib")`) hide a system-harm Deny the
    // rest of the analysis finds. The rest runs too, and a system-harm Deny wins over it.
    // So does any other blocking verdict of the rest whose reason the mission filter KEEPS
    // (backlog cfd258d9: `echo x >!~/.zshrc` -- the rest Asks on the protected-path write, a
    // KEEP rule the filter lifts to Deny, but the non-KEEP zsh-only Deny was returned instead
    // and the filter turned it into Allow). A kept Ask is returned as a Deny with the same
    // reason, so the raw verdict is never looser than the zsh-only Deny it replaces.
    if let Some(deny) = privilege_call::zsh_only_deny(cmd) {
        let rest = detect_bash_after_zsh_scan(cmd, depth, ctx);
        if rest.is_system_harm() {
            return rest;
        }
        if let Decision::Deny(r) | Decision::Ask(r) = &rest {
            if crate::mission::reason_is_kept(r, Some(cmd), ctx.raw_base.as_deref()) {
                return Decision::Deny(r.clone());
            }
        }
        return deny;
    }
    detect_bash_after_zsh_scan(cmd, depth, ctx)
}

/// [`detect_bash_admitted`] after the zsh-only form pre-scan.
fn detect_bash_after_zsh_scan(cmd: &str, depth: usize, ctx: &Ctx<'_>) -> Decision {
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
    // 1a. `.` / `source` after a command off the allowlist (ruling 2026-12-05).
    // The observation is `source_unlisted`; `rules/analysis_limit.toml`
    // (`analysis-limit-source-unknown-content`) decides (backlog 7935b843). The
    // verdict does NOT end the analysis: the rest of the line is judged too, so
    // text this line wrote and then sources is judged as the body it is
    // (`echo 'rm -rf /etc' > x.sh; . ./x.sh`), and a system-harm Deny anywhere
    // on the line outranks this one.
    let source_operand = ast::rustup::source_unlisted(cmd, ctx.raw_base.as_deref(), ctx.scope);
    let rest = detect_bash_rules_after_source(cmd, depth, ctx);
    // The verdict is rendered only when it is the answer: rendering a rule's reason has effects
    // that belong to the verdict returned.
    match source_operand {
        Some(operand) if !matches!(rest, Decision::Deny(_)) => {
            let mut facts = crate::facts::analysis_limit::AnalysisLimitFacts::new(
                crate::facts::analysis_limit::class::SOURCE_UNKNOWN_CONTENT,
            );
            facts.operand = operand;
            stronger(analysis_call::judge(&facts), rest)
        }
        _ => rest,
    }
}

fn detect_bash_rules_after_source(cmd: &str, depth: usize, ctx: &Ctx<'_>) -> Decision {
    // 1. Fork bomb (whitespace-insensitive signature). The signature is read in
    // `device_call`; `rules/destructive_device.toml` decides.
    if let Some(deny) = device_call::fork_bomb(cmd) {
        return deny;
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
        let raw_spelled = raw_target.clone();
        for target in redirect_target_candidates_in(ctx, rcmd, seg_idx, &seg_cwds, raw_target) {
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
            if let Some(deny) =
                redirect_glob_reaches_home_dotfile("redirect", &raw_spelled, &target, ctx)
            {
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
                // Ruling 2026-12-08 (docs/specs/blastguard-policy.md section 1/2):
                // a Bash write is judged at the Edit/Write tools' level, so the
                // main checkout is refused here exactly as `detect_write` does.
                if let Some(why) =
                    crate::main_tree::refusal(ctx.scope, &located, ctx.raw_base.as_deref(), false)
                {
                    // Deferred, not returned: a later alternative of the same word
                    // (`/{1,}etc/x` expands to `/1etc/x` THEN `/etc/x`) may be a
                    // system-directory Deny, which the mission filter keeps while it
                    // gives this refusal up. Returning here let the first spelling
                    // hide the second. The fold below returns it after the scan.
                    line_level_asks.push(protected_call::judge(
                        "redirect",
                        crate::facts::protected::class::MAIN_TREE_REFUSAL,
                        format!("redirect: {why}"),
                    ));
                    continue;
                }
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
                // Ruling 2026-12-08 (docs/specs/blastguard-policy.md section 1/2): the
                // only harm a truncating redirect can do is to a system path, a
                // protected path (both judged above) or the main checkout (judged
                // above). Whose tree an existing file is in, and whether git holds
                // its old bytes, no longer decide anything: the Edit/Write tools do
                // not ask either. What stays refused is a target whose existence or
                // landing cannot be determined (section 1: cannot exclude -> Deny).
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
                    // An existing file in a git work tree.
                    crate::reversible::Recovery::RecoverableFromGit => {
                        landing_undetermined.is_none()
                    }
                    // An existing file git does not hold (outside any git tree), unless
                    // where it really lands could not be determined.
                    crate::reversible::Recovery::Unrecoverable(_) => landing_undetermined.is_none(),
                    // Undetermined keeps falling through, per CLAUDE.md §3.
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
        let raw_spelled = raw_target.clone();
        for target in redirect_target_candidates_in(ctx, rcmd, seg_idx, &seg_cwds, raw_target) {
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
            if let Some(deny) =
                redirect_glob_reaches_home_dotfile("append redirect", &raw_spelled, &target, ctx)
            {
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
        // `env -C DIR cmd` / `env --chdir=DIR cmd` runs `cmd` in DIR, which the
        // cwd walk does not model: a relative operand of `cmd` has no known base
        // (backlog 4c9b5b32 item 27: `env -C {P} dd of=.git/info/lnk` was placed
        // at the session cwd). Restrictive: the base is unknown for the segment.
        // (A plain `env -C /abs cmd` keeps this unknown base too; it is judged
        // against /abs only ADDITIONALLY below -- replacing the base let a nested
        // `env -C /tmp env -C /etc dd of=hosts` through, review fc3c F1.)
        let seg_ctx = if env_changes_dir(&seg) {
            seg_ctx.after_unknown_cd()
        } else {
            seg_ctx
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
        // `env -C /abs cmd`: `cmd` once more with its relative operands placed
        // in /abs, as `cd /abs && cmd` would be -- IN ADDITION to the judgement
        // below, so it can only add verdicts (backlog 4c9b5b32 item 29).
        if let Some((dir, rest)) = env_literal_chdir(&seg) {
            let mut env_aliases = aliases_before.clone();
            let known = CwdState::Known(dir.clone());
            let (env_seg, env_extra, _) = advance_cwd_and_rewrite(&rest, &known, &mut env_aliases);
            if let Some(d) = env_extra {
                if let Some(deny) = acc.record(d) {
                    return deny;
                }
            }
            if let Some(deny) = acc.record(analyze_segment(
                &env_seg,
                depth,
                ln,
                seg_idx,
                &seg_ctx.after_cd(&dir),
            )) {
                return deny;
            }
            if let Some(d) = high_blast_outside_tree_rm(&env_seg) {
                if let Some(deny) = acc.record(d) {
                    return deny;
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
    // User ruling 2026-12-08: an unquoted brace expansion is refused ("rewrite literally"),
    // judged from the parser's own brace-expansion node (`brace_words::has_expansion`).
    if brace_words::has_expansion(seg) {
        // The mission filter drops this (non-KEEP) Deny, so the command the
        // shell actually runs is judged too and a KEEP Deny of it wins
        // (backlog 4c9b5b32 item 35: `env {-C,{P}} dd of=.git/info/lnk` ran dd
        // in {P} while only the dropped brace Deny was returned), like the
        // whole-word wrapper Deny below.
        if let brace_words::SegmentBraces::Expanded(expanded) = brace_words::expand_segment(seg) {
            let inner = analyze_segment(&expanded, depth, line, seg_idx, ctx);
            if inner.is_system_harm() || inner.is_deny() {
                return inner;
            }
        }
        return brace_words::expansion_deny();
    }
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
            // repeat). Any other Deny of the wrapped command also wins over the whole-word
            // Deny: the mission filter drops the (non-KEEP) whole-word reason, so returning it
            // would hide a KEEP Deny such as `sudo mkfs /dev/sda1` (user ruling 2026-12-08:
            // system harm is Deny through any wrapper). Otherwise the whole-word Deny stands.
            if !deny.is_system_harm() {
                let inner = analyze_segment_with(seg, depth, line, seg_idx, ctx, true);
                if inner.is_system_harm() || inner.is_deny() {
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
                if let Some(pos) = rest.iter().position(|t| is_long_command_flag(t)) {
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
    for idx in words::destructive_candidates(&tokens) {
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

mod unknown_head;
use unknown_head::unknown_wrapper_ask;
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

/// docs/specs/blastguard-policy.md section 0 (backlog 5866c8af): an unquoted glob in a redirect
/// target denies when it can match a shell init dotfile directly under HOME (`> ~/.bash*`,
/// `> $HOME/.bash*`), as the same glob does as a `tee` operand. The system / protected axes are
/// judged on the placed target elsewhere in the redirect scan. `raw` is the spelled word (quoting decides whether it is a glob);
/// `placed` is the same target with `~` / `$HOME` / the segment cwd resolved. A glob under a
/// project directory (`src/*.rs`) is not touched.
fn redirect_glob_reaches_home_dotfile(
    action: &str,
    raw: &str,
    placed: &str,
    ctx: &Ctx<'_>,
) -> Option<Decision> {
    if !has_unquoted_glob(raw) {
        return None;
    }
    let mut env = crate::project_policy::hook_env(ctx.raw_base.as_deref().unwrap_or(""));
    if ctx.raw_base.is_none() {
        env.cwd = None;
    }
    crate::project_policy::glob_reaches_home_dotfile(placed, &env).then(|| {
        protected_call::judge(
            action,
            crate::facts::protected::class::GLOB_PROTECTED,
            format!(
                "{action} target `{raw}` is an unquoted glob that can match a shell init dotfile under HOME, so blastguard refuses (spell the path literally)"
            ),
        )
    })
}

/// The git aliases stored in config files (see `fileops::write_targets::stored_aliases`), for the
/// mission filter, which reads the verb a line runs.
pub(crate) fn stored_git_aliases(cwd: Option<&str>) -> Vec<(String, String)> {
    fileops::write_targets::stored_aliases(cwd)
}
