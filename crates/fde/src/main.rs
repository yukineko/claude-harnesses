// テスト内の unwrap/expect は意図的な assert であって fail-open ではないので許可する。
// production 側は workspace の [workspace.lints.clippy] で deny のまま。
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]
//! fde — Forward Deployed Engineer harness.
//!
//! Every subcommand below is implemented: `resolve` (`target.rs`, `git.rs`),
//! `begin` / `ratify` / `status` / `forget` (`ratify.rs`, `delegate.rs`, `state.rs`), `gate`
//! (`gate.rs`), and `evidence` / `report` (`evidence.rs`, which documents the
//! ledger layout, the order of recording checks and the completeness rule).
//! The contract below is what the implementation must meet; tests may rely
//! on it.
//!
//! # CLI contract
//!
//! `TARGET` is always an optional positional path. Omitted, the target is the
//! **git top-level containing the invocation cwd** (found by
//! `git rev-parse --show-toplevel` run in the cwd); there is no fallback to the
//! bare cwd — a cwd outside any git work tree is undetermined (exit 2). A
//! relative `TARGET` resolves against the invocation cwd. Either way the path
//! must exist, is canonicalized (symlink-resolved), and the target is the
//! canonical **git top-level** containing it (the whole top-level; sub-project
//! markers are not consulted). All fde state for it is keyed by that canonical
//! top-level only — the key is the hex SHA-256 of the canonical path — so two
//! spellings of the same repo share one state. Inherited `GIT_DIR` /
//! `GIT_WORK_TREE` / `GIT_INDEX_FILE` (and the other repo-relocating `GIT_*`)
//! are removed from the git probe and do not change the answer.
//!
//! | command | stdout | exit |
//! |---|---|---|
//! | `fde resolve [TARGET]` | JSON `{"root": "<abs path>", "state_key": "<key>"}` | 0 resolved / 2 undetermined |
//! | `fde begin [TARGET] --spec FILE` | — | 0 registered / 1 refused (spec missing, not a file, or inside the target) / 2 undetermined (incl. a spec the later stages would refuse: not UTF-8 / not Spec IR TOML, bad or duplicate ids, a malformed assumption; nothing is registered and an existing registration is untouched) |
//! | `fde spec pending [--root DIR]` | one JSON `{"spec","req","reason"}` line per unmet requirement of `DIR/docs/specs/fde/*/` (`no_green` / `no_trace`) | 0 listed (also when nothing is unmet) / 2 undetermined (nothing on stdout) |
//! | `fde spec close SPEC_DIR --req ID --test CMD --red-rev REV` | run CMD (argv, no shell) at HEAD in the repo, REV an ancestor of HEAD: append a `合格(履歴RED)` traceability row (the RED is a recorded claim); `fde spec pending` counts it as met | 0 closed, 1 refused, 2 undetermined (nothing written) |
//! | `fde ratify [TARGET] [--spec FILE]` | — | 0 recorded (with the target HEAD commit and dirty flag) / 1 refused (not registered, or FILE is not the registered spec) / 2 undetermined (incl. a target HEAD or dirty flag that cannot be determined, e.g. a repository without commits; nothing is recorded) |
//! | `fde ratify --delegated --verdict FILE [TARGET]` | — | delegated ratification (`delegate.rs`, `ratify::ratify_delegated`): 0 recorded (delegation record in `ratification.json`, verdict copy `ratify-verdict.json`) / 1 refused, nothing written (config not `delegated-reversible`, not a linked worktree, blocking assumption, bad or unresolved verdict, verdict inside the target, not registered; `--spec` / a missing `--verdict` / `--verdict` without `--delegated` too) / 2 undetermined |
//! | `fde status [TARGET]` | — | **0 ratified / 1 unratified (incl. not registered, spec changed since ratification, and a TARGET that no longer exists but is — after canonicalizing its nearest existing ancestor, or spelled exactly — the root of a registered target: stderr says `gone` and names `fde forget`) / 2 undetermined (state unreadable or corrupt; a nonexistent TARGET that is not a registered root; or, once a ratification is recorded, the spec unreadable or missing)** |
//! | `fde forget [TARGET]` (model-run when the call is from the registering project and the registration has zero evidence or `fde deliver` has written the documents and the review entry is recorded, as the last step after merge, push and `fde deliver`; otherwise a human Ask approval then `fde forget --by-ask`; the gate denies the rest) | — | 0 removed the whole state directory `<state_dir>/targets/<key>/` (registration, ratification, evidence; nothing in it is parsed, so a corrupt registration is removable) / 1 refused (no state directory for that key: not registered) / 2 undetermined (cannot resolve; cannot remove — then nothing is removed, or, if the directory was already moved out of `targets/`, the reason says it is unregistered but left on disk). Key: an existing TARGET (or the cwd when omitted) names its git top-level as above; when git cannot resolve an existing TARGET (e.g. a registered root whose `.git` was removed), its canonical path instead — so such a root is still forgettable (0) and an unregistered non-git directory is refused (1, the reason naming the git failure); a TARGET that cannot be canonicalized is 2; the omitted-TARGET (cwd) case has no fallback (2); a TARGET that does not exist names its canonical-lenient absolute path (nearest existing ancestor canonicalized), else its lexical absolute path. Never touches the target |
//! | `fde gate` | JSON `{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"allow"\|"deny","permissionDecisionReason":"..."}}` (deny reason also on stderr) | 0 allow / 2 deny (PreToolUse block) |
//! | `fde evidence red\|green\|pass --req ID --cmd CMD [TARGET]` | — | 0 recorded (with the target HEAD and dirty flag observed just before CMD ran, and the ratification HEAD as `ratified_head`) / 1 refused (not ratified incl. spec changed, ID not in the ratified spec, GREEN without a RED of the same ID and CMD, PASS after a RED, or the exit status of CMD run at the target root contradicts the kind) / 2 undetermined (store, spec or ledger unreadable/corrupt; a current-fingerprint record without `ratified_head`; a legacy ratification without a recorded HEAD (re-ratify); the current target HEAD not a descendant of or equal to the ratification HEAD, or not comparable (both commits named); HEAD or dirty flag unobservable; the CMD write confinement refused (sandbox-exec missing or not spawnable, its preflight probe exited non-zero, or the host is not macOS — CMD not run); CMD killed by a signal, timed out, could not spawn, or exited 126/127; the target HEAD changed while CMD ran — back, forward, or unobservable after it — checked before the exit status, both commits named, nothing recorded) |
//! | `fde evidence verify [TARGET]` | — | 0 complete: every requirement GREEN after RED / 1 incomplete (a requirement unresolved, unmeasured or PASS-only — user ruling 2026-11-04: PASS-only is not complete; each named on stderr) / 2 undetermined (not ratified, zero requirements, ledger unreadable/corrupt/inconsistent, or the history rule fails: legacy ratification without HEAD, a current-fingerprint record without `ratified_head`, a counted record without HEAD, current HEAD C unobservable, or not ratification HEAD R <= C and R <= H <= C for every counted record head H, or any comparison failed) |
//! | (fde-t21 R1) requirement key `platforms` | optional `platforms = ["linux" \| "macos", ...]` per requirement; read by `begin`, `evidence`, `report` and `verify` through one function. An empty / unknown / non-array value makes `begin` exit 2. For an OS not declared, `fde evidence red\|green\|pass` runs no CMD, records nothing, exit 2, stderr starting `fde: env-mismatch:` (`fde run classify`: class `env-mismatch`, action `run-elsewhere`); `report` (stdout) and `verify` (stderr) name a requirement without RED then GREEN that cannot run here in a `not runnable here (environment)` section (not under unmeasured; PASS-only keeps its treatment) and it is not complete; an OS that is neither linux nor macos makes every requirement with `platforms` not runnable. `evidence.json` schema unchanged | — |
//! | `fde report [TARGET]` | the report text (ratification HEAD with clean/dirty, current HEAD, per-requirement state with each record's kind, HEAD and clean/dirty, unresolved and unmeasured sections; for an unratified target, `ratification: UNRATIFIED`) | **0 done: ratified and every requirement RED then GREEN / 1 not done (unratified incl. not registered and spec changed since ratification, or a requirement unresolved, unmeasured or PASS-only; named on stderr) / 2 undetermined (store, spec or ledger unreadable/corrupt/inconsistent, zero requirements, the history rule of `verify` fails, stdout write failed)** |
//! | `fde questions [TARGET] --out DIR` | writes `questions.md` into the existing directory DIR (same place rules as `fde deliver`; atomic temp+rename) from the REGISTERED spec (works before `fde ratify`): each blocking `[[assumption]]` is a numbered customer question (statement, the requirement ids that depend on it, its optional `evidence_quote`, `回答: ＿＿＿`), the non-blocking ones are listed as confirm-only with their `basis`; stdout is `questions.md: <n blocking>` (no path) | 0 nothing to ask / 1 blocking questions exist (the file is still written) / 2 undetermined (unreadable spec, not registered, bad DIR; nothing written; stderr starts `fde questions:`) |
//! | `fde deliver [TARGET] --out DIR` | writes `test-spec.md`, `test-report.md`, `traceability.csv` and `questions.md` (the assumptions taken, same format as `fde questions`) into the existing directory DIR (outside the target and the state dir) and prints the four paths, only when `fde report` is 0, the completion review entry is recorded (no final confirmation), the last GREEN of every RED command is clean and the target work tree is clean; otherwise nothing is written and stdout is empty (spec `docs/specs/fde-deliver.toml`) | 0 written / 1 refused (not finished, final confirmation pending, dirty GREEN or tree, bad DIR, a different file in the way; stderr starts `fde deliver:`) / 2 undetermined (an unreadable record, git cannot answer, no `--out`) |
//!
//! A dirty work tree is recorded and shown but does not by itself change any
//! answer above; only HEAD ancestry does (see `evidence.rs`, "History").
//! Only records of the current spec fingerprint and the current ratification
//! HEAD count: re-ratifying at a different HEAD starts a new evidence epoch in
//! which earlier records are ignored (see `evidence.rs`, "Ledger layout";
//! kept as is by user ruling 2026-11-04).
//!
//! Exit 2 is always "undetermined" (or, for `gate`, deny) and is never a pass.
//! A reason is written to stderr on every non-zero exit. Argument errors
//! (clap) also exit 2.
//!
//! `fde gate` is the PreToolUse hook (`hooks/hooks.json`, matcher
//! `Bash|Edit|Write|MultiEdit|NotebookEdit`). It reads the hook payload from
//! stdin and runs under `harness_core::hook::run_pretooluse_guarded`, so a
//! panic is also exit 2 (block). An empty or unparsable payload (or a stdin
//! read error) is undetermined, i.e. deny. It denies edits (and Bash run in,
//! or naming, a guarded area) touching a target registered by `fde begin`
//! whose status is not ratified; see `gate.rs` for the full decision order.
//! One exception (user ruling 2026-11-03): while a target is unratified, an
//! exact single Bash `fde status|report|begin` or `fde run next [TARGET]` (R3) invocation is allowed even in
//! or naming it; plain `fde ratify` stays denied (ratify by Ask: `fde ratify --by-ask`), and a target whose
//! status is undetermined gets no exception. `fde forget` is likewise denied (except a plain `fde forget` from the same project as `fde begin` with zero evidence or after `fde deliver` with the review entry recorded, which the model runs itself; an unratified, evidence-free registration older than 24h is expired and `fde status` says `失効`):
//! while any target is registered (gone ones included), a Bash command that
//! invokes it is denied wherever it runs. A registered target whose root no
//! longer exists ("gone") no longer blocks unrelated, fully resolvable work;
//! its former path stays denied with a reason naming `fde forget`, and so
//! (user ruling 2026-11-04) does any Bash call with a word the gate cannot
//! resolve (`$`, backtick, unsafe glob, brace, `~user`, unterminated quote, …) or
//! canonicalize, with a reason guiding removal by Ask approval (`fde forget --by-ask`).
//!
//! # State directory
//!
//! Ratifications and the evidence ledger live **outside** the target, in the
//! state directory: the `FDE_STATE_DIR` environment variable when set and
//! non-empty, otherwise `.fde` under the home directory. A state directory
//! that cannot be resolved is undetermined (exit 2).

mod ask;
mod ask_gate;
mod barrier;
mod bashwords;
mod change;
mod charter_refill;
mod claims;
mod classify;
mod datatext;
mod decide;
mod delegate;
mod deliver;
mod env_run;
mod evidence;
mod flow_hooks;
mod gate;
mod git;
mod git_credential;
#[cfg(test)]
#[path = "git_credential/tests.rs"]
mod git_credential_tests;
mod globexp;
mod globguard;
mod heredoc;
mod hint_gate;
mod ingest;
mod intake;
mod interp_gate;
mod kind;
mod memory_gate;
mod owner;
mod p_branch;
mod p_condukt;
mod p_driver;
mod p_wants;
mod pending;
mod platforms;
mod postreview;
mod push_delegate;
mod ratify;
mod remote_apply;
mod remote_gate;
mod run_driver;
mod sandbox_cfg;
mod sandbox_profiles;
mod schema_hint;
mod skew;
mod smoke;
mod spec_close;
mod spec_pending;
mod spec_refill;
mod stall;
mod state;
mod stop_deny;
mod stop_gate;
mod stop_intent;
mod target;
mod textwords;
mod tilde_user;
mod wait;

use std::io::Write;
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use harness_core::verdict::{Determination, Verdict};

use target::ResolvedTarget;

/// Exit code for "undetermined" (and for a PreToolUse deny).
const EXIT_UNDETERMINED: i32 = 2;
/// Exit code for a determined negative answer (violation / unratified).
const EXIT_NEGATIVE: i32 = 1;

#[derive(Parser)]
#[command(
    name = "fde",
    version,
    about = "Forward Deployed Engineer harness: target resolution, spec ratification, a PreToolUse gate, and a red/green evidence ledger"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print the resolved target as JSON {"root", "state_key"}.
    Resolve {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
    },
    /// Register the target with the draft spec FILE (outside the target); the target becomes unratified.
    Begin {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
        /// The draft spec file; must exist and live outside the target.
        #[arg(long)]
        spec: PathBuf,
    },
    /// The specs tracked in the repository (`docs/specs/fde/*/`).
    Spec {
        #[command(subcommand)]
        sub: SpecSub,
    },
    /// Check that every quote in req.md / questions.md exists verbatim at the cited lines of the customer source documents (exit 0 consistent and prints `ok`, 1 inconsistent, 2 undetermined; reads no target or state).
    Ingest {
        #[command(subcommand)]
        sub: IngestSub,
    },
    /// Claim backlog task ID and register the target like `fde begin --spec` (exit 0 ok, 1 refused, 2 undetermined; nothing claimed or registered otherwise). `fde intake done [TARGET]` marks the task done once `fde report` is 0.
    #[command(args_conflicts_with_subcommands = true)]
    Intake {
        #[command(subcommand)]
        sub: Option<IntakeSub>,
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
        /// The backlog task id to claim (required).
        #[arg(long)]
        task: Option<String>,
        /// The draft spec file; must exist and live outside the target (required).
        #[arg(long)]
        spec: Option<PathBuf>,
        /// Passed to `backlog next --claim --id` as `--out-of-order <REASON>`: claim the task although something ranked higher is claimable (use only when the user named this task first).
        #[arg(long, allow_hyphen_values = true)]
        out_of_order: Option<String>,
    },
    /// Ratify the registered spec of the target (content fingerprint = SHA-256 of its bytes).
    Ratify {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
        /// Optional: when given, must be the registered spec, else refused (exit 1).
        #[arg(long)]
        spec: Option<PathBuf>,
        /// Delegated ratification (needs `--verdict`; only for a target whose config says
        /// `ratify = "delegated-reversible"`, a linked worktree, a spec without blocking assumptions).
        #[arg(long)]
        delegated: bool,
        /// The verifier's verdict JSON (outside the target); only with `--delegated`.
        #[arg(long)]
        verdict: Option<PathBuf>,
        /// Ratify on the human's recorded AskUserQuestion approval (`fde ask-record`);
        /// the approval must be for the registered spec's current fingerprint and is consumed.
        #[arg(long, conflicts_with_all = ["delegated", "verdict", "spec"])]
        by_ask: bool,
    },
    /// Read-only: compare the version the running `fde gate` last recorded for the calling session (`<state_dir>/gate-seen/<CLAUDE_CODE_SESSION_ID>.json`) with a required version (default: this CLI's own). Exit 0 gate >= required / 2 skew or undetermined (run in a new session).
    Skew {
        /// Required gate version (`X.Y.Z`); default: this CLI's version.
        #[arg(long)]
        require: Option<String>,
    },
    /// Exit 0 ratified / 1 unratified (incl. a registered target that is gone) / 2 undetermined.
    Status {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
    },
    /// Poll until the target is ratified (read-only). Exit 0 ratified / 1 timeout / 2 undetermined.
    Wait {
        /// Target path (default: the git top-level of the cwd).
        target: Option<PathBuf>,
        /// Give up after this many seconds (poll interval 2 s).
        #[arg(long, default_value_t = wait::DEFAULT_TIMEOUT_SECS)]
        timeout: u64,
    },
    /// R3 run driver: where the run is (`next`) and what a failed `fde evidence` means (`classify`).
    Run {
        #[command(subcommand)]
        op: RunCmd,
    },
    /// Delegated push grant: write a grant file when a model-written verdict
    /// passes the shape check and the deterministic preconditions hold.
    PushGrant {
        /// Required: only the delegated route exists here.
        #[arg(long)]
        delegated: bool,
        /// The verdict JSON file (outside any target).
        #[arg(long)]
        verdict: Option<PathBuf>,
        /// `<remote-url> <ref> <sha>`.
        args: Vec<String>,
    },
    /// Remove all fde state of the target (registration, ratification, evidence); never touches the target.
    Forget {
        /// Remove only on a recorded human Ask approval (question carrying `[fde-forget <state_key>]`, answer exactly `削除する`); refused (exit 1) and nothing removed otherwise.
        #[arg(long)]
        by_ask: bool,
        /// Target path (default: the git top-level of the cwd). An existing path names its git top-level; a path that no longer exists names the registered root it was (relative paths resolve against the cwd).
        target: Option<PathBuf>,
    },
    /// PreToolUse hook entry: reads the hook payload on stdin.
    Gate,
    /// PostToolUse hook entry on AskUserQuestion: records a human Ask approval of a spec
    /// (question carrying `[fde-ratify <state_key> <sha256>]`, answer exactly `批准する`). Always exit 0.
    AskRecord,
    /// Apply a signed remote answer to a ratification / push-grant / forget / handover Ask (remote-coordination R9; run by `backlog ask apply-signed`). Re-verifies the signature in-process (harness_core::remote_sig; it does not call backlog), takes the class from the stored ask record, writes what `ask-record` writes. Exit 0 applied (or a non-approve answer: nothing written), 1 refused (nothing written).
    RemoteApply {
        /// The stored ask's id.
        #[arg(long)]
        ask_id: String,
        /// The signed answer file (`{"payload": ..., "signature": ...}`).
        #[arg(long)]
        answer_file: PathBuf,
    },
    /// Stop hook entry: blocks the stop while a target owned by this session is not complete (same verdict as `fde report`). Reads the Stop payload on stdin; exit 0 with the decision JSON on stdout.
    StopGate,
    /// UserPromptSubmit hook entry: blocks /flow-family and /fde:loop prompts unless permission_mode is bypassPermissions (undeterminable blocks); injects the post-compact resume note once.
    PromptSubmit,
    /// PreCompact hook entry: writes a per-session resume marker when this session owns an fde target. Never blocks compaction.
    PreCompact,
    /// PreToolUse hook entry for AskUserQuestion: denies an Ask that should be decided (`fde decide`) or a delegated push permission; everything else, including what cannot be judged, is allowed.
    AskGate,
    /// PreToolUse hook entry for Write/Edit/MultiEdit: denies `type: feedback` (or untyped) memory notes; what cannot be judged is allowed.
    MemoryGate,
    /// Record a self-chosen recommendation as one interventions D record (exit 0 recorded, 1 refused, 2 not recorded).
    Decide {
        #[arg(long)]
        question: String,
        #[arg(long)]
        chosen: String,
        /// The options not chosen.
        #[arg(long, required = true, num_args = 1..)]
        alternatives: Vec<String>,
        #[arg(long)]
        why: String,
    },
    /// Questions held for the human, asked together later (stop-gate blocks once per unresolved list).
    Pending {
        #[command(subcommand)]
        op: PendingCmd,
    },
    /// Evidence ledger operations.
    Evidence {
        #[command(subcommand)]
        op: EvidenceCmd,
    },
    /// Record the regression baseline: run CMD (confined like an evidence CMD) on a ratified target at its ratified HEAD with a clean tree and store the passing libtest names; `fde report` then re-runs CMD and flags regressions.
    Baseline {
        /// The command whose libtest output (`test <name> ... ok|FAILED`) is the baseline.
        #[arg(long)]
        cmd: String,
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
    },
    /// Print the ratification and evidence report for the target.
    Report {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
    },
    /// Write questions.md (blocking assumptions as customer questions; confirm-only ones listed apart) into the existing directory DIR. Reads the registered spec, so it works before ratification. Exit 0 nothing to ask, 1 blocking questions exist (file written), 2 undetermined.
    Questions {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
        /// Existing directory outside the target and the fde state directory. Required.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Write the client documents test-spec.md, test-report.md and traceability.csv into DIR. Exit 0 only when `fde report` is 0 (no final confirmation any more: the review entry is recorded instead), the last GREEN of every RED command is clean and the target work tree is clean; 1 refused, 2 undetermined; nothing is written otherwise.
    Deliver {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
        /// Existing directory outside the target and the fde state directory. Required; `fde deliver` checks it itself so that its absence is exit 2 with the `fde deliver:` prefix.
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum SpecSub {
    /// Print one JSON line per requirement that traceability.csv does not show as met (exit 2 when undetermined).
    Pending {
        /// Repository directory (default: the git top-level of the cwd).
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Close a requirement implemented before fde tracked it: run CMD (whitespace-split argv, no shell) at HEAD in the repo; on exit 0 record a `合格(履歴RED)` traceability row with the resolved RED rev (an ancestor of HEAD; the RED is a recorded claim, not re-observed). Exit 1 refused (nothing written), 2 undetermined.
    Close {
        /// The spec directory (`docs/specs/fde/<spec>/`).
        spec_dir: PathBuf,
        #[arg(long)]
        req: String,
        #[arg(long)]
        test: String,
        #[arg(long)]
        red_rev: String,
    },
    /// Read-only loop step 3-1b: print one JSON line per proposal -- a want for each unmet, not-yet-proposed requirement, else a spec for each charter DoD no spec names, else {"action":"none"}; exit 2 when undetermined.
    Refill {
        /// Repository directory (default: the git top-level of the cwd).
        #[arg(long)]
        root: Option<PathBuf>,
        /// Also write this session's charter-refill record (`<state dir>/charter-refill/$CLAUDE_CODE_SESSION_ID.json`) that the stop-gate reads: produced / nothing_to_refill (+ `compass evaluate` clear or not clear) / needs_recarve / undetermined.
        #[arg(long)]
        record: bool,
    },
}

#[derive(Subcommand)]
enum RunCmd {
    /// Print {"phase", "requirements"} (phase: begin|ratify|red|green|undetermined|report|deliver; `deliver` = a complete delegated target); exit 2 when undetermined.
    Next {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
    },
    /// Claim (or --release) one requirement for the session in CLAUDE_CODE_SESSION_ID; --release --force is for the owner or the session-master.
    Claim {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
        /// The requirement id.
        #[arg(long)]
        req: String,
        /// Give the claim up (the holder), or with --force clear another session's claim.
        #[arg(long)]
        release: bool,
        /// With --release: release a claim held by another session (owner / session-master only).
        #[arg(long)]
        force: bool,
    },
    /// Hand the target over to session TO: rewrites only owner.json. Run by the owner or the session-master (or a legacy unowned target's any session); `--by-ask` consumes the human's `[fde-handover <key> <session>]` approval (`引き継ぐ`).
    Handover {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
        /// The session that becomes the owner.
        #[arg(long)]
        to: String,
        /// Authorize with the human's recorded Ask approval instead of the owner/master rule.
        #[arg(long)]
        by_ask: bool,
    },
    /// Classify one failed `fde evidence` run (env|spec|impl|harness|undetermined) and name the action; or reset a streak with --success.
    Classify {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
        /// The requirement the evidence run was for.
        #[arg(long)]
        req: String,
        /// The exit code of the failed `fde evidence`.
        #[arg(long, allow_hyphen_values = true, conflicts_with = "success")]
        exit_code: Option<i32>,
        /// File holding the stdout+stderr of that `fde evidence` run.
        #[arg(long, conflicts_with = "success")]
        output_file: Option<PathBuf>,
        /// Record a success of the requirement: resets its streak.
        #[arg(long)]
        success: bool,
    },
    /// Is the unfinished target stalled? Print {"stalled", "reasons", "last_progress_at", "idle_limit_secs"}; exit 0 not stalled (or complete), 1 stalled (idle / repeated_failure), 2 undetermined (never read as not stalled).
    Stall {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum EvidenceCmd {
    /// Record that CMD was observed failing for requirement ID.
    Red(RecordArgs),
    /// Record that CMD was observed passing after a recorded RED.
    Green(RecordArgs),
    /// Record that CMD was observed passing.
    Pass(RecordArgs),
    /// Check that every requirement has complete evidence.
    Verify {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
    },
    /// Write this epoch's evidence records to a new JSON file (to carry to another machine).
    Export {
        /// The file to create: it must not exist, and must be outside the target and the state dir.
        #[arg(long)]
        out: PathBuf,
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
    },
    /// Merge another machine's export file (records of requirements that cannot run here; self-declared).
    Import {
        /// The export file.
        #[arg(long)]
        file: PathBuf,
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum PendingCmd {
    /// Hold a question; prints its id.
    Add {
        #[arg(long)]
        question: String,
        /// What is needed from the human (required, non-empty).
        #[arg(long)]
        need: Option<String>,
        #[arg(long, num_args = 1..)]
        options: Vec<String>,
    },
    /// List the unresolved questions.
    List,
    /// Record the answer of one question.
    Resolve {
        id: String,
        #[arg(long)]
        answer: String,
    },
}

#[derive(clap::Args)]
struct RecordArgs {
    /// Requirement id.
    #[arg(long)]
    req: String,
    /// Command to run.
    #[arg(long)]
    cmd: String,
    /// Who observed this (optional; a GREEN must differ from the RED author).
    #[arg(long)]
    author: Option<String>,
    /// tdd task: on `green`, `tdd oracle --task TASK` must exit 0 before the GREEN is recorded.
    #[arg(long = "tdd-task")]
    tdd_task: Option<String>,
    /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
    target: Option<PathBuf>,
}

fn main() {
    // `git-credential` is handled before clap: its argv carries a literal `--`
    // that git puts there and the helper must see.
    let argv_os: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if argv_os.get(1).and_then(|a| a.to_str()) == Some("git-credential") {
        let mut args: Vec<String> = Vec::new();
        for a in &argv_os[2..] {
            match a.to_str() {
                Some(s) => args.push(s.to_string()),
                None => {
                    println!("quit=1");
                    eprintln!("fde git-credential: push credential refused: a non-UTF-8 argument");
                    std::process::exit(1);
                }
            }
        }
        std::process::exit(git_credential::run(&args));
    }
    let cli = Cli::parse();
    if let Cmd::Gate = cli.cmd {
        harness_core::hook::run_pretooluse_guarded("fde", run_gate);
    }
    if let Cmd::AskGate = cli.cmd {
        hint_gate::run("ask-gate", read_payload, ask_gate::decide);
    }
    if let Cmd::MemoryGate = cli.cmd {
        hint_gate::run("memory-gate", read_payload, memory_gate::decide);
    }
    if let Cmd::StopGate = cli.cmd {
        stop_gate::run();
    }
    if let Cmd::PromptSubmit = cli.cmd {
        flow_hooks::run_prompt_submit();
    }
    if let Cmd::PreCompact = cli.cmd {
        flow_hooks::run_pre_compact();
    }
    std::process::exit(run(cli.cmd));
}

/// Read the whole PreToolUse payload from stdin. Unlike
/// `harness_core::hook::read_stdin` (which swallows read errors), a read
/// error, a payload over `harness_core::hook::MAX_STDIN_BYTES` (it would be
/// truncated) or non-UTF-8 bytes are `Undetermined`.
#[track_caller]
fn read_payload() -> Determination<String> {
    use std::io::Read;
    let cap = harness_core::hook::MAX_STDIN_BYTES;
    let mut buf = Vec::new();
    if let Err(e) = std::io::stdin().take(cap + 1).read_to_end(&mut buf) {
        return Determination::undetermined(format!("cannot read the payload on stdin: {e}"));
    }
    if buf.len() as u64 > cap {
        return Determination::undetermined(format!("the payload on stdin exceeds {cap} bytes"));
    }
    match String::from_utf8(buf) {
        Ok(s) => Determination::known(s),
        Err(e) => Determination::undetermined(format!("the payload on stdin is not UTF-8: {e}")),
    }
}

/// PreToolUse body: print the decision JSON on stdout. Allow = return
/// normally (exit 0 from the guard). Deny exits 2 itself, with the reason on
/// stderr as well. An allow whose JSON cannot be written also exits 2: exit 0
/// must never come without the allow it stands for.
fn run_gate() {
    let (verdict, recorded) = match read_payload() {
        Determination::Known(payload) => {
            claims::gate_heartbeat(&payload);
            let verdict = gate::evaluate(&payload);
            (verdict, skew::record_gate_seen(&payload))
        }
        Determination::Undetermined(why) => (
            why.into_verdict(),
            Err("the payload could not be read, so the calling session is unknown".to_string()),
        ),
    };
    // N11: `recorded` is this gate's version marker. Best effort: a failure is
    // only reported on stderr and never changes the decision above.
    if let Err(e) = recorded {
        let _ = writeln!(
            std::io::stderr(),
            "fde gate: could not record the gate version marker: {e}"
        );
    }
    // DoD-C3 R2: a violation / undetermined verdict is a deny; record it before
    // the exit. A clean verdict returns, and the wrapper records the allow.
    if !matches!(verdict, Verdict::Clean(_)) {
        harness_core::usage_log::record_gate_verdict_or_warn(
            harness_core::usage_log::Outcome::Deny,
            None,
        );
    }
    let json = gate::decision_json(&verdict);
    let written = writeln!(std::io::stdout(), "{json}").and_then(|()| std::io::stdout().flush());
    match verdict {
        Verdict::Clean(_) => {
            if let Err(e) = written {
                let _ = writeln!(
                    std::io::stderr(),
                    "fde gate: could not write the allow decision ({e}), so denied"
                );
                std::process::exit(EXIT_UNDETERMINED);
            }
        }
        Verdict::Violation(why) => {
            // The exit code carries the block; a failed stdout write does not
            // change it.
            let why = hint_gate::hinted("deny", why.to_string());
            let _ = writeln!(std::io::stderr(), "fde gate: denied: {why}");
            std::process::exit(EXIT_UNDETERMINED);
        }
        Verdict::Undetermined(why) => {
            let why = hint_gate::hinted("deny", why.to_string());
            let _ = writeln!(
                std::io::stderr(),
                "fde gate: undetermined, so denied: {why}"
            );
            std::process::exit(EXIT_UNDETERMINED);
        }
    }
}

/// Print `msg` on stderr and return [`EXIT_UNDETERMINED`]. A failed stderr
/// write does not change the exit code: the code carries the answer.
fn undetermined(msg: impl std::fmt::Display) -> i32 {
    let _ = writeln!(std::io::stderr(), "fde: undetermined: {msg}");
    EXIT_UNDETERMINED
}

/// Map a verdict to the CLI exit code: 0 clean / 1 violation / 2 undetermined.
fn verdict_exit(v: Verdict) -> i32 {
    match v {
        Verdict::Clean(_) => 0,
        Verdict::Violation(why) => {
            let _ = writeln!(std::io::stderr(), "fde: {why}");
            EXIT_NEGATIVE
        }
        Verdict::Undetermined(why) => undetermined(why),
    }
}

#[derive(Subcommand, Debug)]
enum IngestSub {
    /// Verify quotes against sources (exit 0 ok, 1 inconsistent: one finding per stderr line, 2 undetermined).
    /// A quote line must sit directly under (直下) its question / heading line and start at column 0 (行頭, no indentation); an indented or detached line is not read as a quote.
    Check {
        /// Customer source document; repeat for several (at least one).
        #[arg(long = "source", required = true)]
        source: Vec<PathBuf>,
        /// Candidate requirements markdown (`## ` heading + `> [src: FILE:N] quote` lines).
        #[arg(long)]
        req: PathBuf,
        /// Questions markdown (`- ` questions each followed by quote lines, or a `質問なし` line).
        #[arg(long)]
        questions: PathBuf,
    },
}

#[derive(Subcommand, Debug)]
enum IntakeSub {
    /// Mark the linked backlog task done: only when `fde report` is 0 (exit 1 otherwise; 2 undetermined).
    Done {
        /// Target path (default: the git top-level of the cwd; relative paths resolve against the cwd).
        target: Option<PathBuf>,
    },
}

/// Write `text` to stdout; a failed write is undetermined (exit 2), never a
/// silent success with missing output.
fn emit(text: &str) -> i32 {
    match writeln!(std::io::stdout(), "{text}") {
        Ok(()) => 0,
        Err(e) => undetermined(format!("could not write output: {e}")),
    }
}

/// Resolve the target and the state directory, then run `f`; any
/// undetermined step short-circuits to exit 2.
fn with_target<F>(target: Option<&Path>, f: F) -> i32
where
    F: FnOnce(&ResolvedTarget, &Path) -> i32,
{
    let cwd = match std::env::current_dir() {
        Ok(c) => c,
        Err(e) => return undetermined(format!("cannot read the current directory: {e}")),
    };
    let resolved = match target::resolve(target, &cwd) {
        Determination::Known(r) => r,
        Determination::Undetermined(why) => return undetermined(why),
    };
    let state = match target::state_dir() {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => return undetermined(why),
    };
    state::scoped::migrate_reporting(&state);
    f(&resolved, &state)
}

/// `--root`, or the git top-level of the cwd; `Err` is the exit code.
fn spec_root(root: Option<PathBuf>) -> Result<PathBuf, i32> {
    if let Some(r) = root {
        return Ok(r);
    }
    let cwd = std::env::current_dir()
        .map_err(|e| undetermined(format!("cannot read the current directory: {e}")))?;
    match target::resolve(None, &cwd) {
        Determination::Known(r) => Ok(r.root),
        Determination::Undetermined(why) => Err(undetermined(why)),
    }
}

fn run_spec_pending(root: Option<PathBuf>) -> i32 {
    let root = match spec_root(root) {
        Ok(r) => r,
        Err(code) => return code,
    };
    let items = match spec_pending::pending(&root) {
        Ok(items) => items,
        Err(why) => return undetermined(why),
    };
    for item in items {
        let code = match serde_json::to_string(&item) {
            Ok(json) => emit(&json),
            Err(e) => undetermined(format!("cannot serialize a pending requirement: {e}")),
        };
        if code != 0 {
            return code;
        }
    }
    0
}

fn run_spec_refill(root: Option<PathBuf>, record: bool) -> i32 {
    let root = match spec_root(root) {
        Ok(r) => r,
        Err(code) => return code,
    };
    let items = match spec_refill::refill(&root) {
        Ok(items) => items,
        Err(why) => {
            if record {
                let _ = write_refill_record(&root, "undetermined", "not_clear");
            }
            return undetermined(why);
        }
    };
    for item in &items {
        let code = emit(&item.to_string());
        if code != 0 {
            return code;
        }
    }
    if !record {
        return 0;
    }
    // `none` with wants_nonempty / already_proposed means work exists in the queue side: produced.
    let nothing = items.len() == 1
        && items[0].get("action").and_then(|a| a.as_str()) == Some("none")
        && matches!(
            items[0].get("reason").and_then(|r| r.as_str()),
            Some("nothing_to_refill" | "no_goal_toml")
        );
    let (result, charter) = if !nothing {
        ("produced", "clear")
    } else {
        match charter_refill::charter_clear(&root) {
            Ok(true) => ("nothing_to_refill", "clear"),
            Ok(false) => ("needs_recarve", "not_clear"),
            Err(_) => ("undetermined", "not_clear"),
        }
    };
    if let Err(why) = write_refill_record(&root, result, charter) {
        return undetermined(why);
    }
    if result == "undetermined" {
        return undetermined(
            "`compass evaluate` could not be read; the refill record says undetermined",
        );
    }
    0
}

/// Write `$CLAUDE_CODE_SESSION_ID`'s charter-refill record under the state dir (fde writes it, never the model).
fn write_refill_record(root: &Path, result: &str, charter: &str) -> Result<(), String> {
    let session = std::env::var("CLAUDE_CODE_SESSION_ID")
        .map_err(|_| "CLAUDE_CODE_SESSION_ID is not set; no refill record written".to_owned())?;
    match target::state_dir() {
        Determination::Known(dir) => {
            charter_refill::write(&dir, root, session.trim(), result, charter)
        }
        Determination::Undetermined(why) => Err(why.to_string()),
    }
}

fn run(cmd: Cmd) -> i32 {
    match cmd {
        Cmd::Resolve { target } => {
            let cwd = match std::env::current_dir() {
                Ok(c) => c,
                Err(e) => return undetermined(format!("cannot read the current directory: {e}")),
            };
            match target::resolve(target.as_deref(), &cwd) {
                Determination::Known(r) => match serde_json::to_string(&r) {
                    Ok(json) => emit(&json),
                    Err(e) => undetermined(format!("cannot serialize the resolved target: {e}")),
                },
                Determination::Undetermined(why) => undetermined(why),
            }
        }
        Cmd::Spec {
            sub: SpecSub::Pending { root },
        } => run_spec_pending(root),
        Cmd::Spec {
            sub:
                SpecSub::Close {
                    spec_dir,
                    req,
                    test,
                    red_rev,
                },
        } => spec_close::run(&spec_dir, &req, &test, &red_rev),
        Cmd::Spec {
            sub: SpecSub::Refill { root, record },
        } => run_spec_refill(root, record),
        Cmd::Skew { require } => run_skew(require.as_deref().unwrap_or(skew::SELF_VERSION)),
        Cmd::Begin { target, spec } => with_target(target.as_deref(), |t, state| {
            // fde-t17 R1: a primary work tree shared with linked worktrees is
            // never registered.
            if let Some((code, msg)) = delegate::shared_primary_refusal(&t.root) {
                let _ = writeln!(std::io::stderr(), "fde: {msg}");
                return code;
            }
            // backlog S5: an ambiguous / prose / unknown `type:` assumption is
            // undetermined (exit 2); nothing is registered. An unreadable spec
            // falls through: `ratify::begin` reads the same bytes and refuses.
            if let Ok(bytes) = std::fs::read(&spec) {
                if let Determination::Known(a) = delegate::read_assumptions(&spec, &bytes) {
                    if let Some(why) = intake::begin_type_refusal(&a) {
                        return undetermined(format!("{why}; nothing was registered"));
                    }
                }
            }
            // A target taken by `fde intake` holds a backlog claim; re-registering
            // it would silently replace the engagement that claim belongs to.
            // An unreadable answer counts as "linked" (refuse), never as "free".
            // fde-t17 R2: the one exception is the claiming session replacing the
            // spec before the engagement started (unratified, zero evidence
            // records): the link and the owner are kept.
            if state::target_dir(state, &t.state_key)
                .join(intake::LINK_FILE)
                .try_exists()
                .unwrap_or(true)
            {
                return match intake::begin_may_replace(state, &t.state_key) {
                    Determination::Known(true) => {
                        verdict_exit(intake::replace_spec(t, &spec, state))
                    }
                    Determination::Known(false) => verdict_exit(Verdict::violation(
                        "refused: this target is linked to a backlog task by `fde intake`; \
                         `fde forget` it first to register anew (the spec can only be replaced \
                         by the intake session while the target is unratified and has no \
                         evidence records)",
                    )),
                    Determination::Undetermined(why) => undetermined(why.as_str()),
                };
            }
            verdict_exit(ratify::begin(t, &spec, state))
        }),
        Cmd::Intake {
            sub: Some(IntakeSub::Done { target }),
            ..
        } => with_target(target.as_deref(), |t, state| {
            let r = report_exit(t, state);
            intake::done(r, t, state)
        }),
        Cmd::Intake {
            sub: None,
            target,
            task,
            spec,
            out_of_order,
        } => match (task, spec) {
            (Some(task), Some(spec)) => with_target(target.as_deref(), |t, state| {
                intake::run(&task, &spec, out_of_order.as_deref(), t, state)
            }),
            _ => undetermined("fde intake: --task <ID> and --spec <SPEC> are both required"),
        },
        Cmd::Ingest {
            sub:
                IngestSub::Check {
                    source,
                    req,
                    questions,
                },
        } => match ingest::check(&source, &req, &questions) {
            ingest::Outcome::Consistent => {
                let _ = writeln!(std::io::stdout(), "ok");
                0
            }
            ingest::Outcome::Violations(v) => {
                let mut e = std::io::stderr();
                for line in v {
                    let _ = writeln!(e, "fde ingest: {line}");
                }
                EXIT_NEGATIVE
            }
            ingest::Outcome::Undetermined(why) => undetermined(why),
        },
        Cmd::Ratify {
            target,
            by_ask: true,
            ..
        } => with_target(target.as_deref(), |t, state| {
            verdict_exit(ratify::ratify_by_ask(t, state))
        }),
        Cmd::AskRecord => {
            let notes = match (read_payload(), target::state_dir()) {
                (Determination::Known(p), Determination::Known(state)) => ask::record(&p, &state),
                (Determination::Undetermined(why), _) | (_, Determination::Undetermined(why)) => {
                    vec![format!(
                        "fde ask-record: nothing recorded: {}",
                        why.as_str()
                    )]
                }
            };
            for n in notes {
                let _ = writeln!(std::io::stderr(), "{n}");
            }
            0
        }
        Cmd::Ratify {
            target,
            spec,
            delegated,
            verdict,
            by_ask: false,
        } => run_ratify(
            target.as_deref(),
            spec.as_deref(),
            delegated,
            verdict.as_deref(),
        ),
        Cmd::Wait { target, timeout } => with_target(target.as_deref(), |t, state| {
            wait::until_ratified(t, state, timeout)
        }),
        Cmd::Status { target } => {
            if let Some(code) = status_of_gone(target.as_deref()) {
                return code;
            }
            with_target(target.as_deref(), |t, state| {
                match ratify::status(t, state) {
                    Determination::Known(ratify::Status::Ratified {
                        delegated,
                        fingerprint,
                    }) => {
                        match delegated {
                            // A human ratification prints nothing (unchanged).
                            None => 0,
                            Some(d) => {
                                // The review entry id is the spec fingerprint
                                // (finding-id of the overwatch entry), shown
                                // whether or not it is recorded yet, so the
                                // status output does not change when the
                                // entry is recorded (fde-delegate-all R8).
                                emit(&format!(
                                    "fde: ratified (delegated: {}; verifier {}, author {})\n\
                                     事後レビュー entry id: {fingerprint} (overwatch source {})",
                                    d.delegated,
                                    d.verifier,
                                    d.author,
                                    postreview::SOURCE
                                ))
                            }
                        }
                    }
                    Determination::Known(ratify::Status::Unratified { reason }) => {
                        let _ = writeln!(std::io::stderr(), "fde: unratified: {reason}");
                        // N12: an unratified, evidence-free registration older
                        // than the TTL is expired (the gate no longer guards
                        // it). Only a determined `true` says so.
                        if let Determination::Known(true) = ratify::is_expired(t, state) {
                            let _ = writeln!(
                                std::io::stderr(),
                                "fde: 失効: 未批准・証跡ゼロのまま {}時間を超えた登録は失効しました \
                                 (gate は守りません。必要なら `fde begin` からやり直してください)",
                                ratify::UNRATIFIED_TTL.as_secs() / 3600
                            );
                        }
                        EXIT_NEGATIVE
                    }
                    Determination::Undetermined(why) => undetermined(why),
                }
            })
        }
        Cmd::PushGrant {
            delegated,
            verdict,
            args,
        } => push_delegate::run(delegated, verdict.as_deref(), &args),
        Cmd::Forget { by_ask, target } => run_forget(target.as_deref(), by_ask),
        Cmd::Run { op } => match op {
            RunCmd::Next { target } => with_target(target.as_deref(), run_driver::next),
            RunCmd::Stall { target } => with_target(target.as_deref(), stall::run),
            RunCmd::Claim {
                target,
                req,
                release,
                force,
            } => with_target(target.as_deref(), |t, state| {
                claims::claim(t, state, &req, release, force)
            }),
            RunCmd::Handover { target, to, by_ask } => {
                with_target(target.as_deref(), |t, state| {
                    verdict_exit(owner::handover(t, state, &to, by_ask))
                })
            }
            RunCmd::Classify {
                target,
                req,
                exit_code,
                output_file,
                success,
            } => with_target(target.as_deref(), |t, state| {
                run_driver::classify(
                    t,
                    state,
                    &run_driver::ClassifyArgs {
                        req: &req,
                        success,
                        exit_code,
                        output_file: output_file.as_deref(),
                    },
                )
            }),
        },
        // `main` routes Gate to the guarded PreToolUse entry before calling
        // `run`; reaching here is a wiring error, answered restrictively.
        Cmd::RemoteApply {
            ask_id,
            answer_file,
        } => match target::state_dir() {
            Determination::Known(state) => match remote_apply::apply(&ask_id, &answer_file, &state)
            {
                Ok(note) => {
                    println!("{note}");
                    0
                }
                Err(why) => {
                    let _ = writeln!(std::io::stderr(), "fde remote-apply: refused: {why}");
                    1
                }
            },
            Determination::Undetermined(why) => undetermined(why.as_str()),
        },
        Cmd::Gate => undetermined("gate must run through the PreToolUse guard"),
        Cmd::StopGate => undetermined("stop-gate must run through the Stop guard"),
        Cmd::PromptSubmit => undetermined("prompt-submit must run through its guard"),
        Cmd::PreCompact => undetermined("pre-compact must run through its hook entry"),
        Cmd::AskGate => undetermined("ask-gate must run through its hook entry"),
        Cmd::MemoryGate => undetermined("memory-gate must run through its hook entry"),
        Cmd::Decide {
            question,
            chosen,
            alternatives,
            why,
        } => decide::run(&question, &chosen, &alternatives, &why),
        Cmd::Pending { op } => match op {
            PendingCmd::Add {
                question,
                need,
                options,
            } => pending::add(&question, need.as_deref(), options),
            PendingCmd::List => pending::list(),
            PendingCmd::Resolve { id, answer } => pending::resolve(&id, &answer),
        },
        Cmd::Evidence { op } => match op {
            EvidenceCmd::Red(a) => record(evidence::Kind::Red, a),
            EvidenceCmd::Green(a) => record(evidence::Kind::Green, a),
            EvidenceCmd::Pass(a) => record(evidence::Kind::Pass, a),
            EvidenceCmd::Verify { target } => with_target(target.as_deref(), |t, state| {
                verdict_exit(evidence::verify(t, state))
            }),
            EvidenceCmd::Export { out, target } => with_target(target.as_deref(), |t, state| {
                verdict_exit(evidence::export(t, state, &out))
            }),
            EvidenceCmd::Import { file, target } => with_target(target.as_deref(), |t, state| {
                verdict_exit(evidence::import(t, state, &file))
            }),
        },
        Cmd::Questions { target, out } => deliver::questions_run(target.as_deref(), out.as_deref()),
        Cmd::Deliver { target, out } => deliver::run(target.as_deref(), out.as_deref()),
        Cmd::Baseline { cmd, target } => with_target(target.as_deref(), |t, state| {
            verdict_exit(evidence::record_baseline(&cmd, t, state))
        }),
        Cmd::Report { target } => with_target(target.as_deref(), report_exit),
    }
}

/// `fde report` for a resolved target: print the report, record the review
/// entry, return the exit code. Shared with `fde intake done`.
fn report_exit(t: &ResolvedTarget, state: &Path) -> i32 {
    match evidence::report(t, state) {
        // The text is printed first in every determined case; a
        // failed write is undetermined whatever the verdict.
        Determination::Known(r) => {
            // fde-delegate-all R8: the first report exit 0 records
            // the completion review entry. Ruling F22: a failed
            // recording is undeterminable, so the report exits 2
            // (the text is still printed first); the next trigger
            // retries. Ruling F20a: a halt on an undetermined
            // requirement of a delegated target records one
            // `stopped` entry per fingerprint + epoch; the exit
            // code stays non-zero either way.
            let mut record_failed = false;
            if matches!(r.verdict, Verdict::Clean(_)) {
                if let Err(why) = postreview::ensure_recorded(t, state) {
                    record_failed = true;
                    let _ = writeln!(
                        std::io::stderr(),
                        "fde report: the completion review entry is NOT recorded: {why}"
                    );
                }
            } else if let Some(s) = &r.stopped {
                if let Err(why) = postreview::ensure_stopped_recorded(t, state, s) {
                    record_failed = true;
                    let _ = writeln!(
                        std::io::stderr(),
                        "fde report: the stopped review entry is NOT recorded: {why}"
                    );
                }
            }
            // fde-t8 R3: an unfinished target shows its stall (display only;
            // the exit code is the verdict's).
            let stall_line = if matches!(r.verdict, Verdict::Clean(_)) {
                None
            } else {
                stall::display_line(t, state)
            };
            match emit(&format!(
                "{}\n{}",
                r.text.trim_end_matches('\n'),
                [
                    stall_line,
                    Some(owner::report_line(state, &t.state_key)),
                    stop_gate::advisory_report_line(state, &t.root),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("\n")
            )) {
                0 if record_failed => EXIT_UNDETERMINED,
                0 => verdict_exit(r.verdict),
                failed => failed,
            }
        }
        Determination::Undetermined(why) => undetermined(why),
    }
}

/// `fde status TARGET` for a TARGET that does not exist: when it is (any
/// spelling of, see [`target::absent_root_candidates`]) the root of a
/// registered target that is gone, the answer is exit 1 naming `fde forget`.
/// `None` means "not that case": the ordinary resolution runs (and answers a
/// nonexistent unregistered path as undetermined, exit 2). A registration
/// that cannot be read, or a root whose existence cannot be observed, is
/// exit 2 here.
fn status_of_gone(target: Option<&Path>) -> Option<i32> {
    let t = target?;
    let start = if t.is_absolute() {
        t.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(t)
    };
    match std::fs::symlink_metadata(&start) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        // Exists (or cannot be stat'ed): the ordinary path decides.
        _ => return None,
    }
    let state = match target::state_dir() {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => return Some(undetermined(why)),
    };
    let candidates = match target::absent_root_candidates(&start) {
        Determination::Known(c) => c,
        Determination::Undetermined(why) => return Some(undetermined(why)),
    };
    for cand in candidates {
        let registered = match ratify::registered_at(&state, &cand) {
            Determination::Known(Some(r)) => r,
            Determination::Known(None) => continue,
            Determination::Undetermined(why) => return Some(undetermined(why)),
        };
        match target::presence(&registered.root) {
            Determination::Known(target::Presence::Gone) => {
                let root = registered.root.display();
                let _ = writeln!(
                    std::io::stderr(),
                    "fde: unratified: registered target {root} is gone (its directory no \
                     longer exists); run `fde forget {root}` to drop its state \
                     (zero evidence: run it; otherwise Ask approval then `fde forget --by-ask`)"
                );
                return Some(EXIT_NEGATIVE);
            }
            Determination::Known(target::Presence::Present) => continue,
            Determination::Undetermined(why) => return Some(undetermined(why)),
        }
    }
    None
}

/// `fde forget [TARGET]`: remove the state directory of the first candidate
/// ([`target::forget_candidates`]) that has one. Exit 0 removed / 1 not
/// registered / 2 undetermined. A refusal for a key taken from the
/// canonical-path fallback also names the git failure behind it.
/// `fde ratify`: the human form, or the delegated form (`--delegated
/// --verdict FILE`). The two forms never mix: every wrong combination is a
/// refusal (exit 1) that writes nothing.
fn run_ratify(
    target: Option<&Path>,
    spec: Option<&Path>,
    delegated: bool,
    verdict: Option<&Path>,
) -> i32 {
    match (delegated, verdict, spec) {
        (false, None, _) => with_target(target, |t, state| {
            verdict_exit(ratify::ratify(t, spec, state))
        }),
        (false, Some(_), _) => verdict_exit(Verdict::violation(
            "refused: --verdict is only for `fde ratify --delegated`",
        )),
        (true, None, _) => verdict_exit(Verdict::violation(
            "refused: `fde ratify --delegated` needs --verdict FILE (the verifier's verdict)",
        )),
        (true, Some(_), Some(_)) => verdict_exit(Verdict::violation(
            "refused: --delegated ratifies the registered spec on a verdict; it does not take --spec",
        )),
        (true, Some(v), None) => {
            // N11: a stale gate cannot be trusted to enforce what delegated
            // ratification relies on; refuse before touching any state.
            let c = skew::check(skew::SELF_VERSION);
            if !c.is_ok() {
                let _ = writeln!(std::io::stderr(), "{}", c.message());
                return EXIT_UNDETERMINED;
            }
            with_target(target, |t, state| {
                verdict_exit(ratify::ratify_delegated(t, v, state))
            })
        }
    }
}

/// `fde skew`: exit 0 and the ok line on stdout, or exit 2 and the skew line on stderr.
fn run_skew(required: &str) -> i32 {
    let c = skew::check(required);
    if c.is_ok() {
        emit(&c.message())
    } else {
        let _ = writeln!(std::io::stderr(), "{}", c.message());
        EXIT_UNDETERMINED
    }
}

fn run_forget(target: Option<&Path>, by_ask: bool) -> i32 {
    let cwd = match std::env::current_dir() {
        Ok(c) => c,
        Err(e) => return undetermined(format!("cannot read the current directory: {e}")),
    };
    let state = match target::state_dir() {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => return undetermined(why),
    };
    let plan = match target::forget_candidates(target, &cwd) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => return undetermined(why),
    };
    let mut refusal = None;
    for (root, key) in &plan.candidates {
        // R4: an owned registration is forgotten by its owner or the
        // session-master only; the human's `--by-ask` route is exempt.
        if !by_ask && ratify::is_registered_key(&state, key) {
            if let Err(why) = owner::authorize(&state, key, root, "forget") {
                return verdict_exit(Verdict::violation(why));
            }
        }
        let v = if by_ask {
            ratify::forget_by_ask(&state, root, key)
        } else {
            ratify::forget(&state, root, key)
        };
        if matches!(v, Verdict::Violation(_)) {
            // Not registered under this candidate; try the next one.
            if refusal.is_none() {
                refusal = Some(v);
            }
            continue;
        }
        return verdict_exit(v);
    }
    match (refusal, plan.git_failure) {
        (Some(Verdict::Violation(why)), Some(git_why)) => {
            verdict_exit(Verdict::violation(format!(
                "{why} (keyed by its canonical path because git could not resolve it: {git_why})"
            )))
        }
        (Some(v), _) => verdict_exit(v),
        // `forget_candidates` never answers an empty list; reaching here is a
        // wiring error, answered restrictively.
        (None, _) => undetermined("no candidate state key to forget"),
    }
}

fn record(kind: evidence::Kind, a: RecordArgs) -> i32 {
    with_target(a.target.as_deref(), |t, state| {
        verdict_exit(evidence::record(
            kind,
            &a.req,
            &a.cmd,
            t,
            state,
            a.author.as_deref(),
            a.tdd_task.as_deref(),
        ))
    })
}
