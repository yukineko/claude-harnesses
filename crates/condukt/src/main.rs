//! condukt — deterministic orchestration engine for Claude Code.
//!
//! The LLM (the `/condukt` skill + interpreter/worker/verifier agents) does the
//! judgement work: interpret a request, decompose it into tasks, implement and
//! verify each. This binary does the deterministic work the LLM should not
//! eyeball: schedule tasks into parallel/serial batches by file-conflict
//! analysis, manage the git-worktree lifecycle, track run state, and gate
//! completion. Hooks (restore/statusline) never break a turn — they exit 0.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod abandon_gate;
mod adversarial;
mod agents_check;
mod askroute;
mod checkpoint;
mod circuit;
mod claim;
mod config;
mod consensus;
mod diffrisk_record;
mod editgate;
mod env_lock;
mod escalate;
mod finding_reconcile;
mod gate_exec;
mod gatelog;
mod hooks;
mod install;
mod learning_signal;
mod lessons;
mod lock;
mod model;
mod oracle;
mod pass_cache;
mod policy;
mod pr;
mod precedent;
mod proof_archive;
mod replan;
mod review_brief;
mod review_order;
mod review_worthiness;
mod run_cap;
mod run_identity;
mod run_policy;
mod runtime_conflict;
mod schedule;
mod shadow_run;
mod state;
mod status;
mod store;
mod subagent_stop;
mod teardown_gate;
mod testscope;
mod testscope_hook;
mod timings;
#[cfg(test)]
mod verifier_f7a0cadc;
mod verifier_record;
mod verify;
mod worktree;
mod wt_reap;
mod wt_reconcile;

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand};
use config::Config;
use harness_core::verdict::{Determination, Required};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(
    name = "condukt",
    version,
    about = "Deterministic orchestration engine for Claude Code"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// SessionStart hook: remind about unfinished runs / orphan worktrees.
    Restore,
    /// One-line progress readout for the statusLine.
    Statusline,
    /// PostToolUse hook: after a worker's Edit/Write/MultiEdit to a Rust file
    /// inside a live condukt worktree, deterministically decide (via the
    /// edit-time compile gate) whether the edit left the crate broken. On a real
    /// non-fallback broken verdict it prints one line of JSON
    /// `{"decision":"block","reason":<diagnostics>}` so the worker fixes it in
    /// the same turn. A panic in the gate body also blocks (fail-closed via
    /// `run_posttooluse_guarded`); other non-broken outcomes print nothing.
    Editgate,
    /// PreToolUse(Bash) hook: deny a full-suite `cargo test`, a mid-run
    /// main merge inside a condukt task worktree, a same-tree rerun of a
    /// test (bare, via `tdd red|green --cmd`, or `state test`), and a test
    /// target outside the owning task's scope inside its worktree; records
    /// the per-session marker `state set --status running` requires (see
    /// `testscope.rs`). Prints a `permissionDecision: deny` / `ask` JSON
    /// (`ask`: the only prior of a rerun is unconfirmed) or nothing; a panic exits 2 (fail-closed via `run_pretooluse_guarded`).
    Testscope,
    /// PostToolUse / PostToolUseFailure(Bash) hook: confirm that a test
    /// command `condukt testscope` recorded as pending actually executed
    /// (matched by `tool_use_id`; an interrupted run counts). A Bash call with
    /// no test command prints nothing and writes nothing. It never blocks: a
    /// ledger IO failure or a panic prints a `systemMessage` saying the
    /// confirmation was not recorded (the rows stay pending, so a rerun asks)
    /// and exits 0 (see `testscope.rs`).
    TestscopeConfirm,
    /// SubagentStop hook: when a child sub-agent terminates, advance the owning
    /// run task's durable `updated_at` — the timestamp `state probe`, `circuit
    /// check` and the claim reap gate measure idleness against — to that moment.
    /// Writes ONLY when the payload is attributable: unparseable stdin, a
    /// non-SubagentStop event, no readable run state, a cwd outside every
    /// recorded task worktree, an ambiguous match, or a non-running task all
    /// leave the stored timestamp untouched and print the reason on stderr,
    /// because a fabricated heartbeat makes a dead child look alive. Exits 0
    /// always (observability, not a gate).
    SubagentStop,
    /// PostToolUse / UserPromptSubmit hook: refresh `heartbeat_at` on this
    /// session's `session-*` worktree registration (written at creation by
    /// `scripts/session-worktree-init.py`), at most once per 60s per record.
    /// Touches only records in the `session-worktrees` registry bucket that
    /// carry this session's id or name the worktree of the hook's cwd; creates
    /// nothing. NOT fail-soft: the heartbeat is what keeps `worktree reap` off
    /// a live session's worktree, so a failed refresh exits 1 with the reason
    /// on stderr instead of silently letting the registration age out. Ignores
    /// `CONDUKT_DISABLE` for the same reason — a disabled heartbeat makes a
    /// live worktree look dead.
    SessionHeartbeat,
    /// Compute a schedule from a decomposition JSON (stdin or --file).
    Schedule {
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Validate a decomposition JSON (stdin or --file).
    Validate {
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// git worktree lifecycle.
    Worktree {
        #[command(subcommand)]
        action: WtAction,
    },
    /// Run-state tracking and the completion gate.
    State {
        #[command(subcommand)]
        // Boxed: `StateAction::Set` is large (see its allow below), which
        // would otherwise make every `Command` value that size.
        action: Box<StateAction>,
    },
    /// Central graded autonomy policy: map a decision's risk x reversibility x
    /// confidence to auto|escalate|block.
    Policy {
        #[command(subcommand)]
        action: PolicyAction,
    },
    /// Deterministic verifier-stage helpers (formatting only; the fix DECISION
    /// stays with the LLM worker).
    Verify {
        #[command(subcommand)]
        action: VerifyAction,
    },
    /// Deterministic reflux-cascade helpers: classify a failing task's reflux
    /// facts into "escalate the model" vs "replan" (formatting/classification
    /// only; the fix/re-decomposition DECISION stays with the LLM).
    Replan {
        #[command(subcommand)]
        action: ReplanAction,
    },
    /// Deterministic RUN-POLICY gate: decide the next verify→docker→ship
    /// pipeline stage from a cheap-verify result, production-divergence, and
    /// change-risk (formatting/classification only; acting on the verdict —
    /// actually launching a Docker re-verify or proceeding to ship — stays
    /// the `/condukt` skill orchestration's job).
    RunPolicy {
        #[command(subcommand)]
        action: RunPolicyAction,
    },
    /// Deterministic CIRCUIT-BREAKER stop-condition gate: gather the three
    /// signals (consecutive-failure streak, budget-over-cap, idle/stall) for a
    /// run — an uncountable streak or unmeasurable idle trips; budget is
    /// opt-in — run the pure `decide_circuit` core, print the
    /// verdict + signals as JSON, journal it, and EXIT NONZERO when the breaker
    /// trips. The flow/condukt loops consult this each iteration
    /// (`if ! condukt circuit check --run RID; then stop; fi`).
    Circuit {
        #[command(subcommand)]
        action: CircuitAction,
    },
    /// Deterministic GATE-EXEC decision: for a gated task, decide whether it may
    /// auto-execute or must escalate. Classifies the task's action text (graded
    /// risk + reversibility), reads the autonomy policy — all FAIL-SOFT — runs
    /// the pure `decide_gate_exec` core, and EXITS NONZERO on escalate. On
    /// auto-exec it checkpoints the run first (recoverable) then journals. A
    /// caller does `if ! condukt gate check --run RID --task T; then escalate; fi`.
    Gate {
        #[command(subcommand)]
        action: GateAction,
    },
    /// Opt-in worker sandboxing: run a worker's build/test command through the
    /// docker exec backend (network + filesystem + resource isolation) when
    /// `[worker] sandbox_enabled` / `CONDUKT_WORKER_SANDBOX` is set, otherwise run
    /// it unchanged on the host. Fail-soft: docker-absent degrades to the
    /// `docker_unavailable` verdict (never a host fallback) and always exits 0.
    Sandbox {
        #[command(subcommand)]
        action: SandboxAction,
    },
    /// Multi-sample self-consistency: plan an opt-in fan-out, or tally N verifier
    /// verdicts for one task into a majority winner + escalate-to-opus decision.
    Consensus {
        #[command(subcommand)]
        action: ConsensusAction,
    },
    /// Adversarial refutation panel (verification-side fan-out): plan an opt-in
    /// N-skeptic panel for a high-stakes completion, or adjudicate N skeptic
    /// ballots for one artifact into a fail-closed block/escalate/pass decision.
    /// Complements `consensus` (which fans out generation, not verification).
    Adversarial {
        #[command(subcommand)]
        action: AdversarialAction,
    },
    /// Create ~/.condukt and a default config.toml.
    Init,
    /// Merge the SessionStart hook into ~/.claude/settings.json (manual install).
    Install {
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove condukt hooks from ~/.claude/settings.json.
    Uninstall,
    /// Print ~/.condukt/knowledge.md to stdout (empty output if absent).
    Knowledge,
    /// Cross-task learning (WRITE/capture side): deterministically harvest a
    /// completed run's grounding facts (goal, per-task title/done_criteria/
    /// status, findings summaries) as JSON so the SKILL's Phase-8 close-out can
    /// author ONE reusable lesson grounded in facts and append it via
    /// `fugu-router lessons add`. Fail-soft: a missing/corrupt run prints `{}`
    /// and exits 0 (never breaks the close-out turn).
    Lessons {
        #[command(subcommand)]
        action: LessonsAction,
    },
    /// Cross-task learning (MEASUREMENT side): deterministically aggregate the
    /// retrieval ledger (`harness_core::retrieval`, hit/miss per run_id) against
    /// per-run replan totals (`state::load_replan_records`) into
    /// `mean_replan_reduction_ratio` — how much lower the mean replan count is
    /// for runs where a lesson was injected vs runs where it wasn't. Purely
    /// additive/read-only: never mutates either ledger. Fail-soft: an absent
    /// store yields the zero shape (`ratio: null`, sample sizes 0) and exits 0.
    LearningSignal,
    /// Terminal external-loop step: open a PR via the gh CLI. Push/PR stays
    /// BEHIND the GATED human approval — the actual `gh pr create` runs ONLY with
    /// `--execute` (supplied by the /condukt skill after approval). Uses gh's own
    /// auth (no API key). Fail-soft: gh absent/unauthenticated degrades to
    /// local-commit-only and exits 0 (never breaks the turn).
    Pr {
        #[command(subcommand)]
        action: PrAction,
    },
    /// Show open runs and their tasks as an ASCII tree.
    Status {
        /// Include all runs, not just open ones.
        #[arg(long)]
        all: bool,
    },
    /// Deterministic per-item reviewer digest: compose a "here's what
    /// changed, why it's risky, look here first" brief for one run/task from
    /// STATIC persisted signals only (decomposition intent, blastguard
    /// sensitive-path classification, the overwatch violation ledger) — no
    /// LLM, no runtime API call, no live git diff.
    ReviewBrief {
        #[arg(long)]
        run: String,
        #[arg(long)]
        task: String,
        /// Output format: `md` (default) or `json`.
        #[arg(long, default_value = "md")]
        format: String,
    },
    /// Run one iteration of the test-fix cycle for the given module type.
    ///
    /// Executes build/deploy/test in the sequence appropriate for the module:
    ///   server: deploy → test
    ///   client: build → test
    ///   e2e:    build → deploy → test
    ///
    /// Prints a JSON object with iteration, failure_count, stop, and stop_reason.
    /// Exit 0 while progress is being made; exit 1 when stop=true and tests failed.
    Loop {
        /// Module type determines the cycle sequence.
        #[arg(long, value_name = "server|client|e2e")]
        module: String,
        /// Which iteration this is (informational; included in JSON output).
        #[arg(long, default_value = "1")]
        iteration: usize,
        /// Failure count from the previous iteration (used for no-progress detection).
        #[arg(long)]
        prev_failures: Option<usize>,
        /// Iteration cap for this invocation, overriding `[loop] max_iters` in
        /// config.toml. An `--iteration` above the cap is refused without running
        /// the cycle: stop=true, a stop_reason naming the cap, exit 1.
        #[arg(long)]
        max_iters: Option<usize>,
    },
    /// Durable async escalation channel: enqueue / list / resolve out-of-band
    /// questions in a per-project persistent store, so a blocked or GATED task
    /// records "I need a human answer for X" and keeps going instead of blocking
    /// inline on an AskUserQuestion. Backed by
    /// `<state_dir>/<project-key>/escalations.json` (atomic writes; a missing
    /// file is empty, an unreadable or corrupt one is an error).
    Escalate {
        #[command(subcommand)]
        action: EscalateAction,
    },
    /// Precedent store for `review-brief`'s novelty/precedent downgrade
    /// (Google LSC "reviewed-once-applied-broadly"): ratify a change's
    /// declared shape (touched files + target symbols) as routine, list what
    /// is ratified, or check whether a candidate shape matches. Backed by
    /// `<state_dir>/<project-key>/precedents.json` (atomic writes; a missing
    /// file is empty, an unreadable or corrupt one is an error).
    Precedent {
        #[command(subcommand)]
        action: PrecedentAction,
    },
    /// Deterministic review-WORTHINESS (review-COST) scoring — a signal
    /// distinct from blastguard/diffrisk's blast-radius: how much human
    /// review attention a change WARRANTS, judged from its own shape (size,
    /// net deletion, missing rationale, absent task link). Feeds a future
    /// review-budget allocator. Primary mode takes the signals directly as
    /// flags (fully deterministic, no git needed); `--from-git` is an
    /// optional fail-soft convenience that gathers them from a live repo.
    ReviewWorthiness {
        /// Number of files touched by the change.
        #[arg(long, default_value_t = 0)]
        files: u32,
        /// Total inserted lines.
        #[arg(long, default_value_t = 0)]
        insertions: u64,
        /// Total deleted lines.
        #[arg(long, default_value_t = 0)]
        deletions: u64,
        /// The change carries a non-empty rationale (commit body).
        #[arg(long, conflicts_with = "no_rationale")]
        rationale: bool,
        /// The change carries NO rationale. Mutually exclusive with
        /// `--rationale`. Default (neither flag given): `false` (no
        /// rationale) — a pessimistic default so an automated caller that
        /// forgets to pass either flag gets the conservative (more
        /// review-worthy) reading rather than a silently optimistic one.
        #[arg(long, conflicts_with = "rationale")]
        no_rationale: bool,
        /// The change is linked to a tracked task/backlog id.
        #[arg(long, conflicts_with = "no_task_link")]
        task_link: bool,
        /// The change is NOT linked to a tracked task/backlog id. Mutually
        /// exclusive with `--task-link`. Default (neither flag given):
        /// `false` (no task link) — same pessimistic-default rationale as
        /// `--no-rationale`.
        #[arg(long, conflicts_with = "task_link")]
        no_task_link: bool,
        /// Emit structured JSON (`{score, drivers, inputs}`) instead of the
        /// human-readable default.
        #[arg(long)]
        json: bool,
        /// Convenience mode: gather files/insertions/deletions from `git
        /// diff --numstat <base> <head>` and rationale/task-link from `git
        /// log --format=%B <base>..<head>` instead of reading `--files`/
        /// `--insertions`/`--deletions`/`--rationale`/`--task-link`.
        /// Fail-soft: any git failure degrades to zeros/false and still
        /// prints a score, never errors. The flag-driven mode above (no
        /// `--from-git`) is the tested, hermetic, primary contract.
        #[arg(long)]
        from_git: bool,
        /// `--from-git` base ref. Default: `HEAD~1`.
        #[arg(long, default_value = "HEAD~1")]
        base: String,
        /// `--from-git` head ref. Default: `HEAD`.
        #[arg(long, default_value = "HEAD")]
        head: String,
    },
    /// Deterministic review-ORDER pass: reorders a diff's hunks so a human
    /// reviews top-to-bottom instead of git's flat VCS (alphabetical file)
    /// order — clustering logically-connected hunks together and ordering
    /// definitions before the hunks that reference them. A companion to
    /// `review-worthiness` (which scores how much attention a change
    /// warrants); this answers what ORDER to read it in.
    ///
    /// Primary mode: `--diff-file <path>` reads a unified diff from a file
    /// (fully hermetic/tested contract). Convenience mode: `--from-git`
    /// gathers the diff via `git diff <base> <head>` instead, fail-soft (a
    /// git failure degrades to an empty diff / empty order, never errors).
    /// Either mode then reads each changed file's CURRENT contents from cwd
    /// (fail-soft: a missing/unreadable source file just yields no
    /// dependency edges for that hunk).
    DiffriskReport {
        /// Emit one JSON object instead of the human-readable summary.
        #[arg(long)]
        json: bool,
    },
    ReviewOrder {
        /// Read a unified diff from this file (the hermetic, tested mode).
        #[arg(long)]
        diff_file: Option<String>,
        /// Convenience: gather the diff via `git diff <base> <head>` in cwd
        /// instead of `--diff-file`. Fail-soft: any git failure degrades to
        /// an empty diff.
        #[arg(long)]
        from_git: bool,
        /// `--from-git` base ref. Default: `HEAD~1`.
        #[arg(long, default_value = "HEAD~1")]
        base: String,
        /// `--from-git` head ref. Default: `HEAD`.
        #[arg(long, default_value = "HEAD")]
        head: String,
        /// Emit structured JSON (`{clusters, hunks}`) instead of the
        /// human-readable default.
        #[arg(long)]
        json: bool,
    },
    /// Opt-in, manually-triggered speculative execution of the SAME task under
    /// a second model, purely to generate a clean pass/fail/cost/duration
    /// comparison data point for fugu-router. No automatic trigger exists (no
    /// API exposes remaining rate-limit window time) — `exec` always requires
    /// `enable` to have been run first, and the shadow worktree is discarded
    /// (never merged) once evaluated.
    ShadowRun {
        #[command(subcommand)]
        action: shadow_run::ShadowRunAction,
    },
    /// Sub-agent liveness check (wraps `overwatch subagents`).
    Agents {
        #[command(subcommand)]
        action: agents_check::AgentsAction,
    },
}

/// Default Jaccard-similarity tolerance for `match_precedent` when no
/// `--tolerance` override is given. Chosen conservatively (fairly strict,
/// well above 0.5) so an ambiguous/near-miss shape does NOT silently
/// downgrade review attention — the precedent mechanism should only fire on
/// genuinely near-identical declared shapes.
const DEFAULT_PRECEDENT_TOLERANCE: f64 = 0.8;

#[derive(Subcommand)]
enum PrecedentAction {
    /// Ratify a declared shape (files + symbols) as a routine precedent:
    /// computes its structural fingerprint, stamps `ratified_ts` from
    /// wall-clock seconds (observability only), and persists it. Prints the
    /// stored record as JSON.
    Ratify {
        /// Comma-separated list of declared touched files.
        #[arg(long)]
        files: String,
        /// Comma-separated list of declared target symbols.
        #[arg(long, default_value = "")]
        symbols: String,
        /// Free-text note describing what this precedent covers.
        #[arg(long, default_value = "")]
        note: String,
    },
    /// List all ratified precedents. Human-readable by default; `--json`
    /// prints the records as a JSON array. Fail-soft: an empty/absent store
    /// prints nothing (or `[]` for `--json`) and exits 0.
    List {
        /// Emit JSON instead of the human-readable table.
        #[arg(long)]
        json: bool,
    },
    /// Check whether a candidate declared shape matches any ratified
    /// precedent (debugging / F->P proof helper). Prints the match (or "no
    /// match") as JSON; exits 0 either way.
    Check {
        /// Comma-separated list of candidate touched files.
        #[arg(long)]
        files: String,
        /// Comma-separated list of candidate target symbols.
        #[arg(long, default_value = "")]
        symbols: String,
        /// Jaccard-similarity tolerance override.
        #[arg(long)]
        tolerance: Option<f64>,
    },
}

#[derive(Subcommand)]
enum EscalateAction {
    /// Enqueue a new escalation and print the created record as JSON (its `id`
    /// on the first line for easy capture, then the pretty record). Persists to
    /// the durable per-project store.
    Add {
        /// The run this question belongs to.
        #[arg(long)]
        run: String,
        /// The task within the run that is blocked on the answer.
        #[arg(long)]
        task: String,
        /// The question being asked.
        #[arg(long)]
        question: String,
        /// One offered option; repeat `--option` for each.
        #[arg(long = "option")]
        option: Vec<String>,
        /// 0-based index of the recommended option.
        #[arg(long, default_value_t = 0)]
        recommend: usize,
    },
    /// List the still-OPEN (unresolved) escalations for a run. Human-readable by
    /// default; `--json` prints the records as a JSON array.
    List {
        #[arg(long)]
        run: String,
        /// Emit JSON instead of the human-readable table.
        #[arg(long)]
        json: bool,
    },
    /// Resolve an escalation by id, recording the chosen option. The record stays
    /// in the store (now resolved, with its answer) so the task can resume.
    Resolve {
        #[arg(long)]
        id: String,
        /// The chosen option (should be one of the recorded options).
        #[arg(long)]
        choice: String,
    },
}

#[derive(Subcommand)]
enum WtAction {
    /// Create a worktree at <worktree_base>/<topic> on a new branch; prints path.
    Create {
        #[arg(long)]
        topic: String,
        #[arg(long)]
        branch: String,
        /// Cross-session namespace (the run id). Task ids are per-run and not
        /// comparable across runs, while worktree_base is machine-global, so two
        /// concurrent sessions emitting the same task id would otherwise collide
        /// on the dir AND on the branch ref (where the stale-ref `branch -D` in
        /// create() could destroy the peer's unmerged commits). With --run the
        /// worktree becomes <worktree_base>/<run>-<topic> and the branch becomes
        /// <prefix>/<run>/<name>. Omit it for the legacy un-namespaced layout.
        #[arg(long)]
        run: Option<String>,
    },
    /// Merge <branch> into the configured default branch.
    Merge {
        #[arg(long)]
        branch: String,
        /// Optional run id whose task owns this branch. Giving --run and
        /// --task together names the task: every commit the merge would land
        /// must then carry `Condukt-Task: <run>/<task>` (a recorded
        /// `branch.<b>.conduktTask` must agree with the pair), and on success
        /// `merge_completed_at` is stamped on that task (set-once). Omit both
        /// and no trailer check runs, even when a `conduktTask` record exists;
        /// the merge proof contract (backlog 7768aeaf, README "Merge proof
        /// contract") still resolves the task from that record. Only a branch
        /// with neither the pair nor a record is task-less (no contract check).
        /// A fix/feature task is refused (`merge-proof-contract(<item>)`)
        /// without valid real tdd proofs. Giving only one of the two refuses
        /// (`merge-task-undetermined`). condukt's own merges always name the
        /// task.
        #[arg(long)]
        run: Option<String>,
        /// Optional task id naming the task that owns this branch (requires
        /// --run; see --run for the trailer guard it turns on).
        #[arg(long)]
        task: Option<String>,
    },
    /// Reconcile a blocked merge (design 625aa170 B): apply the RECORDED
    /// resolution (`overwatch resolve-merge-conflict --id <id> --choose ...`) for
    /// conflict <id> and complete the merge. Ours→`merge -s ours`,
    /// Theirs→`merge -X theirs`, Manual→materialize markers for a human to finish.
    /// The `Condukt-Task` trailer guard applies only when the held merge named
    /// a task (the hold's `task_named`); a hold without that flag applies it.
    /// Theirs and a clean Manual enforce the merge proof contract (task from
    /// `conduktTask`); a violating clean Manual is rolled back.
    ResolveMerge {
        #[arg(long)]
        id: String,
    },
    /// Remove a worktree and (best-effort) delete its branch. Refused (non-zero)
    /// while the task that owns it is not verified, or when that cannot be
    /// determined (backlog 6180333a; see `teardown_gate`). The explicit release
    /// is `state abandon --task` (or `state cancel`); there is no bypass flag.
    Remove {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        branch: Option<String>,
    },
    /// Discard an experiment task's worktree WITHOUT merging: record the branch
    /// SHA + diff stat as a learning artifact onto the task's findings, remove
    /// the worktree, force-delete the (unmerged) branch, and mark the task
    /// `discarded` so the completion gate treats it as resolved-by-learning.
    Discard {
        #[arg(long)]
        run: String,
        #[arg(long)]
        task: String,
    },
    /// Cross-check the worktrees on disk against condukt's run state and the
    /// primary tree, and report a three-valued live/dead/undetermined verdict
    /// per worktree — plus whether each holds uncommitted work and whether it
    /// may be deleted.
    ///
    /// This is the answer to "I cannot tell whether that worktree is alive".
    /// Deletion is the only irreversible operation involved, so every
    /// undetermined input resolves to KEEP: an unattributable directory, an
    /// unreadable run-state file, or a `git status` that will not run all make
    /// a worktree non-removable. The primary (main) working tree is
    /// reconciled and reported like any other, and is never removable.
    Reconcile {
        /// Emit the full machine-readable report (the resume surface: which
        /// worktrees still hold unfinished or preserved work).
        #[arg(long)]
        json: bool,
        /// Commit the full content (tracked AND untracked) of every dead,
        /// dirty worktree of this repo to `refs/preserved/<name>` before
        /// judging it, so that deleting it cannot lose work. Uses a throwaway
        /// index: the working tree is not modified.
        #[arg(long)]
        preserve: bool,
        /// Print the removability decision for EVERY combination of its
        /// inputs and exit. condukt has no library target, so this is how the
        /// integration test drives the pure decision function across its whole
        /// input space.
        #[arg(long)]
        decision_table: bool,
    },
    /// Discover which worktrees an interrupted session's work can be picked up
    /// from, by consuming the SAME reconciliation the GC consumes.
    ///
    /// `worktree reconcile` asks "may I delete this?"; this asks the opposite,
    /// "may the next session PICK THIS UP?", and the restrictive side is a
    /// third thing: **neither resume nor discard**. Resuming a worktree someone
    /// may still be inside puts two sessions in one git index (CLAUDE.md §8 —
    /// the one conflict git cannot resolve), so anything short of positively
    /// "nobody is there" is not offered; and writing a worktree off as "nothing
    /// to resume" loses the work as surely as deleting it, so a non-offer
    /// reports no disposal verdict at all.
    ///
    /// PRINT-ONLY: it resumes nothing, deletes nothing, writes no run state,
    /// creates or deletes no ref, and modifies no working tree or index.
    /// Stated exactly rather than as a blanket "writes nothing", because two
    /// writes DO happen and a docstring that hid them would be the drift this
    /// repo treats as a defect: the shared multi-sample progress engine
    /// persists a sample per claimed worktree (that is how "is it still
    /// moving?" is answerable at all), and comparing a worktree against an
    /// EXISTING `refs/preserved/...` ref writes unreferenced git objects
    /// through a throwaway index. Neither is reachable from the resume verdict
    /// and neither touches the work itself.
    ///
    /// Discovery answers WHICH run; the emitted `condukt state resume-context
    /// --run <id>` answers what is left IN that run.
    ResumeCandidates {
        /// Emit the machine-readable report.
        #[arg(long)]
        json: bool,
        /// Print the resume verdict for EVERY combination of its inputs and
        /// exit — the resume mirror of `reconcile --decision-table`.
        #[arg(long)]
        decision_table: bool,
    },
    /// Report worktrees under worktree_base that git does not register, and
    /// delete the ones the reconcile gate says are safe (`--remove`).
    ///
    /// Deletion is reachable ONLY through `wt_reconcile::is_removable`: a
    /// directory that cannot be attributed, that a running task occupies, or
    /// whose uncommitted content cannot be read (or has not been preserved) is
    /// reported with the reason it was kept, and left on disk.
    Cleanup {
        #[arg(long)]
        remove: bool,
        /// Preserve dead-but-dirty content to `refs/preserved/<name>` first,
        /// which is what makes such a worktree removable at all.
        #[arg(long)]
        preserve: bool,
    },
    /// Remove finished `session-*` worktrees (user ruling 2026-09-30, backlog
    /// 491f6e94). A git-registered worktree on a `session-*` branch is removed
    /// (`git worktree remove`, no --force) only when its session registration
    /// has aged out under the reconcile death rule, its branch is an ancestor
    /// of the default branch, and its tree is clean including untracked files.
    /// Everything else is kept; every worktree is printed as `removed`, `kept`
    /// or `kept (undetermined)` with its reason. Death needs two probes a
    /// window apart, so the first run on a fresh worktree removes nothing.
    /// After a removal, the removed worktree's branch is deleted with the safe
    /// `git branch -d` iff it is still an ancestor of the default branch
    /// (backlog eea7c61f); branches of worktrees it did not remove are never
    /// touched.
    ///
    /// Exit 0 means the pass completed (undetermined worktrees are kept and
    /// counted in the summary, not an error); exit 1 means an authorised
    /// removal, its cleanup, or an authorised branch delete (printed as
    /// `FAILED to delete branch <name>`) failed, or the reconciliation could
    /// not run.
    /// Never run automatically.
    Reap,
    /// List registered worktrees (path<TAB>branch).
    List,
}

#[derive(Subcommand)]
enum ConsensusAction {
    /// Decide whether a task should fan out into N candidate implementations.
    /// OPT-IN: enabled only by config `[consensus] enabled` / `CONDUKT_CONSENSUS`,
    /// or a per-task `--risk high`. Prints `{enabled,samples,threshold,risk}` and
    /// exits 0 when a fan-out is warranted (so the skill can branch on the exit
    /// code, like `state autonomy-check`), 1 for the ordinary single-sample path.
    Plan {
        /// Per-task risk flag; "high"/"critical" forces fan-out even when the
        /// global switch is off.
        #[arg(long)]
        risk: Option<String>,
    },
    /// Tally N verifier verdicts (JSON on stdin or --file) for the same task into
    /// a majority winner, agreement rate, and escalate-to-opus decision. Prints
    /// the decision JSON; exits 0 when a consensus winner is taken, 1 when the
    /// caller should escalate (all-fail, tie, or agreement below threshold).
    ///
    /// Input is either a bare array of verdicts or an object
    /// `{"verdicts":[...],"threshold":0.5}`. Each verdict is
    /// `{"candidate":"<id>","pass":<bool>,"group":"<optional answer bucket>"}`.
    Vote {
        #[arg(long)]
        file: Option<PathBuf>,
        /// Agreement threshold override (CLI > JSON > config > built-in default).
        #[arg(long)]
        threshold: Option<f64>,
        /// REQUIRED. How many candidate verdicts you actually spawned (the
        /// fan-out plan size). A verifier that went silent (crashed / timed
        /// out / never returned) is then detected and forces an escalate —
        /// instead of the verdicts that DID arrive being silently tallied as
        /// if that was the whole panel. This is mandatory, not defaulted:
        /// silently defaulting it to the number received would re-open the
        /// exact silence→pass fail-open this flag closes (CLAUDE.md §3 —
        /// "cannot determine" must resolve to the restrictive side, never
        /// silently to "fine").
        #[arg(long)]
        expected: usize,
    },
}

#[derive(Subcommand)]
enum AdversarialAction {
    /// Decide whether a completion warrants an adversarial panel. OPT-IN only:
    /// engaged by config.toml `[adversarial] enabled` or the env switch
    /// `CONDUKT_ADVERSARIAL` (1/true). A high-stakes change (any `--touched`
    /// path under a GATE crate) is echoed as `high_stakes` but does NOT engage
    /// the panel. Prints the plan
    /// JSON and exits 0 when a panel is warranted (so the skill can branch on
    /// the exit code, like `consensus plan` / `state autonomy-check`), 1 for the
    /// ordinary single-verifier path.
    Plan {
        /// A changed path (repeatable). A path under `crates/<gate>/` sets
        /// `high_stakes` in the output; it does not engage the panel.
        #[arg(long = "touched")]
        touched: Vec<String>,
        /// Panel width override (clamped to [2, MAX_PANEL] when engaged).
        #[arg(long)]
        size: Option<usize>,
    },
    /// Adjudicate N independent skeptic ballots (JSON on stdin or --file) for the
    /// SAME artifact into a fail-closed decision. Prints the decision JSON; exits
    /// 0 when the artifact passes, 1 when the caller must NOT auto-accept (block
    /// or escalate — the `outcome` field distinguishes them, so the skill can
    /// tell this apart from a hard error).
    ///
    /// Input is either a bare array of ballots or an object
    /// `{"votes":[...],"min_voters":2,"block_ratio":0.5}`. Each ballot is
    /// `{"skeptic":"<id>","ballot":"refute|pass|abstain","reason":"<optional>"}`.
    Adjudicate {
        #[arg(long)]
        file: Option<PathBuf>,
        /// Effective-voter floor override (below it the panel fails closed).
        #[arg(long)]
        min_voters: Option<usize>,
        /// Refute-ratio block threshold override (inclusive; [0.0, 1.0]).
        #[arg(long)]
        block_ratio: Option<f64>,
        /// REQUIRED. How many skeptics you actually spawned (the panel plan
        /// size). A skeptic that went silent (crashed / timed out / never
        /// returned a ballot) is then detected and forces an escalate —
        /// instead of the ballots that DID arrive being silently tallied as
        /// if that was the whole panel. This is mandatory, not defaulted:
        /// silently defaulting it to the number received would re-open the
        /// exact silence→pass fail-open this flag closes (CLAUDE.md §3 —
        /// "cannot determine" must resolve to the restrictive side, never
        /// silently to "fine").
        #[arg(long)]
        expected: usize,
    },
}

#[derive(Subcommand)]
enum LessonsAction {
    /// Emit a completed run's grounding facts as JSON (goal, per-task
    /// title/done_criteria/status, findings summaries). Deterministic plumbing
    /// for the SKILL Phase-8 lesson-capture step; the lesson TEXT stays the
    /// LLM's judgment. Fail-soft: a missing/corrupt run prints `{}` and exits 0.
    Harvest {
        #[arg(long)]
        run: String,
    },
    /// Aggregate the cross-project lessons store into a deterministic roll-up
    /// (no run arg): `{total, by_kind, source_runs, recent, retrieval}`. Makes
    /// the capture rate (= distinct `source_runs`) and the retrieval hit rate
    /// (= `retrieval.hits` / `retrieval.total`) machine-observable. Fail-soft:
    /// an empty or absent store prints the zero shape and exits 0.
    Stats,
    /// Run the deterministic lexical lessons search for `query`, record the
    /// retrieval (hit = search found ≥1 lesson) idempotently to the ledger
    /// keyed by `run`, and emit the injection `lessons_context` JSON array
    /// (the hit lessons, each with a `score`) on stdout — the same shape
    /// `fugu-router lessons search` emits, so the SKILL Phase-1 injection is a
    /// drop-in swap. Fail-soft: an empty/absent store or a zero-hit search
    /// prints `[]` and exits 0. Idempotent by `run`: re-recording the same run
    /// does not grow the ledger.
    RecordRetrieval {
        #[arg(long)]
        run: String,
        #[arg(long)]
        query: String,
        /// Search cutoff; defaults to the store's DEFAULT_K (3).
        #[arg(long)]
        k: Option<usize>,
    },
}

/// Outcome a driver declares on `state release-task --outcome`. Omitted = unspecified (counted as
/// NOT done); excluded = dropped after claiming, neither a failure nor progress.
#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum ReleaseOutcome {
    Done,
    Failed,
    Excluded,
}

/// The two durable positions of the shared autonomy switch. Two values, not a
/// bool, so `autonomy-set` rejects anything else at the CLI boundary instead of
/// writing a file that would later read back as `Undetermined`.
#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum AutonomySwitch {
    On,
    Off,
}

impl From<AutonomySwitch> for harness_core::autonomy::AutonomyMode {
    fn from(v: AutonomySwitch) -> Self {
        match v {
            AutonomySwitch::On => harness_core::autonomy::AutonomyMode::On,
            AutonomySwitch::Off => harness_core::autonomy::AutonomyMode::Off,
        }
    }
}

// `Set` carries many optional measurement/provenance fields (model/cost/
// agent-id/findings, routing basis/confidence/rationale, lines-changed)
// alongside the smaller variants; it's a short-lived CLI arg struct consumed
// once per process, so the size delta doesn't warrant boxing every field.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand)]
enum StateAction {
    /// Seed a run from a decomposition JSON; prints the run id on stdout.
    Init {
        #[arg(long)]
        run: Option<String>,
        #[arg(long)]
        file: Option<PathBuf>,
        /// Terminal or session label for identification (e.g. from `tty`).
        /// Shown in `state list` and included in conflict reports.
        #[arg(long)]
        label: Option<String>,
    },
    /// Check whether a decomposition's touched_files conflict with open runs.
    /// Exits 0 if no conflicts, exits 1 if conflicts are found (JSON on stdout).
    ConflictCheck {
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Probe the multi-sample PROGRESS (not liveness) of a run's RUNNING tasks:
    /// per task, the durable signals, the age since last durable advance, and the
    /// three-valued verdict (progressing|stalled|undetermined). The signals are
    /// TASK-SCOPED — the git HEAD of that task's OWN worktree plus its
    /// updated_at — so a commit made elsewhere in the shared repo is not read as
    /// this task advancing. Samples the same engine the claim reap gate uses, so
    /// repeated probes across the window are what let a task whose own worktree
    /// is frozen converge to `stalled`; a single probe of a task with no prior
    /// snapshot is `undetermined` by construction. A RUNNING task with no
    /// recorded worktree has no task-scoped signal at all and is reported
    /// `undetermined` (never `progressing`). Print-only: it reaps nothing. It
    /// also cannot see a worker editing files without committing — that reads as
    /// `stalled` after the window.
    Probe {
        #[arg(long)]
        run: String,
        #[arg(long)]
        json: bool,
    },
    /// Update one task's status (and optionally its worktree/branch).
    /// Passing --worktree/--branch without a value has no effect; use
    /// --clear-worktree / --clear-branch to explicitly erase the existing value.
    Set {
        #[arg(long)]
        run: String,
        #[arg(long)]
        task: String,
        #[arg(long)]
        status: String,
        #[arg(long)]
        worktree: Option<String>,
        #[arg(long)]
        branch: Option<String>,
        /// Explicitly clear the worktree field (set it to null).
        #[arg(long)]
        clear_worktree: bool,
        /// Explicitly clear the branch field (set it to null).
        #[arg(long)]
        clear_branch: bool,
        /// Model actually used to execute the task (recorded for fugu-router).
        /// Omitted → unchanged; falls back to the decomposition's suggested_model.
        #[arg(long)]
        model: Option<String>,
        /// Observed USD cost of the task (recorded for fugu-router). Omitted → unchanged.
        #[arg(long)]
        cost: Option<f64>,
        /// The Task-tool agentId of the worker/verifier subagent for this task
        /// (recorded for exact-match cost resolution against `gauge subagents`,
        /// instead of relying on description-string matching). Optional; omitted →
        /// `agent_id` unchanged.
        #[arg(long)]
        agent_id: Option<String>,
        /// Free-text learning summary to record onto the task's `findings`.
        /// Persists REGARDLESS of status (a failed/unmerged experiment still
        /// records what was learned). Omitted → findings unchanged.
        #[arg(long)]
        findings: Option<String>,
        /// The routing `Decision`'s `basis` ("learned"|"prior"|"gated") for this
        /// task from `route.json` (`fugu-router route --report`), recorded onto
        /// the fugu-router episode at record time. Omitted → unchanged.
        #[arg(long)]
        route_basis: Option<String>,
        /// The routing `Decision`'s `confidence` ("high"|"low") from `route.json`
        /// for this task. Omitted → unchanged.
        #[arg(long)]
        route_confidence: Option<String>,
        /// The routing `Decision`'s free-text `rationale` from `route.json` for
        /// this task. Omitted → unchanged.
        #[arg(long)]
        route_rationale: Option<String>,
        /// `git diff --stat` insertion count for this task's commit(s), measured
        /// by the skill before merge/worktree cleanup. Omitted → unchanged.
        #[arg(long)]
        lines_added: Option<u64>,
        /// `git diff --stat` deletion count for this task's commit(s), measured
        /// by the skill before merge/worktree cleanup. Omitted → unchanged.
        #[arg(long)]
        lines_removed: Option<u64>,
        /// Model used by the verifier (as opposed to the worker) that produced
        /// this task's verdict (recorded for fugu-router). Omitted → unchanged.
        #[arg(long)]
        verifier_model: Option<String>,
        /// Observed USD cost of the verifier's work on this task (recorded for
        /// fugu-router). Omitted → unchanged.
        #[arg(long)]
        verifier_cost: Option<f64>,
        /// The Task-tool agentId of the verifier subagent that produced this
        /// task's verdict (recorded for exact-match cost resolution against
        /// `gauge subagents`). Omitted → unchanged.
        #[arg(long)]
        verifier_agent_id: Option<String>,
        #[command(flatten)]
        verdict: verifier_record::VerdictArgs,
    },
    /// Print a run's full state as JSON.
    Show {
        #[arg(long)]
        run: String,
    },
    /// Print each task's per-phase timing breakdown (worker/verifier/merge).
    /// An unmeasured phase is rendered as an explicit `unmeasured` marker (or
    /// `null` under --json), NEVER as 0 seconds, so never-measured and
    /// completed-instantly stay distinguishable.
    Timings {
        #[arg(long)]
        run: String,
        /// Emit machine-readable JSON instead of the text table.
        #[arg(long)]
        json: bool,
    },
    /// Claim files for a run in the cross-session registry (PDO collision guard).
    /// With --file, claims those paths/globs; without, claims every touched_file
    /// in the run's decomposition. Prints a ClaimOutcome JSON. Exits 1 if any file
    /// was skipped because a live holder from another run owns it (hard skip).
    Claim {
        #[arg(long)]
        run: String,
        /// Session id of the owning Claude session (defaults to $CLAUDE_CODE_SESSION_ID).
        #[arg(long)]
        session: Option<String>,
        /// Specific file/glob to claim (repeatable). Omit to claim the run's
        /// whole decomposition footprint.
        #[arg(long)]
        file: Vec<String>,
    },
    /// Release files a run holds in the claim registry. With --file, releases just
    /// those; without, releases every file held by the run.
    Release {
        #[arg(long)]
        run: String,
        #[arg(long)]
        file: Vec<String>,
    },
    /// Refresh the heartbeat of every file a run holds (keep-alive so a live-but-
    /// quiet session is not reaped). Prints the number of claims refreshed.
    Heartbeat {
        #[arg(long)]
        run: String,
    },
    /// Print the live claim registry (stale entries reaped) as JSON.
    Claims,
    /// Claim tasks (by opaque hashkey) for a run in the cross-session task-claim
    /// registry. Prints a ClaimOutcome JSON (Skipped::file carries the hashkey).
    /// Exits 1 if any hashkey was skipped because a live holder from another run
    /// owns it (hard skip — callers must not process that task).
    ClaimTask {
        #[arg(long)]
        run: String,
        /// Session id of the owning Claude session (defaults to $CLAUDE_CODE_SESSION_ID).
        #[arg(long)]
        session: Option<String>,
        /// Human-readable task title, recorded for the execution-state view.
        #[arg(long)]
        title: Option<String>,
        /// Opaque task hashkey to claim (repeatable, at least one required).
        /// An empty or whitespace-only hashkey is rejected as a usage error
        /// (exit 2, nothing claimed) — it is never recorded as a claim key.
        #[arg(long, required = true, value_parser = parse_task_hashkey)]
        hashkey: Vec<String>,
        /// Mark the claim STATELESS: this run never writes run-state JSON (a
        /// `/flow` run). Only a marked claim is reaped on transcript evidence
        /// alone once its heartbeat lapses; an unmarked claim with no readable
        /// run state is kept forever (cannot determine => keep). Sticky across
        /// re-claims by the same run.
        #[arg(long)]
        stateless: bool,
    },
    /// Release task hashkeys held by `--run` from the task-claim registry (call
    /// when a task reaches a terminal status). Prints the number of claims
    /// released. A hashkey held by a DIFFERENT run is not released: it is named
    /// on stderr and the command exits 1. Every call first appends each
    /// hashkey's outcome to the run's item-outcome log, which `circuit check`
    /// reads as the failure streak of a run without run state; if that record
    /// cannot be written nothing is released and the command fails.
    ReleaseTask {
        #[arg(long)]
        run: String,
        /// Opaque task hashkey to release (repeatable, at least one required).
        /// An empty or whitespace-only hashkey is rejected as a usage error (exit 2).
        #[arg(long, required = true, value_parser = parse_task_hashkey)]
        hashkey: Vec<String>,
        /// The item's outcome: `done` (resets the failure streak), `failed`, or `excluded` (claimed
        /// then dropped without work: neither counts toward the streak nor resets it). Omitted →
        /// `unspecified`, which the breaker counts as a failure: an unasserted success is not progress.
        #[arg(long, value_enum)]
        outcome: Option<ReleaseOutcome>,
    },
    /// Exit 0 if a live claim (from any run) holds the given task hashkey, else
    /// exit 1. Prints a small JSON `{hashkey, claimed, holder_run}` for humans,
    /// but the exit code is the contract other tools should rely on. Exit 3 =
    /// the claim registry could not be read (undetermined). Exit 2 = invalid
    /// input (e.g. an empty or whitespace-only hashkey): no lookup happened and
    /// nothing is printed on stdout, so it can never be read as "not claimed".
    IsClaimed {
        #[arg(long, value_parser = parse_task_hashkey)]
        hashkey: String,
    },
    /// Join the live task-claim registry against the project backlog and write
    /// `execution-state.json`. Prints the resulting rows as JSON.
    ExecutionState,
    /// Record completed runs' outcomes to fugu-router (the learning signal).
    /// Deterministic, idempotent: only settled, not-yet-recorded runs are emitted,
    /// and each run is marked so repeated firings (e.g. the Stop hook) never
    /// double-record. Soft: a no-op when the fugu-router binary is not installed.
    /// A run with any episode that failed to record stays unrecorded (only the
    /// missing episodes are retried) and the command exits non-zero — except
    /// under `--stop-hook`, see below.
    RecordRun {
        /// Record one specific run. Omit with --all to sweep every settled run.
        #[arg(long)]
        run: Option<String>,
        /// Record every settled, not-yet-recorded run for this project.
        #[arg(long)]
        all: bool,
        /// Stop-hook mode (the form `hooks/hooks.json` runs): print nothing on
        /// stdout/stderr and exit 0. Every failure and every progress/info line
        /// (including the fugu-router child's own output) is appended to
        /// `<state_dir>/record-run-failures.log` instead. Unrecorded episodes
        /// stay unrecorded and are retried next firing, exactly as without it.
        /// (Operator ruling 2026-10-27: a Stop-time log pushes the turn's
        /// result report off screen.) If that log cannot be written, the line
        /// falls back to stderr rather than being lost.
        #[arg(long)]
        stop_hook: bool,
    },
    /// Exit 0 if the run is complete, else print reasons and exit 1.
    Gate {
        #[arg(long)]
        run: String,
    },
    /// List open runs (run_id<TAB>done/total<TAB>goal).
    List,
    /// Auto-reconcile: detect merged/gone branches and mark tasks verified.
    Reconcile {
        #[arg(long)]
        run: String,
        /// Preview changes without writing (dry run).
        #[arg(long)]
        dry_run: bool,
    },
    /// Aggregate stats across all runs (completion rate, task distribution).
    Stats,
    /// Resume context for a stopped run: pending/failed/done tasks as JSON.
    ResumeContext {
        #[arg(long)]
        run: String,
    },
    /// Run the project's test suite (from config [test].command or auto-detect).
    Test {
        #[arg(long)]
        run: String,
    },
    /// Reset running/failed tasks back to pending, clearing their worktree/branch refs.
    ///
    /// REPORTING is unconditional: every Running task whose liveness could not
    /// be determined is printed on stderr with its id, its class and its reason,
    /// whatever the exit code. A bare `nothing to abandon` is never the whole of
    /// stderr while anything is undetermined — that silence was the defect this
    /// path exists to fix.
    ///
    /// EXIT CODES for `--all-stuck` (the scan is tri-valued: a Running task is
    /// stuck, healthy, or UNDETERMINED — and the undetermined ones split by
    /// WHY, read off the per-signal `readable` flags, never off reason text):
    ///
    /// * 3 — at least one task is UNOBSERVABLE: a durable progress signal could
    ///   not be read at all (no `updated_at`, an unreadable worktree HEAD, a
    ///   task with no worktree), or a confirmed-stalled task's worktree
    ///   dirtiness could not be read by the uncommitted-work veto (backlog
    ///   `d65110df`; dirtiness is a veto, not a progress signal). The engine
    ///   tried to look and could not; no re-run fixes that on its own.
    /// * 0 — nothing was unobservable. Tasks that were confirmed stuck have been
    ///   abandoned (zero of them is still exit 0). This includes the case where
    ///   the only undetermined tasks are AWAITING-SAMPLE: every signal read
    ///   cleanly and the multi-sample window simply needs another observation,
    ///   which the first invocation on any TTL-stale task always does. Such a
    ///   task's liveness is genuinely unknown at that instant — it is NOT being
    ///   called healthy — but the state is self-resolving, bounded by the freeze
    ///   window, and printed, so it is not a failure to observe.
    /// * 1 — an ordinary error (unreadable run state, unknown task, ...).
    ///
    /// 3 is consistent with condukt's existing 0=auto / 2=escalate / 3=block
    /// convention (documented in `crates/condukt/README.md` line 57, where
    /// `state reconcile` exits 2 to escalate a duplicate completion): an
    /// unobservable task is not a question for a human to answer inline, it is a
    /// scan that must not be read as clean.
    ///
    /// The explicit `--task <id>` override performs no scan and therefore never
    /// exits 3; it refuses (exit 1) while the task's worker transcript is fresh
    /// or its liveness is undetermined, unless `--force <REASON>` ([`abandon_gate`]).
    Abandon {
        #[arg(long)]
        run: String,
        /// Abandon a specific task (set it back to pending).
        #[arg(long)]
        task: Option<String>,
        /// Abandon all stuck tasks (running + TTL exceeded) at once.
        #[arg(long)]
        all_stuck: bool,
        /// With `--task`: reset despite a live/undetermined worker transcript; non-empty reason, journaled.
        #[arg(long, requires = "task")]
        force: Option<String>,
    },
    /// Pause a run: no new workers will be dispatched until resumed.
    Pause {
        #[arg(long)]
        run: String,
    },
    /// Resume a paused run, allowing new workers to be dispatched again.
    Resume {
        #[arg(long)]
        run: String,
    },
    /// List all non-terminal tasks across open runs as JSON (for interactive cancel).
    ListTasks,
    /// Cancel a specific task, marking it as cancelled and clearing its worktree/branch.
    /// Works for pending/running/done tasks. Verified tasks cannot be cancelled.
    /// NOTE: cancelling a running task only updates state; an in-flight worker must be
    /// stopped manually (the binary cannot reach into a running Claude agent).
    Cancel {
        #[arg(long)]
        run: String,
        #[arg(long)]
        task: String,
    },
    /// Run the mechanical gate for a task's done_criteria and print JSON.
    /// Exits 0 if the criteria is met (or non-mechanical), exits 1 if it fails.
    /// The JSON `skip_verifier` field is true ONLY for purely mechanical criteria
    /// that pass; behavioral criteria always report `skip_verifier:false`.
    CheckCriteria {
        #[arg(long)]
        run: String,
        #[arg(long)]
        task: String,
    },
    /// Deterministically ask `tdd oracle` whether a fix/feature task's RED→GREEN
    /// proofs form a valid Fail→Pass reproduction oracle. Not fail-soft for an
    /// undetermined oracle: when `tdd` cannot be located, cannot be spawned (not
    /// installed, not executable, a gone worktree) or exits non-zero (including
    /// missing or unreadable proofs), it reports `required:true, fallback:false,
    /// valid_fp_oracle:false`, which `state set --status verified` refuses. Only
    /// tasks whose kind is not fix/feature report `required:false,
    /// fallback:true` (a fix/feature task without `reproduction_tests` still
    /// consults `tdd`); an exit-0 `tdd` with empty or non-JSON stdout also
    /// reports `fallback:true`, which the real `tdd` never produces. Always
    /// prints JSON and exits 0 — the refusal is enforced by `state set`.
    CheckOracle {
        #[arg(long)]
        run: String,
        #[arg(long)]
        task: String,
    },
    /// Report whether condukt is in autonomous mode. Resolves the shared switch
    /// (`harness_core::autonomy`): the env (`HARNESS_AUTONOMOUS`,
    /// `CONDUKT_AUTONOMOUS`) beats the switch file written by `autonomy-set`,
    /// which beats config.toml `autonomous`, which defaults to off.
    ///
    /// Prints `{"autonomous":<bool>}` and exits 0 when autonomous, 1 when not —
    /// so the /condukt skill can branch on the exit code to skip human gates
    /// (e.g. the Phase 3 agreement) only when autonomous. Those stdout bytes are
    /// a FROZEN contract (`crates/condukt/tests/autonomy_invariant.rs`), so the
    /// deciding layer is reported by `--explain` instead of being added to them.
    /// An unreadable switch file resolves to NOT autonomous and warns on stderr.
    AutonomyCheck {
        /// Also print `"source"`: which layer decided (`env`, `switch-file`,
        /// `config`, `default`, `undetermined-switch-file`). Same exit codes.
        #[arg(long)]
        explain: bool,
    },
    /// Turn the shared autonomy switch on or off for THIS repo, durably.
    ///
    /// Writes `<$HARNESS_AUTONOMY_DIR or ~/.harness/autonomy>/<project-key>.json`
    /// atomically. The key is the repo's MAIN worktree root, so a switch set here
    /// is visible from every linked worktree of the same repo (CLAUDE.md §8) and
    /// is read directly — no subprocess — by ctxrot and autoflow too.
    AutonomySet {
        /// `on` or `off`.
        #[arg(value_enum)]
        mode: AutonomySwitch,
    },
    /// Print `{"path":"<switch file>","source":"<deciding layer>"}` and exit 0.
    /// The path is where `autonomy-set` writes, whether or not it exists yet.
    AutonomyPath,
    /// Durably checkpoint a run: snapshot its run-state + each task's branch SHA
    /// and journal the event. Prints the new checkpoint seq. The reversibility
    /// safety net for autonomous proceeding (charter #7).
    Checkpoint {
        #[arg(long)]
        run: String,
        /// Optional human label (e.g. the phase name).
        #[arg(long)]
        label: Option<String>,
    },
    /// Roll a run back to a prior checkpoint: restore the snapshotted run-state,
    /// best-effort git-reset each worktree to its recorded SHA, and journal the
    /// rollback. Defaults to the latest checkpoint; --to picks a specific seq.
    Rollback {
        #[arg(long)]
        run: String,
        /// Checkpoint seq to restore (default: latest).
        #[arg(long)]
        to: Option<u64>,
    },
    /// Always reports per-task worktree mode: prints `{"single_worktree":false}`
    /// and exits 1. Single-worktree mode (and the small-task fast path) were
    /// RETIRED by user ruling 2026-10-03 (backlog 5e5cf0a9): every task runs in
    /// its own worktree and nothing runs in the main tree (CLAUDE.md §8). The
    /// subcommand is kept so older skills that still call it get a definite
    /// answer. If the retired `single_worktree` config key or
    /// `CONDUKT_SINGLE_WORKTREE` env var is set truthy, a stderr notice says it
    /// is retired and ignored, so the setting is never silently swallowed. The
    /// notice fires when EITHER source is truthy, independent of which value
    /// wins the merged Config (`config::retired_single_worktree_sources`).
    WorktreeModeCheck,
    /// Resolve the verifier model so it never equals the worker model (shared
    /// blind-spot guard). Prints the chosen model on stdout. A distinct
    /// --suggested is honoured; otherwise a distinct tier is picked.
    VerifierModel {
        /// The model the worker used / will use for this task.
        #[arg(long)]
        worker: String,
        /// The verifier_model from route.json, if any (may equal --worker).
        #[arg(long)]
        suggested: Option<String>,
    },
    /// Resolve the model for the k-th independent skeptic in an adversarial
    /// panel (never the worker's tier; round-robins remaining tiers by index).
    SkepticModel {
        /// The model the worker used / will use for this task.
        #[arg(long)]
        worker: String,
        /// Which skeptic in the panel (0-indexed) this call resolves for.
        #[arg(long)]
        index: usize,
    },
}

#[derive(Subcommand)]
enum PolicyAction {
    /// Decide how to handle one autonomy decision. Prints `auto`/`escalate`/
    /// `block` on stdout and exits with a contract: 0=auto, 2=escalate,
    /// 3=block, 1=invalid input (unparseable level). Each level is one of
    /// low|medium|high (case-insensitive).
    Decide {
        /// How much damage if this decision is wrong (low|medium|high).
        #[arg(long)]
        risk: String,
        /// How easily the decision can be undone (low|medium|high).
        #[arg(long)]
        reversible: String,
        /// How sure we are the decision is correct (low|medium|high).
        #[arg(long)]
        confidence: String,
        /// Optional task title. Supplying any of --title/--files/--class opts
        /// into the fugu-router *calibrated confidence* soft path: when
        /// fugu-router is on PATH and returns a usable score, that overrides
        /// --confidence. Absent these flags, the legacy path is byte-identical.
        #[arg(long)]
        title: Option<String>,
        /// Optional touched files (repeatable or comma-separated) for the
        /// calibrated-confidence path.
        #[arg(long)]
        files: Vec<String>,
        /// Optional task class for the calibrated-confidence path.
        #[arg(long)]
        class: Option<String>,
        /// Frame this as a merge-conflict / mid-flight-overlap resolution
        /// (design 625aa170 B): the verdict may only be `escalate` or `block`,
        /// NEVER `auto` — an automatic pick-a-side is last-writer-wins. Clamps an
        /// otherwise-`auto` verdict up to `escalate`.
        #[arg(long)]
        conflict: bool,
        /// Frame this as an UNTESTABLE decision (CLAUDE.md §2): the verdict may
        /// only be `escalate` or `block`, NEVER `auto` — a thing that cannot be
        /// meaningfully tested must ask the human (the surviving 質疑 channel),
        /// never self-answer. Clamps an otherwise-`auto` verdict up to
        /// `escalate`. Takes precedence over --conflict (both clamp identically).
        #[arg(long)]
        untestable: bool,
        /// Frame this as a **permission approval** — a YES/NO "may I proceed?"
        /// gate rather than a judgment the human must make. Standing user
        /// authorization (2026-08-07): while self-driving, permission is
        /// pre-granted, so an otherwise-`escalate` verdict clamps DOWN to
        /// `auto`. The `block` hard stop is NEVER relaxed, and the flag is
        /// INERT unless the run is autonomous (same predicate as
        /// `state autonomy-check`), so a non-autonomous run keeps every prompt.
        /// --untestable and --conflict both take precedence: a raising clamp
        /// always wins over this lowering one.
        #[arg(long)]
        approval: bool,
    },
    /// Non-interactively answer one question using the graded-autonomy policy.
    /// On an `auto` verdict, prints `{"answered":true,"policy":"auto","chosen":
    /// ...}` (the recommended option) and journals the choice, exit 0. On
    /// `escalate` (exit 2) or `block` (exit 3), prints `{"answered":false,...}`
    /// so the caller falls through to a real AskUserQuestion / refuses. Same
    /// exit contract as `decide` (1 = invalid input: bad level or a --recommend
    /// index with no matching --option). With `--resolve` in an autonomous run
    /// the exit contract is instead 0 auto / 3 deny / 4 reject / 5 cancel,
    /// never 2 (see --resolve); invalid levels still exit 1 (they are parsed
    /// before --resolve), but an absent/out-of-range --recommend is a cancel
    /// (exit 5), not invalid.
    Answer {
        /// How much damage if this decision is wrong (low|medium|high).
        #[arg(long)]
        risk: String,
        /// How easily the decision can be undone (low|medium|high).
        #[arg(long)]
        reversible: String,
        /// How sure we are the decision is correct (low|medium|high).
        #[arg(long)]
        confidence: String,
        /// The question being asked (recorded to the decision log on auto).
        #[arg(long)]
        question: String,
        /// One choice; repeat `--option` for each. On auto the recommended one
        /// is chosen.
        #[arg(long = "option")]
        options: Vec<String>,
        /// 0-based index of the recommended option (chosen on auto).
        #[arg(long, default_value_t = 0)]
        recommend: usize,
        /// Directory for the append-only decision log (default: the state dir).
        #[arg(long)]
        journal_dir: Option<PathBuf>,
        /// Optional task title. Supplying any of --title/--files/--class opts
        /// into the fugu-router *calibrated confidence* soft path (overrides
        /// --confidence when fugu-router is present and returns a usable score).
        /// Absent these flags, the legacy path is byte-identical.
        #[arg(long)]
        title: Option<String>,
        /// Optional touched files (repeatable or comma-separated) for the
        /// calibrated-confidence path.
        #[arg(long)]
        files: Vec<String>,
        /// Optional task class for the calibrated-confidence path.
        #[arg(long)]
        class: Option<String>,
        /// Frame this as a merge-conflict / mid-flight-overlap resolution
        /// (design 625aa170 B): never self-answers (`auto` is clamped to
        /// `escalate`); the human/AskUserQuestion always decides the side.
        #[arg(long)]
        conflict: bool,
        /// Frame this as an UNTESTABLE decision (CLAUDE.md §2): never
        /// self-answers (`auto` is clamped to `escalate`); the human /
        /// AskUserQuestion always decides, because a thing that cannot be
        /// meaningfully tested must ask the human — §2's surviving 質疑 channel.
        /// Takes precedence over --conflict (both clamp identically). Without
        /// --resolve (or when the run is not autonomous) it escalates; with
        /// --resolve in an autonomous run it is rejected instead (exit 4, see
        /// --resolve) — it still NEVER self-answers. Under --resolve a block
        /// verdict still wins first (deny, exit 3) before the reject.
        #[arg(long)]
        untestable: bool,
        /// Frame this as a **permission approval** — a YES/NO "may I proceed?"
        /// gate rather than a judgment the human must make. Standing user
        /// authorization (2026-08-07): while self-driving, permission is
        /// pre-granted, so an otherwise-`escalate` verdict self-answers with the
        /// recommended option (journaled like any other auto). The `block` hard
        /// stop is NEVER relaxed, and the flag is INERT unless the run is
        /// autonomous, so a non-autonomous run still prompts. --untestable and
        /// --conflict take precedence: a raising clamp always wins. Under
        /// --resolve (autonomous) --approval has no extra effect: everything
        /// not denied/rejected/cancelled self-answers anyway.
        #[arg(long)]
        approval: bool,
        /// The measurement behind this decision is missing (unmeasured). Only
        /// meaningful with --resolve in an autonomous run, where it yields
        /// `{"answered":false,"policy":"reject"}` (exit 4) unless the verdict is
        /// a destructive deny. Without --resolve (or non-autonomous) it is
        /// inert.
        #[arg(long)]
        unmeasured: bool,
        /// Resolve to a terminal outcome and NEVER escalate (exit 2), user
        /// ruling 2026-11-21 「破壊はdeny,未測定はreject,autoで自答はいいが解決
        /// できないときは別の問いかcancel, 基本はすべてAllow」. Only when the run
        /// is autonomous (same predicate as --approval); otherwise INERT (output
        /// and exit identical to without it). Precedence, first match wins:
        /// the base policy blocks (risk high + reversible low, or any other
        /// risk/reversible/confidence combination it blocks, e.g. medium/low/low
        /// or high/medium/low) -> `deny` exit 3;
        /// --untestable/--unmeasured -> `reject` exit 4; --conflict or no valid
        /// --recommend option -> `cancel` exit 5 (re-pose once as a different
        /// answerable question, else cancel the item); otherwise `auto` with the
        /// recommended option, exit 0. Every outcome is journaled with
        /// `"resolve":true`.
        #[arg(long)]
        resolve: bool,
    },
    /// Print the gate-decision audit trail (JSONL): every question whose
    /// verdict the policy resolved — `auto` (self-answered, `chosen` set),
    /// `escalate` and `block` (no answer, `chosen` null). The review surface for
    /// hands-off autonomy: an `auto` row says a gate was skipped with a recorded
    /// answer, an `escalate`/`block` row says a gate fired and where it went.
    ///
    /// This used to print `auto` alone, described as "every question the policy
    /// self-answered". That was a fail-open review surface: the gates that
    /// actually stopped something left no trace, so an empty log read as "no
    /// gate fired" when it in fact meant "nothing was auto-answered".
    /// specs/spec-loop.toml R4 requires the divert gate's record to be
    /// inspectable here, and that gate's default verdict is `escalate`.
    ///
    /// Invalid input is not journaled: no verdict was resolved, and it already
    /// fails loudly on stderr with exit 1. Prints nothing (exit 0) if the log is
    /// absent.
    Answers {
        /// Directory holding the decision log (default: the state dir).
        #[arg(long)]
        journal_dir: Option<PathBuf>,
    },
    #[command(flatten)]
    Askroute(askroute::Cmd),
}

#[derive(Subcommand)]
enum VerifyAction {
    /// Distill raw test/verifier output (stdin or --file) into a structured
    /// FailureDigest (failing tests, assertion diffs, output tail) as pretty
    /// JSON on stdout, exit 0. Deterministic Rust formatting so the /condukt
    /// skill can fold the *why* — not just pass/fail — into the retry reflux
    /// prompt; the fix DECISION stays with the LLM worker.
    Digest {
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Distill a target's *runtime* output into a structured RuntimeDigest
    /// (exit code, panic/exception lines, stderr/stdout tails) as pretty JSON on
    /// stdout, exit 0 — the phase-3 counterpart of `verify digest`. `--stdout`
    /// / `--stderr` read from files; when `--stderr` is omitted stderr is read
    /// from stdin (the primary input, mirroring `verify digest`). `--exit-code`
    /// is threaded through verbatim (absent → null). With `--reflux` it instead
    /// prints the verifier→worker reflux verdict (pass/fail + an embedded
    /// runtime_digest on a runtime failure). Fail-soft: empty input yields an
    /// empty digest and exits 0; the fix DECISION stays with the LLM worker.
    Runtime {
        /// File holding the target's stdout (empty stdout when omitted).
        #[arg(long)]
        stdout: Option<PathBuf>,
        /// File holding the target's stderr; when omitted, stderr is read from
        /// stdin (the primary input, symmetric to `verify digest`).
        #[arg(long)]
        stderr: Option<PathBuf>,
        /// The target's process exit code (null when omitted, e.g. signal kill).
        #[arg(long)]
        exit_code: Option<i32>,
        /// Print the reflux verdict (pass/fail + embedded runtime_digest on
        /// failure) instead of the bare RuntimeDigest.
        #[arg(long)]
        reflux: bool,
    },
    /// Launch a real target process inside the blastguard-validated envelope and
    /// reflux its runtime signals (stdout/stderr/exit code) through the same
    /// verdict path as `verify runtime --reflux`. The `--cmd` is validated with
    /// blastguard BEFORE spawning; a flagged/destructive command is refused
    /// fail-closed (never run). Absent/unstartable targets and timeouts fail
    /// soft — the turn is never broken. The pass/fail + runtime_digest verdict is
    /// printed as pretty JSON and the process ALWAYS exits 0 (fail-soft); the fix
    /// DECISION stays with the LLM worker.
    ///
    /// With `--health-url`, the target is treated as a *server*: instead of
    /// waiting for it to exit, we poll a raw HTTP/1.1 `GET <health-url>` until it
    /// returns 200 (pass) or `--startup-timeout` elapses (fail-soft), then tear
    /// the process down. Without `--health-url` the legacy exit-wait behavior is
    /// unchanged.
    Launch {
        /// The command to launch (run via `sh -c`). Required.
        #[arg(long)]
        cmd: String,
        /// Timeout in seconds before the launched process is killed (fail-soft).
        /// Only used for the exit-wait path (no `--health-url`).
        #[arg(long, default_value_t = 30)]
        timeout: u64,
        /// Health endpoint to probe (e.g. `http://127.0.0.1:8080/health`). When
        /// set, switches to the server path: poll until HTTP 200 or startup
        /// timeout, then tear the process down.
        #[arg(long)]
        health_url: Option<String>,
        /// Seconds to poll `--health-url` for a 200 before failing soft. Only
        /// used when `--health-url` is set.
        #[arg(long, default_value_t = 30)]
        startup_timeout: u64,
        /// Run `--cmd` inside an isolated Docker container (`docker run --rm
        /// --network=none -v <cwd>:<cwd> -w <cwd> <image> sh -c <cmd>`) instead
        /// of a bare `sh -c` on the host. Same blastguard gate applies BEFORE
        /// spawn; if Docker itself is unavailable (binary missing / daemon
        /// down), fails soft with `note: "docker_unavailable"` — the target is
        /// never run outside the container as a fallback.
        #[arg(long)]
        docker: bool,
        /// Docker image to run `--cmd` in when `--docker` is set.
        #[arg(long, default_value = "alpine:latest")]
        image: String,
        /// Purely-additive deterministic RUN-POLICY gate: instead of directly
        /// launching, consult `decide_run_policy(cheap_verify, divergence,
        /// change_risk)` and launch `--cmd` in a container ONLY on the
        /// `EscalateDocker` verdict (the other verdicts never touch docker).
        /// When unset (default) the existing `--docker`/`--health-url`/host
        /// launch behavior is byte-for-byte unchanged.
        #[arg(long)]
        run_policy: bool,
        /// Cheap-verify signal for `--run-policy` ("pass"|"fail"|else->unknown).
        #[arg(long, default_value = "unknown")]
        cheap_verify: Option<String>,
        /// Production-divergence signal for `--run-policy`
        /// ("low"|"medium"|"high", fail-softs to "high").
        #[arg(long, default_value = "high")]
        divergence: Option<String>,
        /// Change-risk signal for `--run-policy`
        /// ("low"|"medium"|"high", fail-softs to "high").
        #[arg(long, default_value = "high")]
        change_risk: Option<String>,
        /// When set with `--run-policy`, append the chosen run-policy verdict as
        /// a JSONL record to the run's run-policy decision log (same recording
        /// path as `run-policy decide --run`). Omitted = no record is written.
        #[arg(long)]
        run: Option<String>,
    },
    /// Deterministic baseline-exclusion verdict: read the baseline and current
    /// files (each a captured test-output blob OR a bare newline-list of failing
    /// test names), extract the failing-test-name sets via the same
    /// `distill_failure` path, and print the set-difference regressions
    /// (`current - baseline`) plus `passed` as pretty JSON on stdout. Pure and
    /// deterministic — no LLM. The verifier consults this as the authoritative
    /// regression decision instead of eyeballing the two lists.
    Regressions {
        /// File of the baseline (pre-change) failing tests — captured test
        /// output or a newline list of names.
        #[arg(long)]
        baseline: PathBuf,
        /// File of the current (post-change) failing tests — captured test
        /// output or a newline list of names.
        #[arg(long)]
        current: PathBuf,
    },
    /// Derive verifier confidence (`high|medium|low`) from observed facts rather
    /// than an LLM self-report, and print the bare token on stdout. Deterministic:
    /// a check/repro ran + exited 0 + no regressions -> high; no check ran ->
    /// low; anything in between -> medium. Flags are presence-style booleans.
    Confidence {
        /// A runnable check/repro existed and was actually executed.
        #[arg(long)]
        check_executed: bool,
        /// The executed check/repro exited 0 (only meaningful with
        /// `--check-executed`).
        #[arg(long)]
        exit_zero: bool,
        /// No regressions relative to baseline (see `verify regressions`).
        #[arg(long)]
        no_regressions: bool,
    },
    /// Run a task's declared deterministic `checks[]` as a machine oracle and
    /// print
    /// `{"verdict":"passed"|"failed"|"no_checks_declared","all_passed":bool,"results":[{"cmd","passed","exit"}...]}`
    /// as JSON on stdout. Reads a JSON file (`--file`) that is either a full
    /// Task or a bare `{"checks":[...]}` object; each check runs via `sh -c` and
    /// passes iff its exit matches `expect_exit` (default 0) and — when set —
    /// its combined output contains `expect_substring`. Pure/deterministic
    /// verdict; no LLM.
    ///
    /// A document that declares no checks — key absent, misspelled, or an empty
    /// array — reports `no_checks_declared` with `all_passed:false`, never a
    /// vacuous pass: nothing ran, so nothing was verified. Malformed JSON is a
    /// hard error for the same reason.
    Checks {
        /// JSON file: a full Task or a bare `{"checks":[...]}` object.
        #[arg(long)]
        file: PathBuf,
        /// Directory to run each check from (the task's cwd/worktree). Defaults
        /// to the current directory.
        #[arg(long)]
        cwd: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum SandboxAction {
    /// Run `--cmd` under worker sandboxing when enabled by config
    /// (`[worker] sandbox_enabled` / `CONDUKT_WORKER_SANDBOX`): the command runs
    /// inside `docker run --rm --network=none` with the configured image and
    /// optional resource limits (`--memory`/`--cpus`/`--pids-limit`), the CWD
    /// bind-mounted read-write at the same path (filesystem confined to the
    /// worktree). When sandboxing is OFF (the default) the command runs
    /// unchanged on the host through the same reflux verdict path — the
    /// container path is never started. Prints the runtime verdict JSON with a
    /// `sandboxed` marker and ALWAYS exits 0 (fail-soft; docker-absent yields
    /// `note: "docker_unavailable"`, never a host fallback of the container run).
    Run {
        /// The build/test command to run (via `sh -c`). Required.
        #[arg(long)]
        cmd: String,
        /// Timeout in seconds before the process is killed (fail-soft).
        #[arg(long, default_value_t = 300)]
        timeout: u64,
    },
}

#[derive(Subcommand)]
enum ReplanAction {
    /// Classify a failing task's reflux facts (JSON on stdin or --file:
    /// `{"reason":...,"failed_tests":...,"diff":...,"model_tier":...,
    /// "done_criteria":...,"task_summary":...}`, all fields optional/default
    /// empty) into `escalate_model` vs `replan`, and — ONLY when the
    /// resolution is `replan` — build a `ReplanHandoff` that explicitly
    /// instructs the interpreter to produce a NEW decomposition (different
    /// approach, different scope) rather than re-running the original
    /// decomposition. When the resolution is `escalate_model`, no handoff is
    /// built; only the classification is printed (the cascade's existing
    /// tier-escalation retry path handles that case, unchanged). Prints pretty
    /// JSON on stdout, exit 0. Deterministic Rust formatting so the /condukt
    /// skill's cascade can fold "what next?" into the reflux without an extra
    /// LLM turn; the re-decomposition itself stays the interpreter's job.
    Handoff {
        #[arg(long)]
        file: Option<PathBuf>,
        /// When set, append this decision as a JSONL record to the run's
        /// replan decision log (`<run>.replan-log.jsonl`) for later
        /// aggregation via `condukt replan stats --run <RID>`. Omitted =
        /// no record is written (backward-compatible: stdout output is
        /// unchanged either way).
        #[arg(long)]
        run: Option<String>,
    },
    /// Aggregate the replan decision log for a run into per-directive counts
    /// (`{replan, escalate_model, escalate_to_user}`) and print them as JSON.
    /// Reads records written by `replan handoff --run <RID>`; an empty/missing
    /// log yields all-zero counts (never errors).
    Stats {
        #[arg(long)]
        run: String,
    },
}

#[derive(Subcommand)]
enum RunPolicyAction {
    /// Decide the next verify→docker→ship pipeline stage from a cheap-verify
    /// result, production-divergence, and change-risk. Prints pretty JSON
    /// (`RunPolicyDecision`) on stdout, exit 0. Deterministic Rust decision
    /// so Phase 6 of the `/condukt` skill can fold "docker or not?" into the
    /// verify stage without an extra LLM turn; acting on the verdict (e.g.
    /// actually invoking `condukt verify launch --docker`) stays the skill's
    /// job.
    Decide {
        /// "pass" | "fail" | anything else (fail-softs to "unknown").
        #[arg(long)]
        cheap_verify: String,
        /// "low" | "medium" | "high" (fail-softs to "high", the safest value).
        #[arg(long)]
        divergence: String,
        /// "low" | "medium" | "high" (fail-softs to "high", the safest value).
        #[arg(long)]
        change_risk: String,
        /// When set, append this decision as a JSONL record to the run's
        /// run-policy decision log (`<run>.run-policy-log.jsonl`) for later
        /// aggregation via `condukt run-policy stats --run <RID>`. Omitted =
        /// no record is written (backward-compatible: stdout output is
        /// unchanged either way).
        #[arg(long)]
        run: Option<String>,
    },
    /// Aggregate the run-policy decision log for a run into per-verdict counts
    /// (`{verify_only, escalate_docker, escalate_ship, ask_human}`) and print
    /// them as JSON. Reads records written by `run-policy decide --run <RID>`;
    /// an empty/missing log yields all-zero counts (never errors).
    Stats {
        #[arg(long)]
        run: String,
    },
}

#[derive(Subcommand)]
enum CircuitAction {
    /// Gather the streak/budget/stall/compaction signals for a run (an
    /// uncountable streak or unmeasurable idle trips; budget is opt-in), run the
    /// deterministic `decide_circuit` core, print the verdict + gathered signals
    /// as JSON on stdout, append the same record to the run's append-only
    /// circuit-verdict journal (fail-soft), and EXIT 1 when the breaker trips /
    /// EXIT 0 to continue — so a loop can do
    /// `if ! condukt circuit check --run RID; then stop; fi`.
    Check {
        /// The run id whose signals to gather.
        #[arg(long)]
        run: String,
        /// Consecutive-failure cap (matches the retired "3 consecutive failures"
        /// rule). 0 disables the streak axis.
        #[arg(long, default_value_t = 3)]
        streak_cap: u32,
        /// Idle time-to-live in seconds before the stall axis trips (30 min,
        /// aligning with the stuck-task TTL). 0 disables the stall axis.
        #[arg(long, default_value_t = 1800)]
        idle_ttl_secs: i64,
        /// Optional daily-USD cap for the budget axis. When set (and > 0), the
        /// gate reads budgetguard's on-disk day-usage ledger and trips if today's
        /// spend is at/over this cap. Omitted → the budget axis is disabled
        /// (fail-soft non-trip).
        #[arg(long)]
        budget_cap_usd: Option<f64>,
        /// The session id that owns this run. Consulted ONLY when the run has
        /// no run state, the claim registry cleanly holds no stateless claim
        /// for it, and `--run` is exactly `flow-<SESSION>`: idle is then
        /// measured from that session's transcript mtime (unmeasurable →
        /// `idle_unmeasured` trip). Otherwise ignored. `/flow` passes
        /// `--session "$CLAUDE_CODE_SESSION_ID"`.
        #[arg(long)]
        session: Option<String>,
        /// Compaction cap: once the transcript the idle axis resolved (the
        /// `--session` one, or a live stateless claim's) holds this many
        /// top-level `compact_boundary` system lines, the breaker trips
        /// `session_compacted` so the caller hands off to a FRESH session.
        /// 0 is clamped to 1 (it never disables the axis); ONLY
        /// `--no-compaction-axis` disables it.
        #[arg(long, default_value_t = circuit::DEFAULT_MAX_COMPACTIONS)]
        max_compactions: u32,
        /// Disable the compaction axis (user ruling 2026-11-21: for /flow the
        /// only stop reason is the circuit breaker, so compaction must not stop
        /// the loop). Nothing is counted, `session_compacted` never trips, and an
        /// uncountable transcript does not trip on its own; `--max-compactions`
        /// is then ignored. Every other axis (failure_streak, streak_unmeasured,
        /// stall, idle_unmeasured, budget) is unchanged. stdout reports
        /// `"compaction_axis":"disabled"` (`"enabled"` without the flag).
        #[arg(long)]
        no_compaction_axis: bool,
    },
}

#[derive(Subcommand)]
enum GateAction {
    /// Decide whether a gated task auto-executes or escalates. Loads the run's
    /// decomposition, classifies the task's action text (graded risk +
    /// reversibility), derives whether the run policy is auto (autonomous mode,
    /// the SAME predicate `state autonomy-check` uses) — all FAIL-SOFT — runs the
    /// deterministic `decide_gate_exec` core, prints the verdict + gathered
    /// signals as JSON, and journals the decision (fail-soft). On auto-exec it
    /// checkpoints the run FIRST (so the action is recoverable) then exits 0; on
    /// escalate it exits 1 so a caller can do
    /// `if ! condukt gate check --run RID --task T; then escalate; fi`.
    Check {
        /// The run id whose decomposition holds the task.
        #[arg(long)]
        run: String,
        /// The gated task id to decide.
        #[arg(long)]
        task: String,
    },
    /// Close condukt-gate review findings (`gate-exec:<run>:<task>`) by
    /// OBSERVING the run state (never by commit message): a terminal task
    /// (done|verified|cancelled|discarded) closes with the non-human verdict
    /// `resolved`; pending/running/failed stay open; unreadable state or a
    /// missing task is undetermined (open); an absent run state closes only
    /// after its absence has been observed for 30 days. Exit 0, or 3 when any
    /// finding is undetermined (`NOT closed <id>: <why>` on stderr).
    ReconcileFindings {
        /// Print `{"resolved":[..],"undetermined":[{"finding_id","why"}]}`.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum PrAction {
    /// Prepare (dry-run) or, with --execute, open a PR via `gh pr create`.
    ///
    /// Without --execute this prints a Prepared JSON showing the exact argv that
    /// WOULD run and exits 0 — the GATED dry-run. The /condukt skill passes
    /// --execute ONLY after the human GATED approval, so unattended/autonomous
    /// runs never open a PR on their own. When gh is absent or unauthenticated
    /// the outcome degrades to DegradedLocalOnly and still exits 0 (fail-soft).
    Create {
        #[arg(long)]
        title: String,
        /// PR body text. Mutually complementary with --body-file; if both are
        /// given, --body wins. Defaults to empty.
        #[arg(long)]
        body: Option<String>,
        /// Read the PR body from a file (used when --body is absent).
        #[arg(long)]
        body_file: Option<PathBuf>,
        /// Source branch. Defaults to the current branch when omitted.
        #[arg(long)]
        head: Option<String>,
        /// Target branch. Defaults to the configured default branch.
        #[arg(long)]
        base: Option<String>,
        /// GATED gate: actually run `gh pr create`. Only supplied after the
        /// human GATED approval. Without it, the command is a dry-run.
        #[arg(long)]
        execute: bool,
    },
}

fn main() {
    let cli = Cli::parse();
    match cli.command {
        // Non-verdict hooks use run_hook (swallow panics, exit 0); Editgate is fail-closed.
        Command::Restore => run_hook(|| {
            if Config::disabled() {
                return;
            }
            // Silence here means "nothing to resume", so an unreadable payload
            // (its `cwd` names the project to check) is said out loud rather
            // than guessing the project from the process cwd.
            let raw = match try_read_stdin() {
                Ok(raw) => raw,
                Err(e) => {
                    println!(
                        "[condukt] Could not read the SessionStart hook payload from stdin \
                         ({e}), so open runs and orphan worktrees cannot be listed"
                    );
                    return;
                }
            };
            let input = model::HookInput::parse(&raw);
            hooks::restore::run(input.cwd.as_deref().unwrap_or(""));
        }),
        Command::Statusline => run_hook(|| {
            if Config::disabled() {
                return;
            }
            // An empty status line reads as "no active run", so an unreadable
            // payload renders an explicit `unknown`, never silence.
            let raw = match try_read_stdin() {
                Ok(raw) => raw,
                Err(e) => {
                    println!("condukt run state unknown (stdin read failed: {e})");
                    return;
                }
            };
            let input = model::HookInput::parse(&raw);
            hooks::statusline::run(input.cwd.as_deref().unwrap_or(""));
        }),
        Command::Editgate => {
            harness_core::hook::run_posttooluse_guarded("condukt-editgate", || {
                if Config::disabled() {
                    return;
                }
                run_editgate();
            })
        }
        Command::Testscope => harness_core::hook::run_pretooluse_guarded(
            "condukt-testscope",
            testscope_hook::run_testscope,
        ),
        Command::TestscopeConfirm => testscope_hook::run_testscope_confirm_guarded(),
        Command::SessionHeartbeat => {
            let heartbeat = try_read_stdin()
                .context(
                    "session heartbeat: reading the hook payload from stdin failed, so the \
                     session is unidentifiable",
                )
                .and_then(|raw| wt_reap::run_session_heartbeat_hook(&raw));
            let code = match heartbeat {
                Ok(_) => 0,
                Err(e) => {
                    eprintln!("condukt session-heartbeat: {e:#}");
                    1
                }
            };
            std::process::exit(code);
        }
        Command::SubagentStop => run_hook(|| {
            if Config::disabled() {
                return;
            }
            run_subagent_stop();
        }),
        other => {
            if let Err(e) = run_user(other) {
                eprintln!("condukt: {e:#}");
                std::process::exit(1);
            }
        }
    }
}

fn run_hook<F: FnOnce() + std::panic::UnwindSafe>(f: F) -> ! {
    let _ = std::panic::catch_unwind(f);
    std::process::exit(0);
}

/// The text the operator sees when the edit gate blocks: the verdict's `reason`
/// (WHY it rejected — compile errors, toolchain unresolvable, cargo
/// unspawnable), then `cargo check`'s diagnostics on the following lines when
/// there are any. It used to be the diagnostics alone, falling back to "edit
/// left the crate not compiling (see cargo check)" — so a `cargo` missing from
/// PATH was reported to the operator as a compile failure (backlog f7a0cadc).
/// A verdict without a readable `reason` is a producer malfunction and says so;
/// it does not claim anything about whether the crate compiles.
fn editgate_block_reason(verdict: &serde_json::Value) -> String {
    let reason = verdict
        .get("reason")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(
            "condukt editgate rejected this edit, but its verdict carried no reason; \
             whether the edit compiles was not established",
        );
    match verdict
        .get("diagnostics")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        Some(diag) => format!("{reason}\n{diag}"),
        None => reason.to_string(),
    }
}

/// PostToolUse edit-time compile gate. Reads a PostToolUse payload from stdin,
/// and — for an Edit/Write/MultiEdit to a Rust file inside a live condukt
/// worktree whose verdict `state::enforce_edit_gate` rejects (a failed
/// `cargo check`, or one that could not run: cargo unspawnable, toolchain
/// unresolvable) — prints one line of JSON
/// `{"decision":"block","reason":<verdict reason, then diagnostics>}` (see
/// [`editgate_block_reason`]) so the worker fixes it in the same turn. It also
/// blocks, with a stated reason, when the current directory cannot be
/// determined (e.g. deleted), or when the project's run state cannot be
/// located, including when condukt's configuration cannot be loaded
/// (config.toml unreadable or unparseable), and when stdin cannot be read (an
/// I/O error, which is not the same as an empty payload). Out-of-scope paths
/// (non-edit tool, no file, non-Rust file, out-of-worktree edit), a clean
/// build, and empty/invalid stdin that was read successfully print nothing.
/// Called under `harness_core::hook::run_posttooluse_guarded`: the printed block line, not exit
/// status, is the verdict; a panic here prints a block naming the crash, never a silent exit 0.
fn run_editgate() {
    // A stdin READ ERROR is not "no payload": which file was edited (and so
    // whether it is in scope) is unknown, so block, stated (user ruling
    // 2026-11-03, backlog 8004d80f). Empty/invalid stdin that was read fine
    // stays silent.
    let raw = match try_read_stdin() {
        Ok(raw) => raw,
        Err(e) => {
            let out = serde_json::json!({
                "decision": "block",
                "reason": format!(
                    "condukt editgate could not read the PostToolUse payload from stdin, so \
                     which file this edit touched and whether it still compiles is unknown: {e}"
                ),
            });
            if let Ok(line) = serde_json::to_string(&out) {
                testscope_hook::print_block_line(&line);
            }
            return;
        }
    };
    // Parse the PostToolUse payload; empty/invalid stdin → stay silent.
    let input = match harness_core::hook::HookInput::parse(&raw) {
        Some(i) => i,
        None => return,
    };
    editgate::test_panic_hook();

    // Only file-mutating edit tools are in scope. `HookInput::target()` also
    // yields a path for Read/NotebookEdit, so gate on the tool name explicitly.
    if !matches!(input.tool_name.as_str(), "Edit" | "Write" | "MultiEdit") {
        return;
    }
    let file_path = match input.target() {
        Some(p) => PathBuf::from(p),
        None => return,
    };

    // An undeterminable config (config.toml unreadable/unparseable) means the
    // run-state store this edit must be checked against is unknown (its
    // `state_dir` may be configured): that blocks, stated, it is not "out of
    // scope".
    let cfg = match Config::load() {
        Ok(c) => c,
        Err(e) => {
            let out = serde_json::json!({
                "decision": "block",
                "reason": format!(
                    "condukt editgate could not load its configuration, so whether this \
                     edit is inside a live condukt worktree is unknown: {e}"
                ),
            });
            if let Ok(line) = serde_json::to_string(&out) {
                testscope_hook::print_block_line(&line);
            }
            return;
        }
    };
    let cwd = match std::env::current_dir() {
        Ok(c) => c,
        Err(e) => {
            // Undeterminable cwd (e.g. deleted): where the edit lands relative to
            // live condukt worktrees is unknown, so block (stated), never allow.
            let out = serde_json::json!({
                "decision": "block",
                "reason": format!(
                    "condukt editgate could not determine the current directory, so \
                     whether this edit is inside a live condukt worktree is unknown: {e}"
                ),
            });
            if let Ok(line) = serde_json::to_string(&out) {
                testscope_hook::print_block_line(&line);
            }
            return;
        }
    };

    // Resolve the project's run-state directories the same way every run-state
    // reader does (the canonical main-worktree-root dir, then this checkout's
    // legacy per-checkout dir — see `state::project_state_dirs`), then ask which
    // live worktree — if any — this edited path falls under. If the main
    // worktree root cannot be determined, whether this edit is inside a live
    // condukt worktree is unknown: that blocks (stated), it is not "out of scope".
    let dirs = match state::project_state_dirs(&cfg, &cwd) {
        Ok(d) => d,
        Err(e) => {
            let out = serde_json::json!({
                "decision": "block",
                "reason": format!(
                    "condukt editgate could not locate this project's run state, so \
                     whether this edit is inside a live condukt worktree is unknown: {e:#}"
                ),
            });
            if let Ok(line) = serde_json::to_string(&out) {
                testscope_hook::print_block_line(&line);
            }
            return;
        }
    };
    let wt = dirs
        .iter()
        .find_map(|dir| state::active_worktree_for_path(&file_path, dir));

    // BLOCK enforcement: only a real (non-fallback) broken verdict rejects.
    let verdict = editgate::check_edit(&file_path, wt.as_deref(), true);
    if let state::EditGateDecision::Reject = state::enforce_edit_gate(&verdict) {
        let out =
            serde_json::json!({ "decision": "block", "reason": editgate_block_reason(&verdict) });
        if let Ok(line) = serde_json::to_string(&out) {
            testscope_hook::print_block_line(&line);
        }
    }
}

/// SubagentStop hook. Reads the payload from stdin and, when it is attributable
/// to a running task of this project, advances that task's durable `updated_at`
/// to now — the timestamp the TTL/idle judgements (`state probe`, `circuit
/// check`, the claim reap gate) already read. Every unattributable shape leaves
/// the stored timestamp untouched; the outcome (written or not, and why) is
/// always printed on stderr, never on stdout — this hook returns no verdict.
/// Called under [`run_hook`], so it exits 0 and a panic is swallowed. That
/// exit-0 contract governs the process status ONLY: it is never a reason to
/// write a timestamp that could not be justified (a fabricated heartbeat makes
/// a dead child look alive downstream).
fn run_subagent_stop() {
    // The configured `state_dir` is unknown when config.toml cannot be read or
    // parsed; writing to the default store would advance a timestamp nobody
    // reads (or the wrong project's), so nothing is written and that is said.
    let cfg = match Config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "condukt subagent-stop: no progress timestamp written: configuration \
                 undetermined ({e}), so the project's run state could not be located"
            );
            return;
        }
    };
    let cwd = match std::env::current_dir() {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "condukt subagent-stop: no progress timestamp written: cwd unreadable \
                 ({e}), so the project's run state could not be located"
            );
            return;
        }
    };
    // A stdin read error is not an empty payload: say so, rather than letting
    // `subagent_stop::run` report the empty string as "stdin was empty".
    let raw = match try_read_stdin() {
        Ok(raw) => raw,
        Err(e) => {
            eprintln!(
                "condukt subagent-stop: no progress timestamp written: reading the hook \
                 payload from stdin failed ({e}), so the run and task are unidentifiable"
            );
            return;
        }
    };
    let outcome = subagent_stop::run(&cfg, &cwd, &raw, state::now_secs());
    eprintln!("condukt subagent-stop: {}", outcome.describe());
}

/// A user command refused because `Config::load` could not determine the
/// configuration (config.toml exists but is unreadable or unparseable, or a
/// numeric env override such as `CONDUKT_MAX_PARALLEL` is set but unparseable). Every
/// user command reads some configured value (`shared_globs`, `state_dir`,
/// `worktree_base`, `autonomous`, the test/loop commands, ...), and running it
/// on the built-in defaults would silently drop what the user configured — a
/// task their `shared_globs` serializes would be scheduled in parallel, run
/// state would be read from the wrong store, autonomy would read as off.
///
/// `condukt loop` keeps its JSON verdict shape (stop, null `failure_count`,
/// exit 1) so a driving script sees a refused iteration, not a crash; the
/// `stop_reason` names the cap as undetermined when the cap would have come
/// from the file. Every other command fails with the error (exit 1) — for
/// `policy decide/answer` that is the "anything else → ask a human" branch of
/// the shim's exit contract, never `auto`.
fn refuse_undetermined_config(cmd: &Command, err: &str) -> Result<()> {
    if let Command::Loop {
        module,
        iteration,
        max_iters,
        ..
    } = cmd
    {
        let stop_reason = match max_iters {
            None => format!("max iters undetermined: {err}"),
            Some(_) => format!("config undetermined: {err}"),
        };
        let out = serde_json::json!({
            "iteration": iteration,
            "module": module,
            "failure_count": serde_json::Value::Null,
            "success": false,
            "stop": true,
            "stop_reason": stop_reason,
            "output": "",
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        std::process::exit(1);
    }
    let cfg_path = config::base_dir().join("config.toml");
    // `circuit check` keeps its documented stdout contract even here (backlog
    // 6d43d9c5): a trip verdict JSON, exit 1. Nothing was measured without the
    // config — the idle axis included — so the reason is `idle_unmeasured`,
    // and the streak/budget signals are `null` (unmeasured), never 0/false.
    if let Command::Circuit {
        action:
            CircuitAction::Check {
                streak_cap,
                idle_ttl_secs,
                max_compactions,
                no_compaction_axis,
                ..
            },
    } = cmd
    {
        let why = if cfg_path.starts_with(harness_core::config::UNDETERMINED_HOME) {
            format!(
                "HOME unset: the condukt config and the session transcript cannot be \
                 located ({err})"
            )
        } else {
            format!("config undetermined: {err} ({})", cfg_path.display())
        };
        let out = serde_json::json!({
            "verdict": "trip",
            "reason": "idle_unmeasured",
            "streak": serde_json::Value::Null,
            "streak_cap": streak_cap,
            "budget_over_cap": serde_json::Value::Null,
            "idle_secs": serde_json::Value::Null,
            "idle_unknown_reason": why,
            "idle_ttl_secs": idle_ttl_secs,
            "compactions": serde_json::Value::Null,
            "max_compactions": (*max_compactions).max(1),
            "compaction_axis": if *no_compaction_axis { "disabled" } else { "enabled" },
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        eprintln!("condukt circuit check: {why}; tripping");
        std::process::exit(1);
    }
    bail!(
        "{err} (config file: {}): refusing to run on built-in defaults, which would \
         silently drop the configured settings; fix or remove the setting named above",
        cfg_path.display()
    )
}

fn run_user(cmd: Command) -> Result<()> {
    let cfg = match Config::load() {
        Ok(c) => c,
        Err(e) => return refuse_undetermined_config(&cmd, &e),
    };
    let cwd = std::env::current_dir().context("getting cwd")?;
    match cmd {
        Command::Schedule { file } => {
            let dec = read_decomposition(file)?;
            let errs = schedule::validate(&dec);
            if !errs.is_empty() {
                bail!("invalid decomposition:\n  - {}", errs.join("\n  - "));
            }
            let sched = schedule::schedule(&dec, &cfg.shared_globs);
            println!("{}", serde_json::to_string_pretty(&sched)?);
        }
        Command::Validate { file } => {
            let dec = read_decomposition(file)?;
            let errs = schedule::validate(&dec);
            if errs.is_empty() {
                eprintln!("ok: {} task(s)", dec.tasks.len());
            } else {
                bail!("invalid:\n  - {}", errs.join("\n  - "));
            }
        }
        Command::Worktree { action } => run_worktree(&cfg, &cwd, action)?,
        Command::State { action } => run_state(&cfg, &cwd, *action)?,
        Command::Verify { action } => match action {
            VerifyAction::Digest { file } => {
                let raw = match file {
                    Some(p) => std::fs::read_to_string(&p)
                        .with_context(|| format!("reading {}", p.display()))?,
                    None => read_stdin_input()?,
                };
                let digest = verify::distill_failure(&raw);
                println!("{}", serde_json::to_string_pretty(&digest)?);
            }
            VerifyAction::Runtime {
                stdout,
                stderr,
                exit_code,
                reflux,
            } => {
                // stdout: read the file when given, else empty. stderr: read the
                // file when given, else read stdin (the primary input, so empty
                // stdin fails soft to an empty digest and exit 0; a stdin READ
                // error is not empty stdin and fails the command, exit 1).
                let stdout_raw = match stdout {
                    Some(p) => std::fs::read_to_string(&p)
                        .with_context(|| format!("reading {}", p.display()))?,
                    None => String::new(),
                };
                let stderr_raw = match stderr {
                    Some(p) => std::fs::read_to_string(&p)
                        .with_context(|| format!("reading {}", p.display()))?,
                    None => read_stdin_input()?,
                };
                if reflux {
                    let verdict =
                        verify::runtime_reflux_verdict(&stdout_raw, &stderr_raw, exit_code);
                    println!("{}", serde_json::to_string_pretty(&verdict)?);
                } else {
                    let digest = verify::distill_runtime(&stdout_raw, &stderr_raw, exit_code);
                    println!("{}", serde_json::to_string_pretty(&digest)?);
                }
            }
            VerifyAction::Launch {
                cmd,
                timeout,
                health_url,
                startup_timeout,
                docker,
                image,
                run_policy,
                cheap_verify,
                divergence,
                change_risk,
                run,
            } => {
                // Fail-soft by contract: all launch paths never panic and always
                // return a verdict, so we always print it and exit 0.
                let verdict = if run_policy {
                    // Purely-additive deterministic RUN-POLICY gate. Takes
                    // precedence only when --run-policy is set; consult
                    // decide_run_policy and launch the container ONLY on the
                    // EscalateDocker verdict (the launcher is injected so the
                    // gate itself does no I/O; docker-absent still fails soft).
                    let cv = cheap_verify.unwrap_or_else(|| "unknown".to_string());
                    let dv = divergence.unwrap_or_else(|| "high".to_string());
                    let cr = change_risk.unwrap_or_else(|| "high".to_string());
                    let workdir = std::env::current_dir()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|_| ".".to_string());
                    let gate = verify::run_policy_gate(&cv, &dv, &cr, || {
                        verify::launch_in_container(
                            &cmd,
                            timeout,
                            &image,
                            &workdir,
                            &verify::SandboxLimits::default(),
                        )
                    });
                    // Observability: when --run is given, record the chosen
                    // run-policy verdict to the JSONL log, reusing the exact
                    // recording path as `run-policy decide --run`. Fail-soft: a
                    // logging failure must never break the stdout verdict.
                    if let Some(rid) = &run {
                        let decision = run_policy::decide_run_policy(&cv, &dv, &cr);
                        let verdict_str = match decision.verdict {
                            run_policy::RunPolicyVerdict::VerifyOnly => "verify_only",
                            run_policy::RunPolicyVerdict::EscalateDocker => "escalate_docker",
                            run_policy::RunPolicyVerdict::EscalateShip => "escalate_ship",
                            run_policy::RunPolicyVerdict::AskHuman => "ask_human",
                        };
                        let record = state::RunPolicyLogRecord {
                            verdict: verdict_str.to_string(),
                            reason: decision.reason.clone(),
                            cheap_verify: decision.cheap_verify.clone(),
                            divergence: decision.divergence.clone(),
                            change_risk: decision.change_risk.clone(),
                            recorded_at: state::now_secs(),
                        };
                        if let Err(e) = state::record_run_policy_decision(&cfg, &cwd, rid, &record)
                        {
                            eprintln!(
                                "condukt: warning: failed to record run-policy decision: {e}"
                            );
                        }
                    }
                    gate
                } else if docker {
                    let workdir = std::env::current_dir()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|_| ".".to_string());
                    // `verify launch --docker` keeps the network-only argv
                    // (no resource/fs hardening) — worker sandboxing wires its
                    // own limits via `condukt sandbox run`.
                    verify::launch_in_container(
                        &cmd,
                        timeout,
                        &image,
                        &workdir,
                        &verify::SandboxLimits::default(),
                    )
                } else {
                    // With a health URL we probe a server for a 200; otherwise we
                    // keep the legacy exit-wait behavior.
                    match health_url {
                        Some(url) => verify::launch_server_and_probe(&cmd, &url, startup_timeout),
                        None => verify::launch_and_reflux(&cmd, timeout),
                    }
                };
                println!("{}", serde_json::to_string_pretty(&verdict)?);
            }
            VerifyAction::Regressions { baseline, current } => {
                let baseline_raw = std::fs::read_to_string(&baseline)
                    .with_context(|| format!("reading {}", baseline.display()))?;
                let current_raw = std::fs::read_to_string(&current)
                    .with_context(|| format!("reading {}", current.display()))?;
                let baseline_set = verify::failing_name_set(&baseline_raw);
                let current_set = verify::failing_name_set(&current_raw);
                let regs = verify::regressions(&current_set, &baseline_set);
                let passed = verify::regressions_passed(&current_set, &baseline_set);
                let out = serde_json::json!({ "regressions": regs, "passed": passed });
                println!("{}", serde_json::to_string_pretty(&out)?);
            }
            VerifyAction::Confidence {
                check_executed,
                exit_zero,
                no_regressions,
            } => {
                let facts = verify::VerifyFacts {
                    check_executed,
                    check_exit_zero: exit_zero,
                    no_regressions,
                };
                println!("{}", verify::derive_confidence(&facts).as_str());
            }
            VerifyAction::Checks { file, cwd } => {
                // Accept either a full Task or a bare `{"checks":[...]}` object:
                // unknown sibling fields are ignored. Parsing lives in
                // `verify::checks_report_from_json` so the CLI path is the
                // tested path — an absent/misspelled `checks` key must reach
                // `no_checks_declared`, not a vacuous pass.
                let raw = std::fs::read_to_string(&file)
                    .with_context(|| format!("reading {}", file.display()))?;
                let report = verify::checks_report_from_json(&raw, cwd.as_deref())?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
        },
        Command::Replan { action } => match action {
            ReplanAction::Handoff { file, run } => {
                let raw = match file {
                    Some(p) => std::fs::read_to_string(&p)
                        .with_context(|| format!("reading {}", p.display()))?,
                    None => read_stdin_input()?,
                };
                let input: ReplanHandoffInput = if raw.trim().is_empty() {
                    ReplanHandoffInput::default()
                } else {
                    serde_json::from_str(&raw).context("parsing replan handoff JSON")?
                };
                let directive = replan::decide_replan(
                    &input.reason,
                    &input.failed_tests,
                    &input.diff,
                    &input.model_tier,
                    &input.done_criteria,
                    &input.task_summary,
                    input.replan_count,
                    input.scope_mismatch,
                );
                // Structured observability record — a side effect on top of the
                // (unchanged) stdout directive JSON below. Only written when the
                // caller opts in via `--run` (backward-compatible: omitted =
                // no record, matching the pre-existing stateless behavior).
                if let Some(rid) = &run {
                    let directive_str = match directive.directive {
                        replan::Directive::EscalateModel => "escalate_model",
                        replan::Directive::Replan => "replan",
                        replan::Directive::EscalateToUser => "escalate_to_user",
                    };
                    let record = state::ReplanLogRecord {
                        directive: directive_str.to_string(),
                        reason: directive.classification.reason.clone(),
                        reached_tier: canonical_tier_for_log(&input.model_tier),
                        replan_count: directive.replan_count,
                        recorded_at: state::now_secs(),
                    };
                    // Fail-soft: a logging failure must never break the reflux
                    // cascade's stdout contract.
                    if let Err(e) = state::record_replan_decision(&cfg, &cwd, rid, &record) {
                        eprintln!("condukt: warning: failed to record replan decision: {e}");
                    }
                }
                println!("{}", serde_json::to_string_pretty(&directive)?);
            }
            ReplanAction::Stats { run } => {
                let records = state::load_replan_records(&cfg, &cwd, &run)?;
                let stats = state::aggregate_replan_stats(&records);
                println!("{}", serde_json::to_string_pretty(&stats)?);
            }
        },
        Command::Sandbox { action } => match action {
            SandboxAction::Run { cmd, timeout } => {
                let workdir = std::env::current_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| ".".to_string());
                // never-break-a-turn: both branches return a verdict JSON and
                // exit 0. When sandboxing is enabled we route through the docker
                // exec backend with the configured image + resource limits;
                // otherwise the command runs unchanged on the host (the
                // container path is never started when disabled).
                let mut verdict = if cfg.worker_sandbox_enabled {
                    let limits = verify::SandboxLimits {
                        memory: cfg.worker_sandbox_memory.clone(),
                        cpus: cfg.worker_sandbox_cpus.clone(),
                        pids_limit: cfg.worker_sandbox_pids_limit,
                        read_only: false,
                    };
                    let image = cfg
                        .worker_sandbox_image
                        .clone()
                        .unwrap_or_else(|| "alpine:latest".to_string());
                    verify::launch_in_container(&cmd, timeout, &image, &workdir, &limits)
                } else {
                    verify::launch_and_reflux(&cmd, timeout)
                };
                // Observability: record which path was taken on the verdict.
                if let serde_json::Value::Object(ref mut m) = verdict {
                    m.insert(
                        "sandboxed".to_string(),
                        serde_json::Value::Bool(cfg.worker_sandbox_enabled),
                    );
                }
                println!("{}", serde_json::to_string_pretty(&verdict)?);
            }
        },
        Command::RunPolicy { action } => match action {
            RunPolicyAction::Decide {
                cheap_verify,
                divergence,
                change_risk,
                run,
            } => {
                let decision =
                    run_policy::decide_run_policy(&cheap_verify, &divergence, &change_risk);
                // Structured observability record — a side effect on top of the
                // (unchanged) stdout decision JSON below. Only written when the
                // caller opts in via `--run` (backward-compatible: omitted =
                // no record, matching the pre-existing stateless behavior).
                if let Some(rid) = &run {
                    let verdict_str = match decision.verdict {
                        run_policy::RunPolicyVerdict::VerifyOnly => "verify_only",
                        run_policy::RunPolicyVerdict::EscalateDocker => "escalate_docker",
                        run_policy::RunPolicyVerdict::EscalateShip => "escalate_ship",
                        run_policy::RunPolicyVerdict::AskHuman => "ask_human",
                    };
                    let record = state::RunPolicyLogRecord {
                        verdict: verdict_str.to_string(),
                        reason: decision.reason.clone(),
                        cheap_verify: decision.cheap_verify.clone(),
                        divergence: decision.divergence.clone(),
                        change_risk: decision.change_risk.clone(),
                        recorded_at: state::now_secs(),
                    };
                    // Fail-soft: a logging failure must never break the
                    // run-policy decision's stdout contract.
                    if let Err(e) = state::record_run_policy_decision(&cfg, &cwd, rid, &record) {
                        eprintln!("condukt: warning: failed to record run-policy decision: {e}");
                    }
                }
                println!("{}", serde_json::to_string_pretty(&decision)?);
            }
            RunPolicyAction::Stats { run } => {
                let records = state::load_run_policy_records(&cfg, &cwd, &run)?;
                let stats = state::aggregate_run_policy_stats(&records);
                println!("{}", serde_json::to_string_pretty(&stats)?);
            }
        },
        Command::Circuit { action } => match action {
            CircuitAction::Check {
                run,
                streak_cap,
                idle_ttl_secs,
                budget_cap_usd,
                session,
                max_compactions,
                no_compaction_axis,
            } => {
                // The handler prints the verdict JSON + journals fail-soft and
                // returns the exit code (0 = continue, 1 = trip). Exit directly
                // so the loops can branch on the process status.
                let code = circuit::run_circuit_check(
                    &cfg,
                    &cwd,
                    &run,
                    streak_cap,
                    idle_ttl_secs,
                    budget_cap_usd,
                    circuit::TranscriptAxes {
                        session: session.as_deref(),
                        max_compactions,
                        compaction_axis: !no_compaction_axis,
                    },
                );
                std::process::exit(code);
            }
        },
        Command::Gate { action } => match action {
            GateAction::Check { run, task } => {
                // The handler prints the verdict JSON, checkpoints + journals
                // (fail-soft) and returns the exit code (0 = auto-exec, 1 =
                // escalate). Exit directly so a caller can branch on the status.
                let code = gate_exec::run_gate_check(&cfg, &cwd, &run, &task);
                std::process::exit(code);
            }
            GateAction::ReconcileFindings { json } => {
                std::process::exit(finding_reconcile::run_cli(&cfg, &cwd, json));
            }
        },
        Command::Consensus { action } => run_consensus(&cfg, action)?,
        Command::Adversarial { action } => run_adversarial(&cfg, action)?,
        Command::Init => init(&cfg)?,
        Command::Install { dry_run } => {
            if dry_run {
                install::dry_run()?;
            } else {
                install::install()?;
            }
        }
        Command::Uninstall => install::uninstall()?,
        Command::Knowledge => {
            let path = config::base_dir().join("knowledge.md");
            if path.exists() {
                print!("{}", std::fs::read_to_string(&path)?);
            }
        }
        Command::Lessons { action } => match action {
            LessonsAction::Harvest { run } => {
                let facts = lessons::harvest(&cfg, &cwd, &run);
                println!("{}", serde_json::to_string(&facts)?);
            }
            LessonsAction::Stats => {
                // Read the machine-global lessons store (LESSONS_STORE_DIR honored
                // by load()) and aggregate with the pure fn. load() returns [] for
                // an absent/empty store → stats([]) is the zero shape → exit 0.
                let all = harness_core::lessons::load();
                let stats = harness_core::lessons::stats(&all);
                // Additive `retrieval` section (read-side hit-rate observability).
                // `#[serde(flatten)]` keeps the existing capture keys in their
                // original declaration order (total/by_kind/source_runs/recent)
                // and appends `retrieval` — purely additive, byte-order-preserving
                // for the existing fields (backward-compatible).
                let events = harness_core::retrieval::load();
                let retrieval = harness_core::retrieval::retrieval_stats(&events);
                #[derive(serde::Serialize)]
                struct StatsWithRetrieval {
                    #[serde(flatten)]
                    capture: harness_core::lessons::Stats,
                    retrieval: harness_core::retrieval::RetrievalStats,
                }
                let out = StatsWithRetrieval {
                    capture: stats,
                    retrieval,
                };
                println!("{}", serde_json::to_string(&out)?);
            }
            LessonsAction::RecordRetrieval { run, query, k } => {
                // Deterministic lexical search → idempotent ledger record →
                // emit the injection context. All fail-soft: an empty/absent
                // store or zero-hit search yields `[]` and exits 0.
                let all = harness_core::lessons::load();
                let kk = k.unwrap_or(harness_core::lessons::DEFAULT_K);
                let hits = harness_core::lessons::search(&query, &all, kk);
                let lesson_ids: Vec<String> = hits.iter().map(|m| m.lesson.id.clone()).collect();
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let event = harness_core::retrieval::RetrievalEvent {
                    run_id: run,
                    query_summary: query,
                    hit: !hits.is_empty(),
                    lesson_ids,
                    k: kk,
                    ts,
                };
                harness_core::retrieval::record(&event);
                // NOTE: this used to also mark the session tainted via
                // `taintguard::state::mark(&event.run_id, "lessons")` — the
                // "3rd taintguard trigger", firing when cross-project lessons
                // (content other sessions/machines wrote) were injected into
                // this turn. That trigger is RETIRED, not relocated: the
                // taintguard crate was removed from the repo on 2026-08-24 by
                // user ruling, so there is no marker store to write to and no
                // gate that would read one. Cross-project lesson injection is
                // consequently no longer tracked as untrusted provenance
                // anywhere. Do not re-add a mark call here without a gate that
                // consumes it — a write nobody reads is not containment.
                // Emit lessons_context: the hit lessons, each with a `score` —
                // byte-shape-identical to `fugu-router lessons search` so the
                // SKILL Phase-1 swap is drop-in.
                let arr: Vec<serde_json::Value> = hits
                    .iter()
                    .map(|m| {
                        let mut v = serde_json::to_value(&m.lesson)
                            .unwrap_or_else(|_| serde_json::json!({}));
                        if let Some(obj) = v.as_object_mut() {
                            obj.insert("score".into(), serde_json::json!(m.score));
                        }
                        v
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&arr)?);
            }
        },
        Command::LearningSignal => {
            let sig = learning_signal::compute(&cfg, &cwd)?;
            #[derive(serde::Serialize)]
            struct Out {
                metric: &'static str,
                ratio: Option<f64>,
                numerator_mean: Option<f64>,
                denominator_mean: Option<f64>,
                hit_sample_size: usize,
                miss_sample_size: usize,
            }
            let out = Out {
                metric: "mean_replan_reduction_ratio",
                ratio: sig.ratio,
                numerator_mean: sig.numerator_mean,
                denominator_mean: sig.denominator_mean,
                hit_sample_size: sig.hit_sample_size,
                miss_sample_size: sig.miss_sample_size,
            };
            println!("{}", serde_json::to_string(&out)?);
        }
        Command::Pr { action } => run_pr(&cfg, action)?,
        Command::Loop {
            module,
            iteration,
            prev_failures,
            max_iters,
        } => {
            use crate::config::ModuleCycle;
            use crate::state::{loop_should_stop, run_cycle};
            let cycle = ModuleCycle::from_str(&module)
                .ok_or_else(|| anyhow!("unknown module '{module}'; use server, client, or e2e"))?;
            // The cap is enforced here, not in skill prose. A cap that cannot be
            // determined (config.toml unreadable/unparseable and no --max-iters)
            // refuses the iteration instead of running it uncapped.
            let cap = match max_iters {
                Some(n) => Ok(n),
                None => config::loop_max_iters_strict(),
            };
            let refusal = match &cap {
                Ok(n) if iteration > *n => Some(format!(
                    "max iters reached: iteration {iteration} exceeds max_iters {n}"
                )),
                Ok(_) => None,
                Err(e) => Some(format!("max iters undetermined: {e}")),
            };
            // A refused iteration runs no cycle, so failure_count is null (not
            // observed) rather than a carried-over value.
            let (failure_count, success, stop, stop_reason, output) = match refusal {
                Some(reason) => (None, false, true, reason, String::new()),
                None => {
                    let result = run_cycle(&cfg, &cwd, cycle)?;
                    let (stop, reason) = loop_should_stop(prev_failures, result.failure_count);
                    (
                        Some(result.failure_count),
                        result.success,
                        stop,
                        reason.to_string(),
                        result.output,
                    )
                }
            };
            let out = serde_json::json!({
                "iteration": iteration,
                "module": module,
                "failure_count": failure_count,
                "success": success,
                "stop": stop,
                "stop_reason": stop_reason,
                "output": output,
            });
            println!("{}", serde_json::to_string_pretty(&out)?);
            // Exit non-zero when not all tests pass so shell scripts can branch on it.
            if !success && stop {
                std::process::exit(1);
            }
        }
        Command::Policy { action } => run_policy(&cfg, action),
        Command::Escalate { action } => run_escalate(&cfg, &cwd, action)?,
        Command::Precedent { action } => run_precedent(&cfg, &cwd, action)?,
        Command::Status { all } => status::render(&cfg, &cwd, all)?,
        Command::ReviewBrief { run, task, format } => {
            run_review_brief(&cfg, &cwd, &run, &task, &format)?
        }
        Command::ReviewWorthiness {
            files,
            insertions,
            deletions,
            rationale,
            no_rationale: _,
            task_link,
            no_task_link: _,
            json,
            from_git,
            base,
            head,
        } => run_review_worthiness(
            &cwd, files, insertions, deletions, rationale, task_link, json, from_git, &base, &head,
        )?,
        Command::DiffriskReport { json } => run_diffrisk_report(&cfg, &cwd, json)?,
        Command::ReviewOrder {
            diff_file,
            from_git,
            base,
            head,
            json,
        } => run_review_order(&cwd, diff_file, from_git, &base, &head, json)?,
        Command::Agents { action } => agents_check::run(&cfg, &cwd, action)?,
        Command::ShadowRun { action } => shadow_run::run_shadow_run(&cfg, &cwd, action)?,
        // These are dispatched as hooks in main() (via a hook barrier that exits;
        // never returns here). Reaching this arm would be an internal dispatch
        // bug; return a clean error instead of panicking the process.
        Command::Restore
        | Command::Statusline
        | Command::Editgate
        | Command::Testscope
        | Command::TestscopeConfirm
        | Command::SubagentStop
        | Command::SessionHeartbeat => {
            bail!("internal: hook subcommands must be dispatched in main(), not run_user()")
        }
    }
    Ok(())
}

/// `condukt policy decide` — parse the three graded levels, print the
/// [`policy::Decision`] and exit with the documented contract (0=auto,
/// 2=escalate, 3=block, 1=invalid input). Never panics: an unparseable level
/// prints a message to stderr and exits 1.
/// Parse the three graded-autonomy levels or exit 1 (invalid input) — the
/// shared front half of `policy decide` and `policy answer`.
fn parse_policy_levels(
    risk: &str,
    reversible: &str,
    confidence: &str,
) -> (policy::Level, policy::Level, policy::Level) {
    let parsed = policy::parse_level(risk)
        .zip(policy::parse_level(reversible))
        .zip(policy::parse_level(confidence));
    match parsed {
        Some(((r, rev), c)) => (r, rev, c),
        None => {
            eprintln!("condukt: --risk/--reversible/--confidence must each be low|medium|high");
            std::process::exit(1);
        }
    }
}

/// Soft dependency: resolve a *calibrated* confidence [`policy::Level`] from
/// fugu-router when task-identifying flags are supplied, else `None`.
///
/// This is the I/O boundary that keeps `policy::decide` / `Level::from_score`
/// pure. The entire path is gated behind at least one of the new optional flags
/// (`--title`/`--files`/`--class`): when none are supplied it returns `None`
/// immediately with NO shell-out, so the legacy CLI invocation is byte-for-byte
/// unchanged. When a flag IS supplied it shells out to `fugu-router confidence`
/// (a sibling task adds that subcommand; it prints a single float in `[0,1]` to
/// stdout when it has sufficient history), parses the float, and maps it through
/// [`policy::Level::from_score`].
///
/// Wire contract for the sibling subcommand:
/// `fugu-router confidence [--files <csv>] [--class <c>] <title text...>` — the
/// title is a POSITIONAL argument (no `--title` flag), passed LAST after the
/// flags. `--files` is comma-joined (fugu splits on `,`).
///
/// `fugu-router` is located with [`harness_core::plugin_bin::resolve`] (plugin
/// cache first, `$PATH` second), not by bare name: a hook-spawned process does
/// not inherit the plugin `bin/` dirs on `$PATH` (backlog abba6f0d).
///
/// One answer is NOT soft: when fugu-router could not be located
/// (`Undetermined`: the plugin cache could not be read, or — with no cache
/// copy — a `fugu-router` on `$PATH` exists but cannot be spawned), this returns `Some(Level::Low)` — the most
/// restrictive confidence — with a warning on stderr. "Could not look" must
/// not fall back to the self-reported `--confidence`, which may be higher than
/// a calibration would have allowed (CLAUDE.md §3: cannot-determine resolves
/// to the restrictive side).
///
/// Every other failure mode falls through to `None` (never a hard error),
/// mirroring the `fugu_fingerprint` / `record_runs` soft-probe precedent — so
/// the caller keeps the self-reported `--confidence`:
/// - fugu-router not installed (no plugin-cache copy, not on PATH) → `None`
/// - spawn failure → `None`
/// - non-zero exit (e.g. insufficient history) → `None`
/// - empty / unparseable / non-finite stdout → `None`
fn calibrated_confidence(
    title: &Option<String>,
    files: &[String],
    class: &Option<String>,
) -> Option<policy::Level> {
    use harness_core::verdict::Determination;
    // Gate: no new flags → the calibrated path is entirely inert (no shell-out,
    // not even the resolver's `$PATH` probe).
    if title.is_none() && files.is_empty() && class.is_none() {
        return None;
    }
    match harness_core::plugin_bin::resolve("fugu-router") {
        Determination::Known(Some(program)) => {
            calibrated_confidence_via(&program, title, files, class)
        }
        Determination::Known(None) => None, // not installed → soft-skip
        Determination::Undetermined(why) => {
            eprintln!(
                "condukt: fugu-router could not be located ({}); calibrated confidence \
                 could not be determined, so confidence is clamped to low",
                why.as_str()
            );
            Some(policy::Level::Low)
        }
    }
}

/// The shell-out half of [`calibrated_confidence`], run against an already
/// resolved `program`. Split out so the soft-skip mapping is testable against
/// a bare name and a controlled `$PATH`, independent of the host's plugin cache.
fn calibrated_confidence_via(
    program: &Path,
    title: &Option<String>,
    files: &[String],
    class: &Option<String>,
) -> Option<policy::Level> {
    calibrated_confidence_via_with_env_path(program, title, files, class, None)
}

/// [`calibrated_confidence_via`] with an optional `PATH` for the CHILD only.
/// `None` (production) inherits this process's environment as before;
/// `Some(p)` sets `PATH=p` on the child, which on Unix is also what a bare
/// `program` is resolved against — so a test can hide `fugu-router` without
/// mutating the process-wide PATH (backlog 7c798579).
fn calibrated_confidence_via_with_env_path(
    program: &Path,
    title: &Option<String>,
    files: &[String],
    class: &Option<String>,
    child_path: Option<&std::ffi::OsStr>,
) -> Option<policy::Level> {
    let mut cmd = std::process::Command::new(program);
    if let Some(p) = child_path {
        cmd.env("PATH", p);
    }
    cmd.arg("confidence");
    if !files.is_empty() {
        cmd.args(["--files", &files.join(",")]);
    }
    if let Some(c) = class {
        cmd.args(["--class", c]);
    }
    // Title is a POSITIONAL argument (no --title flag), passed last after the
    // flags so clap accepts it as the trailing free-form title text.
    if let Some(t) = title {
        cmd.arg(t);
    }
    let out = cmd.output().ok()?; // spawn failed → soft-skip
    if !out.status.success() {
        return None; // error / insufficient history → fall back
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let score: f64 = raw.trim().parse().ok()?; // empty/unparseable → fall back
    if !score.is_finite() {
        return None; // NaN/±inf on stdout → fall back
    }
    Some(policy::Level::from_score(score))
}

/// `condukt review-brief --run RID --task TID [--format md|json]` — the
/// deterministic per-item reviewer digest. Reads run-state (for the run
/// goal), the decomposition sidecar (for the task's title/done_criteria/
/// kind/touched_files/target_symbols), and the overwatch violation ledger
/// (for tripped invariants matched by task_key), then composes the pure
/// [`review_brief::build_review_brief`] and prints it. A missing run/task/
/// decomposition is a clear error + nonzero exit (via `?`/`bail!`), never a
/// panic.
fn run_review_brief(
    cfg: &Config,
    cwd: &Path,
    run_id: &str,
    task_id: &str,
    format: &str,
) -> Result<()> {
    let run_state = state::RunState::load(cfg, cwd, run_id)
        .with_context(|| format!("loading run '{run_id}'"))?;
    let raw = state::load_decomposition(cfg, cwd, run_id)
        .with_context(|| format!("loading decomposition for run '{run_id}'"))?;
    let dec: model::Decomposition =
        serde_json::from_str(&raw).context("parsing decomposition JSON")?;
    let task = dec
        .tasks
        .iter()
        .find(|t| t.id == task_id)
        .ok_or_else(|| anyhow!("no task '{task_id}' in run '{run_id}' decomposition"))?;

    let intent = review_brief::Intent {
        run_goal: run_state.goal.clone(),
        task_title: task.title.clone(),
        done_criteria: task.done_criteria.clone(),
        kind: task.kind.clone(),
    };
    let task_key = format!("{run_id}/{task_id}");
    // The review brief's "tripped invariants" section is read by a human (or a
    // reviewing agent) as a statement about this task's risk, so an EMPTY
    // section is consumed as "nothing has tripped" — a verdict. An `Absent`
    // ledger is a real empty and is fine; an `Undetermined` one (unreadable, or
    // holding a line this build cannot decode) is NOT, and is refused with a
    // non-zero exit rather than rendered as a clean brief. This is a read-only
    // digest command, so erroring costs a re-run and hides nothing.
    let violations = match overwatch::store::scan_violations(cwd) {
        overwatch::store::ViolationScan::Absent => Vec::new(),
        overwatch::store::ViolationScan::Events(events) => events,
        overwatch::store::ViolationScan::Undetermined => bail!(
            "the overwatch violation ledger could not be read, or holds a line this build \
             cannot decode — the review brief's tripped-invariant section would be \
             silently incomplete. Refusing to emit a brief that reads as clean."
        ),
    };
    // Use the SAME repo-aware sensitive config the diff-risk recorder uses
    // (diffrisk_record::repo_sensitive_config adds hooks/, .claude-plugin/,
    // skills/ on top of blastguard's defaults), so the brief's own
    // "touches sensitive path" driver matches the recorded diffrisk signal
    // for repo-specific gate-plugin surfaces (backlog 68b658e1).
    let sensitive_cfg = diffrisk_record::repo_sensitive_config();
    // Fail-soft: an unreadable/absent precedent store simply means no
    // precedent-downgrade signal is available (never a hard error for this
    // read-only digest command) — empty store => identical brief to today.
    // Missing precedents only withhold a DOWNGRADE, so the degrade is the
    // restrictive side; an unlocatable store is still said out loud.
    let precedents = precedent::load_precedents(cfg, cwd).unwrap_or_else(|e| {
        eprintln!("condukt: warning: no precedent-downgrade signal: {e:#}");
        Vec::new()
    });

    let brief = review_brief::build_review_brief(
        intent,
        &task_key,
        &task.touched_files,
        &task.target_symbols,
        &violations,
        &sensitive_cfg,
        &precedents,
        DEFAULT_PRECEDENT_TOLERANCE,
    );

    match format {
        "json" => println!("{}", serde_json::to_string_pretty(&brief)?),
        "md" => println!("{}", review_brief::to_markdown(&brief)),
        other => bail!("unknown --format '{other}' (expected md|json)"),
    }
    Ok(())
}

/// `condukt review-worthiness` — the review-worthiness (review-cost) CLI.
///
/// Primary mode (default, `--from-git` absent): builds
/// [`review_worthiness::ReviewWorthinessInputs`] DIRECTLY from `--files`/
/// `--insertions`/`--deletions`/`--rationale|--no-rationale`/
/// `--task-link|--no-task-link`, calls the pure
/// [`review_worthiness::score_review_worthiness`], and prints the result —
/// hermetic, no git required, the tested contract.
///
/// Convenience mode (`--from-git`): all git shell-out lives HERE at the CLI
/// boundary (never inside the pure module) and is entirely fail-soft — a
/// missing git binary, a non-repo cwd, or an invalid ref degrades each
/// signal to its zero/false default and this still prints a computable
/// score, never a hard error.
#[allow(clippy::too_many_arguments)]
fn run_review_worthiness(
    cwd: &Path,
    files: u32,
    insertions: u64,
    deletions: u64,
    rationale: bool,
    task_link: bool,
    json: bool,
    from_git: bool,
    base: &str,
    head: &str,
) -> Result<()> {
    let inputs = if from_git {
        gather_review_worthiness_inputs_from_git(cwd, base, head)
    } else {
        review_worthiness::ReviewWorthinessInputs {
            files_changed: files,
            insertions,
            deletions,
            has_rationale: rationale,
            has_task_link: task_link,
        }
    };

    let scored = review_worthiness::score_review_worthiness(&inputs);

    if json {
        let out = serde_json::json!({
            "score": scored.score,
            "drivers": scored.drivers,
            "inputs": inputs,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!("review-worthiness score: {}", scored.score);
        if scored.drivers.is_empty() {
            println!("(no penalty drivers)");
        } else {
            for d in &scored.drivers {
                println!("  - {d}");
            }
        }
    }
    Ok(())
}

/// Fail-soft `--from-git` gather: shells out to `git diff --numstat <base>
/// <head>` (parsed by the pure [`review_worthiness::parse_numstat`]) and
/// `git log --format=%B <base>..<head>` (split into summary/body for
/// [`review_worthiness::has_rationale`]/[`review_worthiness::has_task_link`]).
/// ANY git failure (not on PATH, non-zero exit, non-UTF8 output, invalid
/// refs) degrades the corresponding signal to its zero/false default —
/// never a hard error, mirroring `calibrated_confidence`'s soft-probe
/// pattern.
fn gather_review_worthiness_inputs_from_git(
    cwd: &Path,
    base: &str,
    head: &str,
) -> review_worthiness::ReviewWorthinessInputs {
    let numstat_range = format!("{base}..{head}");
    let numstat = harness_core::git_env::scrub(&mut std::process::Command::new("git"))
        .args(["diff", "--numstat", base, head])
        .current_dir(cwd)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let totals = review_worthiness::parse_numstat(&numstat);

    let log = harness_core::git_env::scrub(&mut std::process::Command::new("git"))
        .args(["log", "--format=%B", &numstat_range])
        .current_dir(cwd)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    // `%B` is the raw commit message (summary + blank line + body) for each
    // commit in range, concatenated. Treat the first line as the summary and
    // everything after the first blank line as the "body" for the rationale
    // check; the WHOLE log text (summary included) is searched for a
    // task-link token.
    let body: String = log
        .split_once("\n\n")
        .map(|(_, rest)| rest)
        .unwrap_or("")
        .trim()
        .to_string();

    review_worthiness::ReviewWorthinessInputs {
        files_changed: totals.files_changed,
        insertions: totals.insertions,
        deletions: totals.deletions,
        has_rationale: review_worthiness::has_rationale(&body),
        has_task_link: review_worthiness::has_task_link(&log),
    }
}

/// `condukt review-order` — the deterministic review-ORDER CLI.
///
/// Reads a unified diff (either `--diff-file <path>`, hermetic, or
/// `--from-git`, a fail-soft convenience whose only git shell-out lives in
/// [`gather_review_order_diff_from_git`]), parses it with
/// [`review_order::parse_diff`], reads each changed file's CURRENT contents
/// from `cwd` (fail-soft: a missing/unreadable source file simply
/// contributes no symbols — that hunk still appears, just without
/// dependency edges), attributes DEFINED symbols to hunks via
/// [`harness_core::code_index::extract_symbols`] +
/// [`review_order::hunk_containing`], builds the reference map via
/// [`harness_core::callgraph::changed_symbol_names`] +
/// [`harness_core::callgraph::enumerate_callers`], then runs the pure
/// [`review_order::build_edges`] / [`review_order::order_hunks`] pipeline
/// and prints the result.
fn run_review_order(
    cwd: &Path,
    diff_file: Option<String>,
    from_git: bool,
    base: &str,
    head: &str,
    json: bool,
) -> Result<()> {
    let diff_text = if from_git {
        gather_review_order_diff_from_git(cwd, base, head)
    } else if let Some(path) = &diff_file {
        std::fs::read_to_string(path).with_context(|| format!("reading diff file '{path}'"))?
    } else {
        bail!("condukt review-order: pass --diff-file PATH or --from-git");
    };

    let hunks = review_order::parse_diff(&diff_text);

    // Read each changed file's CURRENT contents from cwd, fail-soft (a
    // missing/unreadable file simply contributes no symbols for it).
    let mut touched_files: BTreeMap<String, ()> = BTreeMap::new();
    for h in &hunks {
        if !h.file.is_empty() {
            touched_files.insert(h.file.clone(), ());
        }
    }
    let mut sources: Vec<(String, String)> = Vec::new();
    for file in touched_files.keys() {
        if let Ok(contents) = std::fs::read_to_string(cwd.join(file)) {
            sources.push((file.clone(), contents));
        }
    }

    // Attribute each defined symbol to the hunk whose new-side range
    // contains its declaration line.
    let mut defines_by_idx: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (file, contents) in &sources {
        for sym in harness_core::code_index::extract_symbols(contents, file) {
            if let Some(idx) = review_order::hunk_containing(&hunks, file, sym.line) {
                defines_by_idx.entry(idx).or_default().push(sym.name);
            }
        }
    }
    let defines: Vec<(usize, Vec<String>)> = defines_by_idx
        .into_iter()
        .map(|(idx, mut names)| {
            names.sort();
            names.dedup();
            (idx, names)
        })
        .collect();

    // Build the reference map: for every symbol name changed in the diff,
    // the (file, line) sites that reference it.
    let changed_names = harness_core::callgraph::changed_symbol_names(&diff_text);
    let callers = harness_core::callgraph::enumerate_callers(&changed_names, &sources);
    let mut refs: BTreeMap<String, Vec<(String, usize)>> = BTreeMap::new();
    for (name, sites) in callers {
        let mut list: Vec<(String, usize)> = sites.into_iter().map(|c| (c.file, c.line)).collect();
        list.sort();
        list.dedup();
        refs.insert(name, list);
    }

    let edges = review_order::build_edges(&hunks, &defines, &refs);
    let ordered = review_order::order_hunks(&hunks, &edges, &defines);

    if json {
        let clusters = ordered.iter().map(|o| o.cluster).max().map_or(0, |m| m + 1);
        let out = serde_json::json!({
            "clusters": clusters,
            "hunks": ordered,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        for o in &ordered {
            if o.defines.is_empty() {
                println!(
                    "#{} [cluster {}] {}:{} ({} lines)",
                    o.position, o.cluster, o.file, o.new_start, o.new_lines
                );
            } else {
                println!(
                    "#{} [cluster {}] {}:{} ({} lines) defines: {}",
                    o.position,
                    o.cluster,
                    o.file,
                    o.new_start,
                    o.new_lines,
                    o.defines.join(", ")
                );
            }
        }
    }
    Ok(())
}

/// Fail-soft `--from-git` gather for `review-order`: shells out to `git diff
/// <base> <head>` for the full unified diff text. ANY git failure (not on
/// PATH, non-zero exit, non-UTF8 output, invalid refs, non-repo cwd)
/// degrades to an empty diff string (which [`review_order::parse_diff`]
/// turns into an empty hunk list, i.e. an empty order) — never a hard error,
/// mirroring [`gather_review_worthiness_inputs_from_git`]'s soft-probe
/// pattern.
fn gather_review_order_diff_from_git(cwd: &Path, base: &str, head: &str) -> String {
    harness_core::git_env::scrub(&mut std::process::Command::new("git"))
        .args(["diff", base, head])
        .current_dir(cwd)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// `condukt escalate add|list|resolve` — the durable async escalation channel.
/// Deterministic store I/O; a missing store is empty, an unreadable or
/// corrupt store is an error (never overwritten). The created-at timestamp uses wall-clock seconds (observability only; it never
/// feeds the deterministic record id).
fn run_escalate(cfg: &Config, cwd: &Path, action: EscalateAction) -> Result<()> {
    match action {
        EscalateAction::Add {
            run,
            task,
            question,
            option,
            recommend,
        } => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let rec = escalate::add_escalation(
                cfg, cwd, &run, &task, &question, &option, recommend, now,
            )?;
            // id on the first line for easy capture, then the full record.
            println!("{}", rec.id);
            println!("{}", serde_json::to_string_pretty(&rec)?);
        }
        EscalateAction::List { run, json } => {
            let open = escalate::list_escalations(cfg, cwd, &run)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&open)?);
            } else if open.is_empty() {
                println!("No open escalations for run {run}.");
            } else {
                println!("Open escalations for run {run}:");
                for e in &open {
                    let rec = e
                        .options
                        .get(e.recommended)
                        .map(|o| format!(" (recommend: {o})"))
                        .unwrap_or_default();
                    println!("  {}  [{}] {}{}", e.id, e.task, e.question, rec);
                    println!("        options: {}", e.options.join(" | "));
                }
            }
        }
        EscalateAction::Resolve { id, choice } => {
            match escalate::resolve_escalation(cfg, cwd, &id, &choice)? {
                Some(rec) => println!("{}", serde_json::to_string_pretty(&rec)?),
                None => {
                    eprintln!("condukt: no escalation with id '{id}'");
                    std::process::exit(1);
                }
            }
        }
    }
    Ok(())
}

/// clap value parser for task-claim `--hashkey` (backlog 55f55932): an empty
/// or whitespace-only key is not a key. Accepting it let `claim-task` exit 0
/// with `"claimed": [""]` — a claim nobody's real key matches — and let
/// `is-claimed` answer `claimed: false` for a lookup that never happened.
/// Rejected here, clap reports a usage error (exit 2) before any registry IO.
/// A non-blank key is passed through verbatim (no trimming), so existing keys
/// keep their identity.
fn parse_task_hashkey(raw: &str) -> std::result::Result<String, String> {
    if raw.trim().is_empty() {
        return Err("task hashkey must not be empty or whitespace-only".to_string());
    }
    Ok(raw.to_string())
}

/// Split a `--files`/`--symbols` comma-separated CLI flag into a `Vec<String>`,
/// trimming whitespace and dropping empty entries (so `""`, `"a,,b"`, and
/// `"a, b"` all behave sanely).
fn parse_csv_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// `condukt precedent ratify|list|check` — the precedent store backing
/// `review-brief`'s novelty/precedent downgrade. Deterministic store I/O; a
/// missing store is empty, an unreadable or corrupt store is an error (never
/// overwritten). `ratify`'s timestamp uses the
/// same wall-clock-seconds source as `escalate add` (observability only; the
/// fingerprint/match logic never reads wall-clock).
fn run_precedent(cfg: &Config, cwd: &Path, action: PrecedentAction) -> Result<()> {
    match action {
        PrecedentAction::Ratify {
            files,
            symbols,
            note,
        } => {
            let files = parse_csv_list(&files);
            let symbols = parse_csv_list(&symbols);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let rec = precedent::record_precedent(cfg, cwd, &files, &symbols, &note, now)?;
            println!("{}", serde_json::to_string_pretty(&rec)?);
        }
        PrecedentAction::List { json } => {
            let all = precedent::load_precedents(cfg, cwd)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&all)?);
            } else if all.is_empty() {
                println!("No ratified precedents.");
            } else {
                for p in &all {
                    println!(
                        "  {:016x}  files={:?} symbols={:?}  {}",
                        p.fingerprint, p.files, p.symbols, p.note
                    );
                }
            }
        }
        PrecedentAction::Check {
            files,
            symbols,
            tolerance,
        } => {
            let files = parse_csv_list(&files);
            let symbols = parse_csv_list(&symbols);
            let tolerance = tolerance.unwrap_or(DEFAULT_PRECEDENT_TOLERANCE);
            let all = precedent::load_precedents(cfg, cwd)?;
            let m = precedent::match_precedent(&files, &symbols, &all, tolerance);
            println!("{}", serde_json::to_string_pretty(&m)?);
        }
    }
    Ok(())
}

/// Resolve the framing flags to a verdict. Shared by `policy decide` and
/// `policy answer` so the two can never drift apart on precedence.
///
/// Precedence is deliberate and one-directional: the RAISING clamps
/// (`--untestable` §2, `--conflict`) always win over the LOWERING one
/// (`--approval`). A callsite that passes both is saying "this is a judgment
/// AND permission was granted" — and a granted permission never converts a
/// judgment into a self-answer.
///
/// `--approval` is additionally inert unless the run is autonomous, using the
/// same `policy_is_autonomous` predicate `state autonomy-check` exposes. That
/// condition lives HERE, in the binary, rather than in skill prose, so a skill
/// cannot lose its consent prompt by forgetting to check autonomy first.
fn resolve_policy_verdict(
    cfg: &Config,
    risk: policy::Level,
    reversible: policy::Level,
    confidence: policy::Level,
    conflict: bool,
    untestable: bool,
    approval: bool,
) -> policy::Decision {
    if untestable {
        policy::decide_untestable(risk, reversible, confidence)
    } else if conflict {
        policy::decide_conflict_resolution(risk, reversible, confidence)
    } else if approval && policy_is_autonomous(cfg) {
        policy::decide_approval(risk, reversible, confidence)
    } else {
        policy::decide(risk, reversible, confidence)
    }
}

/// Answer the question "is the post-execution call-graph path actually doing
/// anything?" from the `diffrisk-outcomes.jsonl` journal.
///
/// This exists because that question used to be UNANSWERABLE. The only visible
/// artifact was the overwatch violation registry, and a registry with zero
/// `diffrisk-*` entries is equally consistent with "the call graph ran on every
/// task and legitimately found nothing" and "the call graph never ran once".
/// CLAUDE.md 3 forbids exactly that collapse, so the journal separates them and
/// this command reads it back.
///
/// An ABSENT journal is reported as `unknown`, not as zero: no file means the
/// hook has not run since journaling landed, which is not the same fact as
/// "ran and found nothing".
fn run_diffrisk_report(cfg: &Config, cwd: &Path, json: bool) -> Result<()> {
    // `Err` (non-zero) when the main worktree root cannot be determined: the
    // journal could not even be located, which is not "absent".
    let dir = state::project_state_dir(cfg, cwd)?;
    let path = gatelog::diffrisk_outcomes_path(&dir);
    let present = path.exists();
    let recs = gatelog::load_diffrisk_outcomes(&dir);

    let total = recs.len();
    let inspected = recs.iter().filter(|r| r.inspected).count();
    let mut by_outcome: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for r in &recs {
        *by_outcome.entry(r.outcome.as_str()).or_insert(0) += 1;
    }
    // Only records where the call graph actually ran carry counts, so summing
    // `Some` values never silently mixes in a blind-spot exit as a zero.
    let caller_sites: usize = recs.iter().filter_map(|r| r.caller_sites).sum();
    let changed_symbols: usize = recs.iter().filter_map(|r| r.changed_symbols).sum();

    if json {
        let v = serde_json::json!({
            "journal": path.to_string_lossy(),
            "journal_present": present,
            "invocations": if present { serde_json::json!(total) } else { serde_json::Value::Null },
            "inspected": if present { serde_json::json!(inspected) } else { serde_json::Value::Null },
            "blind_spots": if present { serde_json::json!(total - inspected) } else { serde_json::Value::Null },
            "by_outcome": by_outcome,
            "changed_symbols_total": changed_symbols,
            "caller_sites_total": caller_sites,
        });
        println!("{v}");
        return Ok(());
    }

    println!("diff-risk journal: {}", path.display());
    if !present {
        println!("  status: unknown \u{2014} no journal on disk.");
        println!("  This is NOT the same as zero findings: it means the post-execution");
        println!("  diff-risk hook has not run here since journaling landed. Nothing");
        println!("  has been inspected, so nothing can be called clean.");
        return Ok(());
    }
    println!("  invocations : {total}");
    println!("  inspected   : {inspected}  (the call graph actually ran)");
    println!(
        "  blind spots : {}  (never inspected \u{2014} NOT a clean result)",
        total - inspected
    );
    println!("  changed symbols seen : {changed_symbols}");
    println!("  caller sites found   : {caller_sites}");
    println!("  by outcome:");
    for (k, n) in &by_outcome {
        println!("    {k:<20} {n}");
    }
    Ok(())
}

fn run_policy(cfg: &Config, action: PolicyAction) -> ! {
    match action {
        PolicyAction::Askroute(c) => askroute::run(c, &cfg.state_dir),
        PolicyAction::Decide {
            risk,
            reversible,
            confidence,
            title,
            files,
            class,
            conflict,
            untestable,
            approval,
        } => {
            let (risk, reversible, mut confidence) =
                parse_policy_levels(&risk, &reversible, &confidence);
            // Soft dependency: when the new task-identifying flags are supplied
            // and fugu-router yields a usable calibrated score, it overrides the
            // self-reported confidence. Absent the flags (legacy invocation)
            // this is inert and confidence stays exactly as parsed.
            if let Some(cal) = calibrated_confidence(&title, &files, &class) {
                confidence = cal;
            }
            // An untestable decision (§2) or a merge-conflict resolution may only
            // escalate/block (never auto); a permission approval may clamp the
            // other way (escalate→auto) but only when autonomous, and never
            // relaxes a block. See `resolve_policy_verdict` for the precedence.
            let decision = resolve_policy_verdict(
                cfg, risk, reversible, confidence, conflict, untestable, approval,
            );
            println!("{decision}");
            let code = match decision {
                policy::Decision::Auto => 0,
                policy::Decision::Escalate => 2,
                policy::Decision::Block => 3,
            };
            std::process::exit(code);
        }
        PolicyAction::Answer {
            risk,
            reversible,
            confidence,
            question,
            options,
            recommend,
            journal_dir,
            title,
            files,
            class,
            conflict,
            untestable,
            approval,
            unmeasured,
            resolve,
        } => {
            let (risk, reversible, mut confidence) =
                parse_policy_levels(&risk, &reversible, &confidence);
            // Same soft-dependency override as `decide` (see there). Inert on
            // the legacy invocation (no --title/--files/--class).
            if let Some(cal) = calibrated_confidence(&title, &files, &class) {
                confidence = cal;
            }
            // `--resolve` (autonomous only; inert otherwise): a terminal
            // outcome, never escalate. Pure decision in `policy::resolve_outcome`.
            if resolve && policy_is_autonomous(cfg) {
                let base = policy::decide(risk, reversible, confidence);
                let valid = options.get(recommend).is_some();
                let o = policy::resolve_outcome(base, untestable, unmeasured, conflict, valid);
                let dir = journal_dir.unwrap_or_else(|| cfg.state_dir.clone());
                std::process::exit(policy::emit_resolve(
                    o, &question, &options, recommend, &dir,
                ));
            }
            // An untestable decision (§2) or a merge-conflict resolution never
            // self-answers (auto→escalate), so a human always decides. A
            // permission approval self-answers instead (escalate→auto) when the
            // run is autonomous, and still refuses on `block`. See
            // `resolve_policy_verdict` for the precedence between them.
            let decision = resolve_policy_verdict(
                cfg, risk, reversible, confidence, conflict, untestable, approval,
            );
            let outcome = gatelog::answer_outcome(decision, &options, recommend);
            // Every *consultation* is journaled — auto, escalate and block alike —
            // so the audit trail can distinguish "the gate escalated to a human"
            // from "the gate was never consulted". Only `Invalid` is left out: a
            // malformed invocation is a rejected input, not a decision. On
            // escalate/block `chosen` is empty because nothing was picked; the
            // record says the question was asked and what came back.
            let journal = |policy: &str, chosen: String| {
                let dir = journal_dir.clone().unwrap_or_else(|| cfg.state_dir.clone());
                let entry = gatelog::GateDecision {
                    question: question.clone(),
                    options: options.clone(),
                    recommend_index: recommend,
                    chosen,
                    policy: policy.to_string(),
                    created_at: state::now_secs(),
                };
                gatelog::append_decision(&dir, &entry);
            };
            match &outcome {
                gatelog::AnswerOutcome::Answered {
                    chosen,
                    recommend_index,
                } => {
                    // Self-answer: record the choice for audit, then emit it.
                    journal("auto", chosen.clone());
                    // Serialize `chosen` so quotes/backslashes in an option can't
                    // break the JSON line.
                    let chosen_json =
                        serde_json::to_string(chosen).unwrap_or_else(|_| "\"\"".to_string());
                    println!(
                        "{{\"answered\":true,\"policy\":\"auto\",\"chosen\":{chosen_json},\"recommend_index\":{recommend_index}}}"
                    );
                }
                gatelog::AnswerOutcome::Escalate => {
                    journal("escalate", String::new());
                    println!("{{\"answered\":false,\"policy\":\"escalate\"}}");
                }
                gatelog::AnswerOutcome::Block => {
                    journal("block", String::new());
                    println!("{{\"answered\":false,\"policy\":\"block\"}}");
                }
                gatelog::AnswerOutcome::Invalid => {
                    eprintln!(
                        "condukt: --recommend index {recommend} has no matching --option \
                         (got {} option(s))",
                        options.len()
                    );
                }
            }
            std::process::exit(outcome.exit_code());
        }
        PolicyAction::Answers { journal_dir } => {
            let dir = journal_dir.unwrap_or_else(|| cfg.state_dir.clone());
            for entry in gatelog::load_decisions(&dir) {
                if let Ok(line) = serde_json::to_string(&entry) {
                    println!("{line}");
                }
            }
            std::process::exit(0);
        }
    }
}

fn run_worktree(cfg: &Config, cwd: &Path, action: WtAction) -> Result<()> {
    let repo = worktree::toplevel(cwd)?;
    match action {
        WtAction::Create { topic, branch, run } => {
            // The run-cap lock is held across the cap check AND the create
            // (dropped at the end of this arm), so two concurrent creates for
            // the same run cannot both pass the check (backlog 32b69400).
            // Cannot-acquire refuses the create (fail-closed).
            let _cap_lock = match run.as_deref() {
                Some(r) => {
                    let guard = run_cap::acquire_run_cap_lock(cfg, &repo, r)?;
                    run_cap::enforce_run_cap(&repo, &cfg.worktree_base, r, cfg.max_parallel)?;
                    Some(guard)
                }
                None => None,
            };
            // A retry worktree's topic is `<task>-rN`; record the identity of
            // the real task when the run has it (backlog b2d9cb6b). A run that
            // cannot be loaded keeps the topic as identity (refused later).
            let task = match run.as_deref() {
                Some(r) => match state::RunState::load(cfg, cwd, r) {
                    Ok(rs) => {
                        let ids: Vec<&str> = rs.tasks.iter().map(|t| t.id.as_str()).collect();
                        worktree::resolve_retry_topic(&topic, &ids)
                    }
                    Err(_) => topic.clone(),
                },
                None => topic.clone(),
            };
            let path = worktree::create_namespaced_for_task(
                &repo,
                &cfg.worktree_base,
                run.as_deref(),
                &topic,
                &branch,
                &task,
            )?;
            // A new attempt retires an earlier attempt's proof archive
            // (backlog 20c08a70); a failed move rolls the create back.
            if let Some(r) = run.as_deref() {
                proof_archive::retire_for_new_attempt(cfg, cwd, &repo, r, &task, &branch, &path)?;
            }
            println!("{}", path.display());
        }
        WtAction::Merge { branch, run, task } => {
            // A half-given identity is cannot-determine, not "no identity".
            let cli_task = match (run.as_deref(), task.as_deref()) {
                (Some(r), Some(t)) => Some((r, t)),
                (None, None) => None,
                _ => bail!(
                    "merge-task-undetermined: --run and --task must be given together; \
                     refusing to merge '{branch}' ('{}' untouched)",
                    cfg.default_branch
                ),
            };
            match worktree::merge(cfg, &repo, &branch, &cfg.default_branch, cli_task)? {
                worktree::MergeOutcome::Merged => {
                    println!("merged '{}' into {}", branch, cfg.default_branch);
                    // Stamp the MERGE phase timestamp on the owning task, if the
                    // caller identified it. Set-once via the locked mutate so a
                    // re-merge cannot move the boundary; fail-soft on a missing
                    // run/task so a bare `worktree merge` is unaffected.
                    if let (Some(run), Some(task)) = (run, task) {
                        let _ = state::with_run_locked(cfg, cwd, &run, |rs| {
                            if let Some(t) = rs.tasks.iter_mut().find(|t| t.id == task) {
                                state::stamp_if_unset(&mut t.merge_completed_at, state::now_secs());
                            }
                        });
                    }
                }
                // A HOLD (mid-flight runtime overlap) or a real conflict is a
                // hold-for-review, NOT a hard error: report it and exit 0. The
                // conflict/overlap is now visible in `overwatch review-queue` and
                // cleared via `condukt worktree resolve-merge` after resolution.
                worktree::MergeOutcome::Held(id) => {
                    println!(
                        "HELD '{branch}': mid-flight runtime overlap ({id}); merge blocked for \
                         review. Resolve via `overwatch resolve-merge-conflict --id {id} --choose \
                         ours|theirs|manual` then `condukt worktree resolve-merge --id {id}`."
                    );
                }
                worktree::MergeOutcome::Conflict(id) => {
                    println!(
                        "CONFLICT '{branch}': merge conflict recorded ({id}); merge blocked for \
                         review. Resolve via `overwatch resolve-merge-conflict --id {id} --choose \
                         ours|theirs|manual` then `condukt worktree resolve-merge --id {id}`."
                    );
                }
            }
        }
        WtAction::ResolveMerge { id } => match worktree::resolve_merge(cfg, &repo, &id)? {
            worktree::ResolveOutcome::Reconciled(choice) => {
                println!(
                    "reconciled '{id}' ({}): merge completed into {}.",
                    choice.label(),
                    cfg.default_branch
                );
            }
            worktree::ResolveOutcome::ManualPending(files) => {
                println!(
                    "manual '{id}': conflict markers materialized in {} file(s): {}. \
                     Resolve them, `git add`, and `git commit` to complete the merge.",
                    files.len(),
                    files.join(", ")
                );
            }
        },
        WtAction::Remove { path, branch } => {
            // Verified-before-teardown (backlog 6180333a): an unverified (or
            // undeterminable) owning task refuses before anything is touched.
            teardown_gate::refuse_unverified_teardown(cfg, cwd, &repo, &path)?;
            // Persist the worktree's tdd proofs BEFORE removing it (backlog
            // ea6547c9); a persist failure refuses the removal via `?`.
            let kept = proof_archive::persist_before_teardown(cfg, cwd, &repo, &path, None)?;
            kept.report();
            let undeleted = worktree::remove(&repo, &path, branch.as_deref())?;
            if let Some(b) = undeleted {
                eprintln!(
                    "condukt: worktree removed but branch '{}' remains — \
                     it has unmerged commits. Merge or force-delete it manually.",
                    b
                );
            }
        }
        WtAction::Discard { run, task } => {
            state::discard_experiment(cfg, cwd, &run, &task)?;
            eprintln!(
                "condukt: discarded experiment task '{task}' in run '{run}' \
                 (worktree removed, branch force-deleted, learning recorded in findings)"
            );
            // Claim hand-back (backlog `06eb8aa3`): `discard_experiment` writes
            // the terminal status `Discarded` and released nothing, and the
            // `state set` gate omitted `Discarded` too — so there was no second
            // chance and a discarded experiment's files were held until the TTL
            // reaped them. The release lives here rather than inside
            // `discard_experiment` so `state.rs` keeps no dependency on the
            // claim registry, and so every route goes through the one helper.
            // No frozen exit-code contract here: incomplete is named AND
            // non-zero.
            let outcome = release_terminal_task_files(cfg, cwd, &run, &task);
            if let TerminalRelease::Released(n) = &outcome {
                if *n > 0 {
                    eprintln!(
                        "condukt: handed back {n} file claim(s) held by discarded task '{task}'"
                    );
                }
            } else if let Some(msg) = outcome.warning(&run, &task) {
                eprintln!("{msg}");
                std::process::exit(1);
            }
        }
        WtAction::Reconcile {
            json,
            preserve,
            decision_table,
        } => {
            if decision_table {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&wt_reconcile::decision_table())?
                );
                return Ok(());
            }
            // The same repo-scoped lock `cleanup` takes: `--preserve` writes
            // refs into the primary repo, and the report must not be computed
            // while a peer is adding/removing worktrees underneath it.
            let _repo_lock = lock::acquire_repo_primary(cfg, &repo)?;
            let report = wt_reconcile::reconcile(cfg, cwd, &repo, preserve)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", wt_reconcile::render(&report));
            }
        }
        WtAction::ResumeCandidates {
            json,
            decision_table,
        } => {
            if decision_table {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&wt_reconcile::resume_decision_table())?
                );
                return Ok(());
            }
            // Deliberately NOT under the repo-primary lock (user ruling
            // 2026-10-13): this command writes nothing and has no caller that
            // acts on its output, so waiting out (and then refusing on) a peer's
            // merge/prune bought nothing. A report computed while a peer adds or
            // removes a worktree may be momentarily stale; it is a discovery
            // print, re-run it to refresh. `reconcile` still takes the lock
            // because `--preserve` writes refs. Pinned by
            // tests/resume_candidates_no_repo_lock.rs.
            // `preserve: false` — preservation writes refs into the repo, which
            // a print-only command must never do.
            let report = wt_reconcile::reconcile(cfg, cwd, &repo, false)?;
            // A pure projection of that very report: the resume view and the GC
            // view cannot disagree about a directory because there is only one
            // reading of the two sources.
            let resume = wt_reconcile::resume_report(&report);
            if json {
                println!("{}", serde_json::to_string_pretty(&resume)?);
            } else {
                print!("{}", wt_reconcile::render_resume(&resume));
            }
        }
        WtAction::Cleanup { remove, preserve } => {
            // `git worktree prune` mutates the primary repo — take the shared
            // repo-scoped lock so it serializes with a concurrent merge/prune in
            // another run rather than racing. Held across the whole
            // list→prune→delete cycle (dropped at block end).
            //
            // Cannot-acquire REFUSES (`?`): an unlocked prune can drop the admin
            // entry a peer's `worktree add` just published, and deleting an
            // "orphan" dir while a peer is creating worktrees can destroy a live
            // one. Refusing is cheap and correct — `worktree cleanup` is an
            // idempotent maintenance command, so erroring out just means "run it
            // again when the repo is quiet"; nothing is left half-done.
            //
            // The reconciliation is taken INSIDE the critical section on purpose:
            // computing it before the lock would be a TOCTOU — the verdict could
            // be stale by the time the dirs are deleted.
            let _repo_lock = lock::acquire_repo_primary(cfg, &repo)?;
            let report = wt_reconcile::reconcile(cfg, cwd, &repo, preserve)?;
            let _ = worktree::git(&repo, &["worktree", "prune"]);
            // Only directories git does not register are cleanup's business; a
            // registered worktree is removed through `git worktree remove`
            // (`worktree remove`), not by deleting a directory behind git's back.
            let candidates: Vec<&wt_reconcile::Entry> = report
                .entries
                .iter()
                .filter(|e| e.role == wt_reconcile::Role::Unregistered.as_str())
                .collect();
            if candidates.is_empty() {
                eprintln!(
                    "no unregistered directories under {}",
                    cfg.worktree_base.display()
                );
            }
            for e in candidates {
                // The gate, and only the gate, authorizes a delete. Everything
                // it keeps is reported WITH the reason it was kept: silence
                // about a kept directory would leave "checked and alive"
                // indistinguishable from "could not check".
                if !e.removable {
                    eprintln!(
                        "kept {} (occupancy={} dirty={} attribution={} preserved={}){}",
                        e.path,
                        e.occupancy.value,
                        e.dirty.value,
                        e.attribution.value,
                        e.preserved.preserved,
                        e.attribution
                            .reason
                            .as_ref()
                            .or(e.occupancy.reason.as_ref())
                            .or(e.dirty.reason.as_ref())
                            .or(e.preserved.reason.as_ref())
                            .map(|r| format!("\n  reason: {r}"))
                            .unwrap_or_default()
                    );
                    continue;
                }
                if remove {
                    // Persist tdd proofs first (backlog ea6547c9); failure
                    // refuses this deletion via `?`.
                    let kept = proof_archive::persist_before_teardown(
                        cfg,
                        cwd,
                        &repo,
                        Path::new(&e.path),
                        None,
                    )?;
                    kept.report();
                    std::fs::remove_dir_all(&e.path)
                        .with_context(|| format!("removing {}", e.path))?;
                    eprintln!("removed {}", e.path);
                } else {
                    eprintln!("removable (pass --remove to delete): {}", e.path);
                }
            }
            for c in &report.dangling_claims {
                eprintln!(
                    "dangling claim: run {} task {} (namespace {}) records worktree {} \
                     which does not exist on disk",
                    c.run_id, c.task_id, c.state_namespace, c.claimed_worktree
                );
            }
        }
        WtAction::Reap => {
            // Same repo-scoped lock as `cleanup`, held across judge→remove so
            // the verdict cannot go stale against a peer's worktree add/remove.
            let _repo_lock = lock::acquire_repo_primary(cfg, &repo)?;
            let report = wt_reap::reap(cfg, cwd, &repo)?;
            print!("{}", report.render());
            let code = report.exit_code();
            if code != 0 {
                std::process::exit(code);
            }
        }
        WtAction::List => {
            for (p, b) in worktree::list(&repo)? {
                println!("{}\t{}", p.display(), b.unwrap_or_else(|| "-".into()));
            }
        }
    }
    Ok(())
}

/// JSON input for `consensus vote`: either a bare array of verdicts, or an
/// object that may also carry a `threshold`.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum ConsensusInput {
    Wrapped {
        #[serde(default)]
        verdicts: Vec<consensus::Verdict>,
        #[serde(default)]
        threshold: Option<f64>,
    },
    Bare(Vec<consensus::Verdict>),
}

/// JSON input for `replan handoff`: the reflux facts plus the original
/// task's done_criteria/summary. All fields optional, defaulting to empty
/// strings (mirrors `failure_context`'s shape used elsewhere in the /condukt
/// skill's cascade; `model_tier`/`done_criteria`/`task_summary` are the extra
/// fields this subcommand needs beyond the bare `failure_context`).
/// `replan_count` tracks how many times this task has been replanned (default 0,
/// backward-compatible).
/// `scope_mismatch` is the authoritative structured signal (phase-5
/// determinism fix): when the verifier's typed verdict carries a
/// `scope_mismatch` boolean, it is threaded straight through to
/// `replan::classify_failure` so the replan/escalate decision does not
/// depend on how `reason`'s prose happens to be worded. Absent (`None`,
/// the default) preserves the pre-existing prose-heuristic fallback.
#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct ReplanHandoffInput {
    reason: String,
    failed_tests: String,
    diff: String,
    model_tier: String,
    done_criteria: String,
    task_summary: String,
    replan_count: usize,
    scope_mismatch: Option<bool>,
}

/// Collapse a model tier string to its canonical keyword for the replan
/// decision log (mirrors `replan::canonical_tier`'s collapsing logic without
/// reaching into `replan.rs`'s private helper — this is purely a display/log
/// normalization, not part of the replan decision itself). Never panics on
/// empty/garbage input.
fn canonical_tier_for_log(model_tier: &str) -> String {
    match harness_core::model_policy::canonical_tier(model_tier) {
        Some(t) => t.as_str().to_string(),
        None => model_tier.trim().to_lowercase(),
    }
}

fn run_consensus(cfg: &Config, action: ConsensusAction) -> Result<()> {
    match action {
        ConsensusAction::Plan { risk } => {
            let plan = consensus::plan(
                cfg.consensus_enabled,
                cfg.consensus_samples,
                cfg.consensus_threshold,
                risk.as_deref(),
            );
            println!("{}", serde_json::to_string(&plan)?);
            // Exit-code contract (mirrors `state autonomy-check`): 0 = fan out,
            // 1 = ordinary single-sample path. The skill branches on this.
            if !plan.enabled {
                std::process::exit(1);
            }
        }
        ConsensusAction::Vote {
            file,
            threshold,
            expected,
        } => {
            let raw = match &file {
                Some(p) => std::fs::read_to_string(p)
                    .with_context(|| format!("reading {}", p.display()))?,
                None => read_stdin_input()?,
            };
            // Schema-precheck the fresh LLM output before deserializing. The
            // input is either a bare array of verdicts or an object wrapper
            // carrying a `verdicts` array; the `verdict` schema describes a
            // single verdict object, so validate element-wise.
            if let Ok(raw_value) = serde_json::from_str::<serde_json::Value>(&raw) {
                match &raw_value {
                    serde_json::Value::Array(items) => {
                        schema_precheck_each(items, "verdict")?;
                    }
                    serde_json::Value::Object(map) => {
                        if let Some(serde_json::Value::Array(items)) = map.get("verdicts") {
                            schema_precheck_each(items, "verdict")?;
                        }
                    }
                    _ => {}
                }
            }
            let input: ConsensusInput =
                serde_json::from_str(&raw).context("parsing consensus verdicts JSON")?;
            let (verdicts, json_threshold) = match input {
                ConsensusInput::Wrapped {
                    verdicts,
                    threshold,
                } => (verdicts, threshold),
                ConsensusInput::Bare(v) => (v, None),
            };
            // Precedence: --threshold flag > JSON threshold > config > default.
            let thr = threshold
                .or(json_threshold)
                .unwrap_or(cfg.consensus_threshold);
            if !(0.0..=1.0).contains(&thr) {
                bail!("threshold must be within [0.0, 1.0], got {thr}");
            }
            // `--expected` is REQUIRED (clap enforces its presence): it is the
            // number of candidate verdicts actually dispatched. A verdict that
            // never arrived (silent verifier) must be counted as a missing
            // vote, not silently dropped from the denominator — so the gate is
            // always active, never defaulted to "however many showed up".
            let decision = consensus::tally(&verdicts, thr, expected);
            println!("{}", serde_json::to_string_pretty(&decision)?);
            // Exit 1 when the caller should escalate (all-fail, tie, or agreement
            // below threshold); 0 when a consensus winner is taken. Distinct JSON
            // on stdout lets the skill tell this apart from a hard error.
            if decision.escalate {
                std::process::exit(1);
            }
        }
    }
    Ok(())
}

/// JSON input for `adversarial adjudicate`: either a bare array of ballots, or an
/// object that may also carry policy overrides.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum AdversarialInput {
    Wrapped {
        #[serde(default)]
        votes: Vec<adversarial::Vote>,
        #[serde(default)]
        min_voters: Option<usize>,
        #[serde(default)]
        block_ratio: Option<f64>,
    },
    Bare(Vec<adversarial::Vote>),
}

/// Build the adversarial [`adversarial::Policy`] from config knobs. The
/// `escalate_on_dissent` behavior has no config field, so it comes from the
/// built-in default.
fn adversarial_policy(cfg: &Config) -> adversarial::Policy {
    adversarial::Policy {
        min_voters: cfg.adversarial_min_voters,
        block_ratio: cfg.adversarial_block_ratio,
        escalate_on_dissent: adversarial::Policy::default().escalate_on_dissent,
    }
}

fn run_adversarial(cfg: &Config, action: AdversarialAction) -> Result<()> {
    match action {
        AdversarialAction::Plan { touched, size } => {
            // OPT-IN only: the global switch comes from config.toml
            // `[adversarial] enabled` / `CONDUKT_ADVERSARIAL` (resolved in
            // Config::load). A GATE-crate change is echoed as `high_stakes`
            // but does not engage the panel.
            let high_stakes = adversarial::touches_gate_crate(&touched);
            let plan = adversarial::plan(
                cfg.adversarial_enabled,
                size.unwrap_or(cfg.adversarial_size),
                &adversarial_policy(cfg),
                high_stakes,
            );
            println!("{}", serde_json::to_string(&plan)?);
            // Exit-code contract (mirrors `consensus plan`): 0 = convene a panel,
            // 1 = ordinary single-verifier path. The skill branches on this.
            if !plan.engaged {
                std::process::exit(1);
            }
        }
        AdversarialAction::Adjudicate {
            file,
            min_voters,
            block_ratio,
            expected,
        } => {
            let raw = match &file {
                Some(p) => std::fs::read_to_string(p)
                    .with_context(|| format!("reading {}", p.display()))?,
                None => read_stdin_input()?,
            };
            let input: AdversarialInput =
                serde_json::from_str(&raw).context("parsing adversarial ballots JSON")?;
            let (votes, json_min, json_ratio) = match input {
                AdversarialInput::Wrapped {
                    votes,
                    min_voters,
                    block_ratio,
                } => (votes, min_voters, block_ratio),
                AdversarialInput::Bare(v) => (v, None, None),
            };
            // Precedence: CLI flag > JSON field > config (`[adversarial]`) > default.
            let base = adversarial_policy(cfg);
            let policy = adversarial::Policy {
                min_voters: min_voters.or(json_min).unwrap_or(base.min_voters),
                block_ratio: block_ratio.or(json_ratio).unwrap_or(base.block_ratio),
                escalate_on_dissent: base.escalate_on_dissent,
            };
            if !(0.0..=1.0).contains(&policy.block_ratio) {
                bail!(
                    "block_ratio must be within [0.0, 1.0], got {}",
                    policy.block_ratio
                );
            }
            // `--expected` is REQUIRED (clap enforces its presence): it is the
            // number of skeptics actually dispatched. A ballot that never
            // arrived (silent skeptic) must be counted as a missing vote, not
            // silently dropped from the denominator — so the gate is always
            // active, never defaulted to "however many showed up".
            let decision = adversarial::adjudicate(&votes, &policy, expected);
            println!("{}", serde_json::to_string_pretty(&decision)?);
            // Exit 1 when the caller must NOT auto-accept (block or escalate); 0
            // when the artifact passes. The `outcome` field tells block vs
            // escalate apart, and distinct JSON separates this from a hard error.
            if decision.block || decision.escalate {
                std::process::exit(1);
            }
        }
    }
    Ok(())
}

/// Spawn `gh <argv>` and map it to the injected-runner shape `detect_gh` expects:
/// `Some((success, combined_output))`, or `None` when the binary can't be spawned
/// (gh absent). Never panics — a spawn failure is the fail-soft "absent" signal.
fn gh_probe(argv: &[&str]) -> Option<(bool, String)> {
    let out = std::process::Command::new("gh").args(argv).output().ok()?;
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Some((out.status.success(), combined))
}

/// Extract the PR URL from `gh pr create` stdout: gh prints the URL (typically
/// the last non-empty line). Falls back to the trimmed stdout when no
/// `http(s)://` line is found.
fn parse_pr_url(stdout: &str) -> String {
    for line in stdout.lines().rev() {
        let t = line.trim();
        if t.starts_with("http://") || t.starts_with("https://") {
            return t.to_string();
        }
    }
    stdout.trim().to_string()
}

/// Keep the last `n` non-empty trailing chars of gh stderr for a degrade reason,
/// so the DegradedLocalOnly reason is informative but bounded.
fn stderr_tail(s: &str, max: usize) -> String {
    let t = s.trim();
    if t.len() <= max {
        return t.to_string();
    }
    let start = t.len().saturating_sub(max);
    // Respect char boundaries (t is UTF-8): find the next boundary at/after start.
    let start = (start..=t.len())
        .find(|i| t.is_char_boundary(*i))
        .unwrap_or(t.len());
    t[start..].to_string()
}

fn run_pr(cfg: &Config, action: PrAction) -> Result<()> {
    match action {
        PrAction::Create {
            title,
            body,
            body_file,
            head,
            base,
            execute,
        } => {
            // Resolve the body: --body wins; else --body-file; else empty.
            let body = match (body, body_file) {
                (Some(b), _) => b,
                (None, Some(p)) => std::fs::read_to_string(&p)
                    .with_context(|| format!("reading body file {}", p.display()))?,
                (None, None) => String::new(),
            };
            // Resolve head: --head, else the current git branch, else empty
            // (gh infers the current branch when --head is empty anyway).
            let head = head.unwrap_or_else(current_branch);
            let base = base.unwrap_or_else(|| cfg.default_branch.clone());

            let plan = pr::PrPlan {
                title,
                body,
                head,
                base,
            };

            // Detect gh via real spawns, mapped through the pure detector.
            let status = pr::detect_gh(gh_probe);
            let outcome = pr::decide_pr(&status, &plan, execute);

            // Execute path (the GATED gate): only when --execute AND gh is usable
            // did decide_pr return Prepared for a usable gh. Run gh with the args,
            // parse the URL into Created; degrade soft on any gh failure.
            let final_outcome = match (&outcome, execute) {
                (pr::PrOutcome::Prepared { args }, true) => run_gh_create(args),
                _ => outcome,
            };

            // All paths print a JSON PrOutcome and exit 0 (never break the turn).
            println!("{}", serde_json::to_string_pretty(&final_outcome)?);
        }
    }
    Ok(())
}

/// Run `gh <args>` for the executed PR-create path. On success, parse the URL
/// into [`pr::PrOutcome::Created`]; on any failure (spawn or non-zero exit),
/// degrade soft to [`pr::PrOutcome::DegradedLocalOnly`] so the turn is not broken.
fn run_gh_create(args: &[String]) -> pr::PrOutcome {
    match std::process::Command::new("gh").args(args).output() {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            pr::PrOutcome::Created {
                url: parse_pr_url(&stdout),
            }
        }
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            pr::PrOutcome::DegradedLocalOnly {
                reason: format!(
                    "gh pr create failed; left work as local commits: {}",
                    stderr_tail(&stderr, 200)
                ),
            }
        }
        Err(e) => pr::PrOutcome::DegradedLocalOnly {
            reason: format!("gh pr create could not be spawned; left work as local commits: {e}"),
        },
    }
}

/// Best-effort current git branch (`git rev-parse --abbrev-ref HEAD`), trimmed.
/// Empty string on any failure — gh then infers the current branch itself.
fn current_branch() -> String {
    harness_core::git_env::scrub(&mut std::process::Command::new("git"))
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn run_state(cfg: &Config, cwd: &Path, action: StateAction) -> Result<()> {
    match action {
        StateAction::Init { run, file, label } => {
            let raw = match &file {
                Some(p) => std::fs::read_to_string(p)
                    .with_context(|| format!("reading {}", p.display()))?,
                None => read_stdin_input()?,
            };
            schema_precheck(&raw, "decomposition")?;
            let dec: model::Decomposition =
                serde_json::from_str(&raw).context("parsing decomposition JSON")?;
            let errs = schedule::validate(&dec);
            if !errs.is_empty() {
                bail!("invalid decomposition:\n  - {}", errs.join("\n  - "));
            }
            let run_id = run.unwrap_or_else(default_run_id);
            state::ensure_init_does_not_shadow_legacy(cfg, cwd, &run_id)?;
            let resolved_label = label.or_else(run_identity::resolve_label);
            let tasks = dec
                .tasks
                .iter()
                .map(|t| state::TaskState {
                    id: t.id.clone(),
                    status: state::Status::Pending,
                    ..Default::default()
                })
                .collect();
            let rs = state::RunState {
                run_id: run_id.clone(),
                goal: dec.goal.clone(),
                tasks,
                paused: false,
                terminal_label: resolved_label,
                owner_session: run_identity::resolve_owner_session(),
                recorded_at: None,
                recorded_episodes: Vec::new(),
            };
            let path = rs.save(cfg, cwd)?;
            // Persist the decomposition so `state resume-context` can reconstruct tasks.
            state::save_decomposition(cfg, cwd, &run_id, &raw)?;
            eprintln!("initialized run '{run_id}' at {}", path.display());
            println!("{run_id}");
        }
        StateAction::ConflictCheck { file } => {
            let raw = match &file {
                Some(p) => std::fs::read_to_string(p)
                    .with_context(|| format!("reading {}", p.display()))?,
                None => read_stdin_input()?,
            };
            let dec: model::Decomposition =
                serde_json::from_str(&raw).context("parsing decomposition JSON")?;
            let report = state::cross_run_conflicts(cfg, cwd, &dec)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if report.has_conflicts {
                std::process::exit(1);
            }
        }
        StateAction::Set {
            run,
            task,
            status,
            worktree,
            branch,
            clear_worktree,
            clear_branch,
            model,
            cost,
            agent_id,
            findings,
            route_basis,
            route_confidence,
            route_rationale,
            lines_added,
            lines_removed,
            verifier_model,
            verifier_cost,
            verifier_agent_id,
            verdict,
        } => {
            // Hold the per-run state lock across the entire load → oracle-gate →
            // mutate → save cycle so a concurrent session/worktree cannot lose
            // this update (last-writer-wins TOCTOU). HARD-SKIP on contention:
            // surface an error rather than proceed to an unlocked RMW that could
            // silently drop this transition. The old fail-soft `acquire` returned
            // an unlocked guard here, leaving the double-write window open.
            let _lock = match lock::RunLock::acquire_run_state_or_skip(cfg, cwd, &run)? {
                Some(l) => l,
                None => anyhow::bail!(
                    "run '{run}' state lock is contended; skipping `state set` to \
                     avoid a racing double-write (retry shortly)"
                ),
            };
            let mut rs = state::RunState::load(cfg, cwd, &run)?;
            let st: state::Status = status.parse()?;

            // Same transition validator as `state cancel` (backlog 2821738c):
            // checked before anything is claimed, gated or written.
            if st == state::Status::Cancelled {
                if let Some(t) = rs.tasks.iter().find(|t| t.id == task) {
                    state::ensure_cancellable(&task, t.status)?;
                }
            }

            // Cross-session claim guard (PDO collision): before marking a task
            // RUNNING, claim the files it will touch. If a live holder from
            // ANOTHER run owns any of them, hard-skip — its work is already in
            // flight elsewhere, so we must not process it again. Non-conflicting
            // files are still claimed so sibling tasks proceed (partial progress).
            // A task that genuinely declares no touched_files is not guarded —
            // but that is now distinguishable from a task whose touched_files
            // could not be READ, which is named on stderr instead of passing as
            // "nothing to guard" (see `task_files`).
            // Testscope session guard (user ruling 2026-11-14): a task may only
            // start in a session where the `condukt testscope` PreToolUse hook
            // is actually loaded — otherwise its test-scope rules are prompt
            // prose again. The hook leaves a per-session marker; no session id,
            // no marker, or a marker whose existence cannot be told refuses the
            // transition before anything is claimed or written.
            if st == state::Status::Running {
                ensure_testscope_session()?;
            }

            if st == state::Status::Running {
                match task_files(cfg, cwd, &run, &task).require() {
                    Required::Blocked(verdict) => {
                        eprintln!(
                            "condukt: cross-session claim guard NOT RUN for run '{run}' (task \
                             '{task}'): which files it will touch could not be determined — \
                             {}\n  consequence: those files were NOT claimed, so a concurrent \
                             session can take them and both runs can edit the same files. This \
                             is an UNCHECKED result, not a clean one.",
                            undetermined_why(&verdict)
                        );
                    }
                    Required::Determined(files) => {
                        if !files.is_empty() {
                            let session = session_id_from_env();
                            let out = claim::claim_files(
                                cfg,
                                cwd,
                                &run,
                                session.as_deref(),
                                &files,
                                state::now_secs(),
                            )?;
                            if !out.skipped.is_empty() {
                                println!(
                                    "{}",
                                    serde_json::to_string_pretty(&serde_json::json!({
                                        "skipped": true,
                                        "run": run,
                                        "task": task,
                                        "conflicts": out.skipped,
                                    }))?
                                );
                                eprintln!(
                                    "condukt: task '{task}' skipped — {} file(s) already \
                                     claimed by a live run",
                                    out.skipped.len()
                                );
                                std::process::exit(1);
                            }
                        }
                    }
                }
            }

            // F→P oracle completion gate: before promoting a task to
            // `verified`, ask `tdd oracle` (via `oracle::check_oracle`)
            // whether it carries a valid Fail→Pass reproduction proof.
            //
            // This used to walk the decomposition with three nested `if let`
            // arms and no `else` on any of them, under a comment claiming it
            // "fails soft (degrade to the legacy gate)". No legacy gate ran:
            // an unreadable decomposition, an unparseable one, or one with no
            // entry for this task each skipped the oracle ENTIRELY and set the
            // task to `verified` unchecked. `state::fp_gate_scope` now returns
            // those three as `Undetermined`, and only a genuinely absent
            // decomposition (ENOENT — a real observation of absence, not a
            // failure to look) still passes through ungated.
            let mut fp_gate_value: Option<bool> = None;
            // The task's worktree for both verified gates, resolved into an
            // owned local *before* the `&mut` borrow below. A `--worktree W`
            // passed in this same call wins (backlog cf70f785): it is the
            // worktree this call records, so the proofs must be judged there,
            // not in a previously recorded one. Mirrors the recording below
            // (`--clear-worktree` beats `--worktree`); else the recorded one.
            let passed_wt = if clear_worktree {
                None
            } else {
                worktree.clone()
            };
            let task_wt = passed_wt.or_else(|| {
                let t = rs.tasks.iter().find(|s| s.id == task);
                t.and_then(|s| s.worktree.clone())
            });
            if st == state::Status::Verified {
                match state::fp_gate_scope(cfg, cwd, &run, &task) {
                    // The one deliberate carve-out: there is no decomposition
                    // for this run at all, so nothing anywhere claims an
                    // oracle is required and the run must stay settable.
                    state::FpGateScope::NoDecomposition => {}
                    state::FpGateScope::Undetermined(why) => {
                        bail!(
                            "refusing to verify task '{task}': cannot determine whether the \
                             fail-to-pass oracle applies — {why}"
                        );
                    }
                    state::FpGateScope::Task {
                        requires_fp_oracle,
                        reproduction_tests,
                    } => {
                        // The oracle judges the proofs in `task_wt` (or, after
                        // teardown, the durable archive — backlog ea6547c9).
                        // With no recorded worktree and no archived proof the
                        // tree cannot be determined: refuse, never judge the
                        // caller's cwd (backlog 834ccf88). A missing/unreadable
                        // recorded dir is not papered over: the `tdd` spawn
                        // fails there and `check_oracle` reports an undetermined
                        // oracle, which `enforce_fp_gate` rejects (pinned by
                        // `oracle::tests::spawn_failure_is_undetermined_and_rejects`).
                        let run_dir = if requires_fp_oracle {
                            proof_archive::task_oracle_dir(
                                cfg,
                                cwd,
                                &run,
                                &task,
                                task_wt.as_deref().map(Path::new),
                            )
                            .with_context(|| format!("refusing to verify task '{task}'"))?
                        } else {
                            // Not a fix/feature task: `check_oracle` returns
                            // `required:false` without looking at any tree, so
                            // no directory is an input to this verdict.
                            PathBuf::new()
                        };
                        let verdict = oracle::check_oracle(
                            requires_fp_oracle,
                            reproduction_tests.as_deref(),
                            &task,
                            &run_dir,
                        );
                        match state::enforce_fp_gate(&verdict) {
                            state::FpGateDecision::Reject => {
                                bail!(
                                    "refusing to verify task '{task}': no valid fail-to-pass reproduction oracle ({}); {}",
                                    verdict
                                        .get("reason")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("see `condukt state check-oracle` for details"),
                                    proof_archive::found_proof_ids_note(&run_dir, &task)
                                );
                            }
                            state::FpGateDecision::Allow(v) => {
                                fp_gate_value = v;
                            }
                        }
                    }
                }
                // Committed-tree gate (backlog 1ca662ec); see the fn's doc.
                worktree::refuse_uncommitted_task_worktree(&task, task_wt.as_deref())?;
            }

            let t = rs
                .tasks
                .iter_mut()
                .find(|t| t.id == task)
                .ok_or_else(|| anyhow!("no task '{task}' in run '{run}'"))?;
            let prior_status = t.status;
            t.status = st;
            t.updated_at = Some(state::now_secs());
            if st == state::Status::Running {
                // Set-once: a re-dispatch (running→…→running) must not reset the
                // original start and shrink the measured duration.
                state::stamp_started_at_if_unset(t, state::now_secs());
            }
            // Per-phase timestamps (measurement only; each stamped by the REAL
            // orchestrator transition, set-once so a re-run of `state set` or a
            // re-dispatch never moves a phase boundary). `state timings` renders
            // an unstamped phase as an explicit unmeasured marker, never 0.
            if st == state::Status::Running {
                state::stamp_if_unset(&mut t.worker_started_at, state::now_secs());
            }
            if st == state::Status::Done && prior_status != state::Status::Done {
                // The worker committed (worker phase ends) and verification of
                // that output begins on the same edge.
                let now = state::now_secs();
                state::stamp_if_unset(&mut t.worker_ended_at, now);
                state::stamp_if_unset(&mut t.verifier_started_at, now);
            }
            if matches!(st, state::Status::Verified | state::Status::Failed) {
                // A verdict was reached (verifier phase ends).
                state::stamp_if_unset(&mut t.verifier_ended_at, state::now_secs());
            }
            if st == state::Status::Verified {
                t.fp_oracle_valid = fp_gate_value;
            }
            // Record the model/cost used so the fugu-router outcome reflects the
            // truth (incl. escalation), not just the originally suggested model.
            if model.is_some() {
                t.model = model;
            }
            if cost.is_some() {
                t.cost_usd = cost;
            }
            if agent_id.is_some() {
                t.agent_id = agent_id;
            }
            if route_basis.is_some() {
                t.route_basis = route_basis;
            }
            if route_confidence.is_some() {
                t.route_confidence = route_confidence;
            }
            if route_rationale.is_some() {
                t.route_rationale = route_rationale;
            }
            if lines_added.is_some() {
                t.lines_added = lines_added;
            }
            if lines_removed.is_some() {
                t.lines_removed = lines_removed;
            }
            if verifier_model.is_some() {
                t.verifier_model = verifier_model;
            }
            if verifier_cost.is_some() {
                t.verifier_cost_usd = verifier_cost;
            }
            if verifier_agent_id.is_some() {
                t.verifier_agent_id = verifier_agent_id;
            }
            t.verifier_verdict.apply(verdict);
            // Findings persist regardless of status (this whole handler runs for
            // any status): a failed/pending/unmerged experiment still records
            // what was learned. Preserve any existing artifact fields
            // (branch_sha/diff_stat) and only replace the free-text summary.
            if let Some(text) = findings {
                let mut f = t.findings.take().unwrap_or_default();
                f.summary = text;
                t.findings = Some(f);
            }
            // None 上書き保護: --worktree/--branch が省略された場合は既存値を保持する。
            // 明示的にクリアしたい場合は --clear-worktree / --clear-branch を使う。
            let assigning_worktree = !clear_worktree && worktree.is_some();
            let assigning_branch = !clear_branch && branch.is_some();
            if clear_worktree {
                t.worktree = None;
            } else if worktree.is_some() {
                t.worktree = worktree;
            }
            if clear_branch {
                t.branch = None;
                t.branch_sha = None;
            } else if branch.is_some() {
                // Record the SHA at assignment time (the fork point at
                // dispatch) so reconcile can refuse a branch rewritten away
                // from it. It is not merge evidence on its own.
                if let Some(ref b) = branch {
                    if t.branch_sha.is_none() {
                        let repo = worktree::toplevel(cwd).ok();
                        t.branch_sha = repo
                            .as_deref()
                            .and_then(|r| worktree::git(r, &["rev-parse", b]).ok())
                            .map(|s| s.trim().to_string());
                    }
                }
                t.branch = branch;
            }
            // Close the started_at stamping gap: a task can be driven to a
            // settled state (verified/failed via reconcile, or done directly)
            // without ever passing through the `running` transition that
            // stamps started_at above, leaving it durationless. Assigning a
            // worktree/branch provably precedes worker execution, so it is the
            // earliest defensible start instant on those paths. Set-once, so it
            // never overwrites a start already recorded by the running edge.
            if assigning_worktree || assigning_branch {
                state::stamp_started_at_if_unset(t, state::now_secs());
            }
            rs.save(cfg, cwd)?;
            // Post-execution diff-risk recording (finding 4 / WorkItem-A):
            // when a worker's task first transitions to `done` (post-worker,
            // pre-merge), diff its worktree against the base branch and feed the
            // REAL diff to blastguard's classifier — the public-API signal that
            // is dead at the pre-execution call sites (empty diff) finally has a
            // real diff here. A High-risk verdict (public-API change on a
            // sensitive path) is recorded to the overwatch violation registry.
            // OBSERVATIONAL: it never changes the exit code or the
            // schedule-time gated-task separation. It is NOT silent, though —
            // every invocation is journaled and non-inspected outcomes are named
            // on stderr, so an empty registry is not mistaken for a clean one.
            // Only fire on the
            // Running/Pending→Done edge so a re-run of `set --status done` does
            // not double-record.
            let mut overlap_hold_missing = false;
            if st == state::Status::Done && prior_status != state::Status::Done {
                if let Some(t) = rs.tasks.iter().find(|t| t.id == task) {
                    let session = session_id_from_env().unwrap_or_default();
                    // Same discipline as the outcome match below, one step
                    // earlier: an undetermined touched-file set must not be fed
                    // in as an empty one, because "classified nothing" would
                    // then be indistinguishable from "classified and found
                    // nothing". The recording is SKIPPED and said out loud.
                    match task_files(cfg, cwd, &run, &task).require() {
                        Required::Blocked(verdict) => {
                            eprintln!(
                                "diff-risk: NOT RUN for task '{task}' (run '{run}') — which \
                                 files it touches could not be determined — {}. No \
                                 classification was made; that is not a clean result.",
                                undetermined_why(&verdict)
                            );
                        }
                        Required::Determined(paths) => {
                            let dr = diffrisk_record::record_post_execution_diff_risk(
                                cfg,
                                cwd,
                                &run,
                                t,
                                &paths,
                                state::now_secs(),
                                &session,
                            );
                            // Do NOT discard this. `ClassifiedNotHigh` is the only
                            // outcome that means "the call graph ran and found nothing";
                            // every other non-recording outcome means it did not run, or
                            // could not conclude, or could not persist what it found.
                            // Collapsing those back into one silent no-op is the
                            // fail-open CLAUDE.md 1/3 forbid, so they are named on
                            // stderr as well as journaled. Still non-blocking: no exit
                            // code changes.
                            match dr {
                                gatelog::DiffRiskOutcome::ClassifiedNotHigh => {}
                                gatelog::DiffRiskOutcome::Recorded => {
                                    eprintln!(
                                        "diff-risk: HIGH — recorded a blastguard violation for task '{task}' (run '{run}')"
                                    );
                                }
                                other => {
                                    eprintln!(
                                        "diff-risk: NOT INSPECTED ({}) for task '{task}' (run '{run}') — \
                                         this is not a clean result; see `diffrisk-outcomes.jsonl`",
                                        other.as_str()
                                    );
                                }
                            }
                        }
                    }
                    // Mid-flight runtime-conflict detection (design 625aa170 A):
                    // record this task's ACTUAL changed-file set into the
                    // overwatch project-global registry and, on a detected
                    // overlap with another in-flight worktree — or when that
                    // check could NOT run (backlog 08494f63: unchecked is
                    // undetermined, not "no overlap") — set a merge-hold (an
                    // open RuntimeOverlap entry in the consensus review
                    // surface). The condukt merge path checks the hold and skips
                    // the merge until it is resolved. A hold that was needed but
                    // could NOT be enqueued leaves the merge UNHELD: that is
                    // named on stderr and moves the exit code (at the end of this
                    // arm, after the claim upkeep), never reported as held.
                    match runtime_conflict::record_and_check_actual_overlap(
                        cfg,
                        cwd,
                        &run,
                        t,
                        state::now_secs(),
                        &session,
                    ) {
                        runtime_conflict::OverlapCheck::NotRecorded
                        | runtime_conflict::OverlapCheck::NoOverlap => {}
                        runtime_conflict::OverlapCheck::Held => eprintln!(
                            "condukt: runtime overlap detected for task '{}' — merge held for review (overwatch review-queue [merge-conflict])",
                            t.id
                        ),
                        runtime_conflict::OverlapCheck::UncheckedHeld(why) => eprintln!(
                            "condukt: runtime-overlap check could NOT run for task '{}' ({why}) — this is UNCHECKED, not \"no overlap\"; merge held for review (overwatch review-queue [merge-conflict])",
                            t.id
                        ),
                        runtime_conflict::OverlapCheck::HoldNotEnqueued { unchecked, why } => {
                            eprintln!(
                                "condukt: merge-hold for task '{}' (run '{run}') could NOT be enqueued ({why}).\n  consequence: the merge is NOT held although {} — do not merge this task's branch \
                                 until the overlap has been reviewed (`overwatch review-queue`, `active_changesets.json`).",
                                t.id,
                                if unchecked {
                                    "its overlap with in-flight peers was never checked"
                                } else {
                                    "an overlap with an in-flight peer WAS detected"
                                }
                            );
                            overlap_hold_missing = true;
                        }
                    }
                }
            }
            let (done, total) = rs.counts();
            eprintln!("run '{run}': {done}/{total} verified");
            // verified -> failed (backlog b8aa9d43): ONLY this task changes (it
            // ends `failed`). No checkpoint restore, no branch reset — a whole-run
            // restore overwrote other tasks' state and `git reset --hard` discarded
            // later commits. Reverting is the explicit `condukt state rollback`.
            // The transition is journaled (kind `verified_failed`). Only an
            // unlocatable journal dir is reported on stderr; `append_journal`
            // itself is fail-silent (it drops serialize/open/write errors), so
            // the stderr line below does not prove the record was written.
            if st == state::Status::Failed && prior_status == state::Status::Verified {
                match checkpoint_project_dir(cfg, cwd, &run) {
                    Ok(d) => {
                        let seq = checkpoint::latest_checkpoint(&d, &run).map_or(0, |c| c.seq);
                        checkpoint::append_journal(
                            &d,
                            &run,
                            &checkpoint::JournalEntry {
                                seq,
                                kind: checkpoint::JournalKind::VerifiedFailed,
                                label: task.to_string(),
                                created_at: state::now_secs(),
                                note: Some(
                                    "verified->failed; no checkpoint restored, no branch reset"
                                        .to_string(),
                                ),
                            },
                        );
                        eprintln!(
                            "verified task '{task}' marked failed; no checkpoint restored and no branch reset (use `condukt state rollback` to revert explicitly)"
                        );
                    }
                    Err(e) => eprintln!(
                        "verified task '{task}' marked failed; journal record NOT written, journal dir unlocatable: {e:#}"
                    ),
                }
            }
            // Claim upkeep (PDO): release this task's files once it reaches a
            // terminal state (its work is done — free them for other sessions),
            // and refresh the run's remaining claims so a live-but-quiet session
            // is not reaped mid-run.
            //
            // EXIT-CODE CONTRACT (deliberate; pinned by
            // `tests/heartbeat_err_surfaced.rs`): a DETERMINATE failure here does
            // NOT change the exit code, and nothing here undoes the transition,
            // because the durable
            // state write has already happened above (`rs.save(..)?`). Bubbling a
            // `?` out of this block would report failure for an operation that
            // demonstrably succeeded, and would leave the caller unable to tell
            // which half broke — the state transition, or the claim bookkeeping
            // around it. So the transition stands and the upkeep failure is
            // reported instead, naming the step, the run and the CONSEQUENCE.
            //
            // That is not a CLAUDE.md §3 exemption. §3 forbids resolving "cannot
            // determine" to "clean"; a loud stderr warning is exactly the refusal
            // to call it clean. What was here before — `let _ = ...` under a
            // comment reading "Both are fail-soft — never break the update" — is
            // the §1 red flag verbatim, and it did what §1 predicts: a refused
            // heartbeat (e.g. an unparseable `claims.json`, which
            // `claim::load_or_refuse` correctly declines to act on) was
            // indistinguishable from a successful one at every downstream
            // observation point, so this run's claims silently stopped being
            // refreshed and could be reaped as stale while it was still working
            // (backlog `cd624e4c`).
            //
            // The gate is `releases_claims`, not a local `matches!`. The local
            // one listed `Verified | Failed | Cancelled` and had silently fallen
            // out of step with `Status`'s own notion of terminal: `Discarded` is
            // terminal for `state::gate_reasons`, `state::reconcile_run` and
            // `wt_reconcile`, and was missing here, so a discarded experiment
            // kept its file claims forever.
            // WHICH incomplete outcome moves the exit code, and why the two are
            // NOT treated alike (backlog `9a4fb884`; the implementer of
            // `06eb8aa3` refused to pick a side silently and deferred it, and the
            // user ruled on 2026-09-24). The split is §3's own line, not a new
            // one invented to make two test files agree:
            //
            //   `Failed`       — the file set WAS determined and the registry
            //                    determinately refused the release. The warning
            //                    enumerates every file that stayed held, so this
            //                    is a COMPLETE observation of a failure. Exit
            //                    stays 0: the durable state write stands, and a
            //                    fully-named failure is not being passed off as
            //                    clean — which is exactly what the frozen
            //                    contract at `tests/heartbeat_err_surfaced.rs`
            //                    (`release_files_failure_is_named_on_stderr`)
            //                    asserts, and it keeps asserting it unchanged.
            //   `Undetermined` — the file set could NOT be determined, so no
            //                    release was even attempted. There is no
            //                    observation here, only the absence of one; the
            //                    warning says so in its own words ("This is an
            //                    UNCHECKED result, not a clean one"). §3 governs
            //                    precisely this case, and the exit code is the
            //                    only channel a MACHINE consumer reads: leaving
            //                    it 0 maps "could not check" onto the same value
            //                    as "checked and clean" for every script and for
            //                    the completion gate downstream. That is the
            //                    conflation §3 forbids, so it resolves to the
            //                    restrictive side.
            //
            // Stated plainly because it is the weak point of the split: the
            // frozen contract's OWN rationale ("the durable state write already
            // happened") is symmetric across both classes and is therefore not
            // what distinguishes them. The asymmetry is determinate-vs-
            // undetermined, not severity. The cost is also stated rather than
            // hidden: on the `Undetermined` path a non-zero exit no longer means
            // "the state write failed", so a caller that must know whether the
            // transition landed reads `condukt state show`, not the exit code.
            // The warning itself reports the transition as having stood.
            let mut claim_release_undetermined = false;
            if releases_claims(st) {
                let outcome = release_terminal_task_files(cfg, cwd, &run, &task);
                // The warning is printed for EVERY incomplete outcome — including
                // the one that used to be silent, where the files to release
                // could not be determined at all and the old `if
                // !files.is_empty()` skipped the release with no output.
                if let Some(msg) = outcome.warning(&run, &task) {
                    eprintln!("{msg}");
                }
                claim_release_undetermined =
                    matches!(outcome, TerminalRelease::Undetermined { .. });
            }
            if let Err(e) = claim::heartbeat(cfg, cwd, &run, state::now_secs()) {
                eprintln!(
                    "condukt: claim heartbeat FAILED for run '{run}': {e}\n  consequence: this \
                     run's claims were NOT refreshed, so a session that is still working can have \
                     its claims REAPED AS STALE and its files handed to another session mid-run. \
                     Inspect with `condukt state claims`; refresh explicitly with `condukt state \
                     heartbeat --run {run}`."
                );
            }
            // Deliberately LAST in the arm: the heartbeat upkeep above must still
            // run and still report, so the exit carries the undetermined release
            // (or the un-enqueued merge-hold, backlog 452f3705) without
            // suppressing the other half of the same block.
            if claim_release_undetermined || overlap_hold_missing {
                std::process::exit(1);
            }
        }
        StateAction::Show { run } => {
            let rs = state::RunState::load(cfg, cwd, &run)?;
            println!("{}", serde_json::to_string_pretty(&rs)?);
        }
        StateAction::Probe { run, json } => {
            let report = state::probe_run(cfg, cwd, &run, state::now_secs())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "run {} — {} running task(s), window {}s",
                    report.run_id,
                    report.tasks.len(),
                    report.window_secs
                );
                for t in &report.tasks {
                    let age = t
                        .last_progress_age_secs
                        .map(|a| format!("{a}s"))
                        .unwrap_or_else(|| "unknown".into());
                    let agent = t.agent_id.as_deref().unwrap_or("-");
                    println!(
                        "  {} [{}] verdict={} last_progress={} agent={}",
                        t.task_id,
                        serde_json::to_string(&t.status)
                            .unwrap_or_default()
                            .trim_matches('"'),
                        t.verdict,
                        age,
                        agent
                    );
                    for s in &t.signals {
                        let mark = if s.readable { "ok" } else { "UNREADABLE" };
                        println!("      {} [{}] {}", s.name, mark, s.detail);
                    }
                }
            }
        }
        StateAction::Timings { run, json } => {
            let rs = state::RunState::load(cfg, cwd, &run)?;
            timings::print_timings(&rs, json)?;
        }
        StateAction::Claim { run, session, file } => {
            let files = if file.is_empty() {
                // An unreadable decomposition used to arrive here as an empty
                // list, so `state claim` claimed nothing and exited 0 — "I could
                // not work out what to guard" published as "there is nothing to
                // guard". Refuse instead (CLAUDE.md §3).
                match decomposition_files(cfg, cwd, &run).require() {
                    Required::Determined(f) => f,
                    Required::Blocked(verdict) => bail!(
                        "refusing to claim files for run '{run}': which files it touches could \
                         not be determined — {}. Nothing was claimed, so a concurrent session \
                         can take these files; pass them explicitly with --file to proceed.",
                        undetermined_why(&verdict)
                    ),
                }
            } else {
                file
            };
            let session = session.or_else(session_id_from_env);
            let out = claim::claim_files(
                cfg,
                cwd,
                &run,
                session.as_deref(),
                &files,
                state::now_secs(),
            )?;
            println!("{}", serde_json::to_string_pretty(&out)?);
            if !out.skipped.is_empty() {
                std::process::exit(1);
            }
        }
        StateAction::Release { run, file } => {
            let n = if file.is_empty() {
                claim::release_run(cfg, cwd, &run)?
            } else {
                claim::release_files(cfg, cwd, &run, &file)?
            };
            eprintln!("released {n} claim(s) for run '{run}'");
        }
        StateAction::Heartbeat { run } => {
            let n = claim::heartbeat(cfg, cwd, &run, state::now_secs())?;
            eprintln!("refreshed {n} claim(s) for run '{run}'");
        }
        StateAction::Claims => {
            let live = claim::active_claims(cfg, cwd, state::now_secs())?;
            println!("{}", serde_json::to_string_pretty(&live)?);
        }
        StateAction::ClaimTask {
            run,
            session,
            title,
            hashkey,
            stateless,
        } => {
            let session = session.or_else(session_id_from_env);
            let out = claim::claim_tasks(
                cfg,
                cwd,
                &hashkey,
                &run,
                session.as_deref(),
                state::now_secs(),
                title.as_deref(),
                stateless,
            )?;
            println!("{}", serde_json::to_string_pretty(&out)?);
            if !out.skipped.is_empty() {
                std::process::exit(1);
            }
        }
        StateAction::ReleaseTask {
            run,
            hashkey,
            outcome,
        } => {
            // Record the outcome FIRST (backlog cccc9c43): a release the circuit breaker cannot
            // see would shorten the failure streak, so a failed write releases nothing, loudly.
            let outcome = match outcome {
                Some(ReleaseOutcome::Done) => gatelog::RELEASE_OUTCOME_DONE,
                Some(ReleaseOutcome::Failed) => gatelog::RELEASE_OUTCOME_FAILED,
                Some(ReleaseOutcome::Excluded) => gatelog::RELEASE_OUTCOME_EXCLUDED,
                None => gatelog::RELEASE_OUTCOME_UNSPECIFIED,
            };
            let dir = state::run_dir(cfg, cwd, &run)?;
            let now = state::now_secs();
            for hk in &hashkey {
                let rec = gatelog::ReleaseRecord {
                    hashkey: hk.clone(),
                    outcome: outcome.to_string(),
                    released_at: now,
                };
                gatelog::append_release(&dir, &run, &rec).with_context(|| {
                    format!(
                        "recording the outcome of {hk} for run '{run}' failed; nothing released"
                    )
                })?;
            }
            let out = claim::release_tasks(cfg, cwd, &run, &hashkey)?;
            eprintln!(
                "released {} task claim(s) for run '{run}' (outcome: {outcome})",
                out.released
            );
            if !out.held_by_other.is_empty() {
                for (hk, holder) in &out.held_by_other {
                    eprintln!(
                        "condukt state release-task: NOT released {hk}: held by run '{holder}', not '{run}'"
                    );
                }
                std::process::exit(1);
            }
        }
        StateAction::IsClaimed { hashkey } => {
            // Exit codes are the contract: 0 = claimed, 1 = NOT claimed (stdout
            // carries `"claimed": false`), 3 = the claim registry could not be
            // read, so the answer is UNDETERMINED. An unreadable registry must
            // never share exit 1 with "free" — callers (backlog add, flow) gate
            // on it. Nothing is printed on stdout in the undetermined case.
            let live = match claim::active_claims(cfg, cwd, state::now_secs()) {
                Ok(live) => live,
                Err(e) => {
                    eprintln!("condukt state is-claimed: cannot determine claim state: {e:#}");
                    std::process::exit(3);
                }
            };
            let holder = live.task_claims.get(&hashkey);
            let claimed = holder.is_some();
            let out = serde_json::json!({
                "hashkey": hashkey,
                "claimed": claimed,
                "holder_run": holder.map(|c| c.run_id.clone()),
            });
            println!("{}", serde_json::to_string_pretty(&out)?);
            if !claimed {
                std::process::exit(1);
            }
        }
        StateAction::ExecutionState => {
            let entries = claim::write_execution_state(cfg, cwd, state::now_secs())?;
            println!("{}", serde_json::to_string_pretty(&entries)?);
        }
        StateAction::RecordRun {
            run,
            all,
            stop_hook,
        } => {
            if stop_hook {
                let notes = RecordNotes::log(cfg.state_dir.join("record-run-failures.log"));
                if let Err(e) = record_runs(cfg, cwd, run, all, &notes) {
                    notes.note(&format!("condukt: record-run failed: {e:#}"));
                }
            } else {
                record_runs(cfg, cwd, run, all, &RecordNotes::Stderr)?;
            }
        }
        StateAction::Gate { run } => {
            let rs = state::RunState::load(cfg, cwd, &run)?;
            let reasons = state::gate_reasons(cfg, cwd, &rs);
            if reasons.is_empty() {
                eprintln!("gate PASS: run '{run}' complete");
            } else {
                eprintln!("gate FAIL ({} reason(s)):", reasons.len());
                for r in &reasons {
                    eprintln!("  - {r}");
                }
                std::process::exit(1);
            }
        }
        StateAction::Reconcile { run, dry_run } => {
            let rs = state::RunState::load(cfg, cwd, &run)?;
            // §4.6c: before any auto-verify, check whether another run_id already
            // completed one of this run's hashkeys after we claimed it. If so, we
            // neither auto-merge nor auto-discard — the choice of which
            // implementation to keep needs a human (fail-closed, exit 2/escalate).
            let dups = state::detect_duplicate_completions(cfg, cwd, &rs)?;
            if !dups.is_empty() {
                let payload = serde_json::json!({ "duplicate_completion": dups });
                println!("{}", serde_json::to_string(&payload)?);
                eprintln!(
                    "reconcile: {} cross-run duplicate completion(s) detected — escalating to human (no auto-merge/discard)",
                    dups.len()
                );
                std::process::exit(2);
            }
            let (updated, changes) = state::reconcile_run(cfg, cwd, rs, &cfg.default_branch)?;
            if changes.is_empty() {
                eprintln!("reconcile: nothing to change for run '{run}'");
            } else {
                for c in &changes {
                    if c.old_status == c.new_status {
                        eprintln!(
                            "  [{}]  {} (status unchanged: {:?})",
                            c.task_id, c.reason, c.old_status
                        );
                    } else {
                        eprintln!(
                            "  [{}]  {:?} → {:?}  ({})",
                            c.task_id, c.old_status, c.new_status, c.reason
                        );
                    }
                }
                if dry_run {
                    eprintln!("dry-run: {} change(s) would be applied", changes.len());
                } else {
                    updated.save(cfg, cwd)?;
                    let (done, total) = updated.counts();
                    eprintln!(
                        "reconcile: applied {} change(s) — run '{run}': {done}/{total} verified",
                        changes.len()
                    );
                    // Claim hand-back (backlog `06eb8aa3`): reconcile drives
                    // tasks to `Verified`/`Cancelled`/`Discarded` — terminal
                    // statuses the completion gate accepts — and used to leave
                    // every one of their file claims held. That is how a run
                    // reported 3/3 verified with `state gate` PASS while still
                    // sitting on 13 files. Same shared helper the `state set`
                    // path uses, so the two cannot drift apart again.
                    //
                    // Unlike `state set`, this path has NO frozen exit-code
                    // contract, so an incomplete hand-back is a FAILURE of the
                    // command: it is named AND the exit code is non-zero, so a
                    // caller can tell a released run from a stranded one.
                    let mut handed_back = 0usize;
                    let mut stranded = Vec::new();
                    for c in &changes {
                        if c.old_status == c.new_status || !releases_claims(c.new_status) {
                            continue;
                        }
                        let outcome = release_terminal_task_files(cfg, cwd, &run, &c.task_id);
                        if let TerminalRelease::Released(n) = &outcome {
                            handed_back += *n;
                        } else if let Some(msg) = outcome.warning(&run, &c.task_id) {
                            stranded.push(msg);
                        }
                    }
                    if handed_back > 0 {
                        eprintln!(
                            "reconcile: handed back {handed_back} file claim(s) from task(s) \
                             that reached a terminal status"
                        );
                    }
                    if !stranded.is_empty() {
                        for msg in &stranded {
                            eprintln!("{msg}");
                        }
                        eprintln!(
                            "reconcile: {} task(s) reached a terminal status but their file \
                             claims were NOT handed back (see above) — exiting non-zero so this \
                             is not mistaken for a completed run",
                            stranded.len()
                        );
                        std::process::exit(1);
                    }
                }
            }
        }
        StateAction::List => {
            let now = state::now_secs();
            for rs in state::open_runs(cfg, cwd)? {
                let (done, total) = rs.counts();
                let paused_tag = if rs.paused { " [paused]" } else { "" };
                let fresh_tag = match state::run_freshness(cfg, cwd, &rs, now) {
                    state::RunFreshness::Live => String::new(),
                    state::RunFreshness::Stale(age) => {
                        format!(" [stale {}d no owner]", age / 86_400)
                    }
                    state::RunFreshness::Undetermined => " [age-undetermined]".to_string(),
                };
                let label_tag = rs
                    .terminal_label
                    .as_deref()
                    .map(|l| format!(" @{l}"))
                    .unwrap_or_default();
                println!(
                    "{}\t{}/{}\t{}{}{}{}",
                    rs.run_id, done, total, rs.goal, paused_tag, label_tag, fresh_tag
                );
            }
        }
        StateAction::Stats => {
            let all = state::compute_stats(cfg, cwd)?;
            if all.is_empty() {
                eprintln!("no runs found");
                return Ok(());
            }
            let total_runs = all.len();
            let complete = all.iter().filter(|s| s.is_complete).count();
            let rate = (complete * 100).checked_div(total_runs).unwrap_or(0);
            eprintln!("condukt stats: {complete}/{total_runs} complete ({rate}%)\n");
            // Header
            println!("{:<32}  {:>6}  {:>6}  goal", "run_id", "done", "total");
            println!("{}", "-".repeat(72));
            for s in &all {
                let marker = if s.is_complete { "✓" } else { " " };
                let goal_short = truncate_chars(&s.goal, 30);
                println!(
                    "{marker} {:<30}  {:>6}  {:>6}  {}",
                    s.run_id, s.verified, s.total, goal_short
                );
            }
            // Task status distribution across all runs.
            let mut totals: std::collections::HashMap<String, usize> = Default::default();
            for s in &all {
                for (k, v) in &s.status_counts {
                    *totals.entry(k.clone()).or_insert(0) += v;
                }
            }
            println!("\ntask status distribution (all runs):");
            let mut pairs: Vec<_> = totals.into_iter().collect();
            pairs.sort_by_key(|b| std::cmp::Reverse(b.1));
            for (k, v) in pairs {
                println!("  {k}: {v}");
            }
        }
        StateAction::ResumeContext { run } => {
            let rs = state::RunState::load(cfg, cwd, &run)?;
            let dec_raw = state::load_decomposition(cfg, cwd, &run)?;
            let dec: model::Decomposition =
                serde_json::from_str(&dec_raw).context("parsing saved decomposition")?;
            // Build a map from task id → full decomposition task.
            let dec_map: std::collections::HashMap<_, _> =
                dec.tasks.iter().map(|t| (t.id.clone(), t)).collect();

            let mut pending = Vec::new();
            let mut failed = Vec::new();
            let mut needs_verification = Vec::new();
            let mut verified_count = 0usize;

            for ts in &rs.tasks {
                let base = dec_map
                    .get(&ts.id)
                    .map(|t| serde_json::to_value(t).unwrap_or_default());
                let entry = serde_json::json!({
                    "id": ts.id,
                    "status": format!("{:?}", ts.status).to_lowercase(),
                    "worktree": ts.worktree,
                    "branch": ts.branch,
                    "task": base,
                });
                match ts.status {
                    state::Status::Pending | state::Status::Running => pending.push(entry),
                    state::Status::Failed => failed.push(entry),
                    state::Status::Done => needs_verification.push(entry),
                    state::Status::Verified
                    | state::Status::Cancelled
                    | state::Status::Discarded => verified_count += 1,
                }
            }

            let out = serde_json::json!({
                "run_id": rs.run_id,
                "goal": rs.goal,
                "verified_count": verified_count,
                "total_count": rs.tasks.len(),
                "pending_tasks": pending,
                "failed_tasks": failed,
                "needs_verification": needs_verification,
            });
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        StateAction::Test { run } => {
            let rs = state::RunState::load(cfg, cwd, &run)?;
            state::run_tests(cfg, cwd, &rs)?;
        }
        StateAction::Abandon {
            run,
            task,
            all_stuck,
            force,
        } => {
            let mut rs = state::RunState::load(cfg, cwd, &run)?;
            // Running tasks whose staleness could not be determined. Only the bulk
            // scan produces these; the explicit `--task` arm never exits 3.
            let mut undetermined: Vec<state::UndeterminedTask> = Vec::new();
            // Whether any is a failure to OBSERVE (not an observation still in
            // progress) — the only thing that makes the scan non-clean.
            let mut unobservable_present = false;
            let ids: Vec<String> = if let Some(task_id) = task {
                let t = rs
                    .tasks
                    .iter()
                    .find(|t| t.id == task_id)
                    .ok_or_else(|| anyhow!("no task '{task_id}' in run '{run}'"))?;
                if t.status != state::Status::Running && t.status != state::Status::Failed {
                    bail!(
                        "task '{task_id}' has status {:?}; only running/failed tasks can be abandoned",
                        t.status
                    );
                }
                abandon_gate::check_explicit(cfg, cwd, &run, t, force.as_deref())?;
                vec![task_id]
            } else if all_stuck {
                // Bulk path: TTL-staleness alone does NOT authorise a reset —
                // `scan_stuck` also requires a confirmed `Known(Stalled)` progress
                // verdict per task AND a worktree observed clean, because a reset
                // clears the task's worktree reference and re-dispatches a second
                // worker, which would orphan any uncommitted work there. A task held
                // back by the dirty veto is named on stderr by the scan — so a shorter
                // list here is never the only trace of a check that could not run.
                // The explicit `--task` arm (human override, gated only on the
                // worker transcript) reclaims a worker that died mid-edit.
                //
                // The scan is tri-valued: what it could NOT determine is carried
                // out separately instead of being folded into "healthy", because
                // a silent list is read downstream as "all clear" (CLAUDE.md §1/§3).
                let scan = state::scan_stuck(cfg, cwd, &rs, cfg.stuck_ttl_secs, state::now_secs());
                unobservable_present = scan.has_unobservable();
                undetermined = scan.undetermined;
                scan.stuck
            } else {
                bail!("specify --task <id> or --all-stuck");
            };

            if ids.is_empty() {
                if undetermined.is_empty() {
                    eprintln!("nothing to abandon");
                } else if unobservable_present {
                    eprintln!(
                        "nothing to abandon, and the scan was NOT clean — see the undetermined task(s) below"
                    );
                } else {
                    eprintln!(
                        "nothing to abandon yet — the observation below is INCOMPLETE, not clean; re-run this command to finish it"
                    );
                }
            } else {
                for id in &ids {
                    let t = rs
                        .tasks
                        .iter_mut()
                        .find(|t| t.id == *id)
                        .ok_or_else(|| anyhow!("task '{id}' not found in run '{run}'"))?;
                    t.status = state::Status::Pending;
                    t.worktree = None;
                    t.branch = None;
                    t.updated_at = None;
                }
                rs.save(cfg, cwd)?;
                eprintln!("abandoned {} task(s): {}", ids.len(), ids.join(", "));
            }

            // Report what could NOT be determined, AFTER the abandon above (a
            // confirmed-stuck task is recovered even when another is undetermined)
            // and whatever the exit code: BOTH classes are printed, because the
            // silence is the defect; only the class decides whether it is clean.
            let unobservable: Vec<&state::UndeterminedTask> = undetermined
                .iter()
                .filter(|u| u.class == state::Undetermination::Unobservable)
                .collect();
            let awaiting: Vec<&state::UndeterminedTask> = undetermined
                .iter()
                .filter(|u| u.class == state::Undetermination::AwaitingSample)
                .collect();
            if !unobservable.is_empty() {
                eprintln!(
                    "{} task(s) UNDETERMINED (unobservable): an observation the verdict needs could not be read — a durable progress signal, or a stalled task's worktree dirtiness for the uncommitted-work veto (each task's reason names which) — neither stuck nor healthy, and must not be read as clean:",
                    unobservable.len()
                );
                for u in &unobservable {
                    eprintln!(
                        "  undetermined [{}]: {} — {}",
                        u.class.label(),
                        u.id,
                        u.reason
                    );
                }
            }
            if !awaiting.is_empty() {
                eprintln!(
                    "{} task(s) UNDETERMINED (awaiting-sample): every signal read cleanly but the multi-sample observation is INCOMPLETE — their liveness is unknown right now, which is not the same as fine; re-run this command to complete the observation:",
                    awaiting.len()
                );
                for u in &awaiting {
                    eprintln!(
                        "  undetermined [{}]: {} — {}",
                        u.class.label(),
                        u.id,
                        u.reason
                    );
                }
            }
            if !unobservable.is_empty() {
                std::process::exit(3);
            }
        }
        StateAction::Pause { run } => {
            state::pause_run(cfg, cwd, &run)?;
        }
        StateAction::Resume { run } => {
            state::resume_run(cfg, cwd, &run)?;
        }
        StateAction::ListTasks => {
            let tasks = state::list_cancellable_tasks(cfg, cwd)?;
            println!("{}", serde_json::to_string_pretty(&tasks)?);
        }
        StateAction::Cancel { run, task } => {
            let mut rs = state::RunState::load(cfg, cwd, &run)?;
            let t = rs
                .tasks
                .iter_mut()
                .find(|t| t.id == task)
                .ok_or_else(|| anyhow!("no task '{task}' in run '{run}'"))?;
            state::ensure_cancellable(&task, t.status)?;
            if t.status == state::Status::Cancelled {
                eprintln!("task '{task}' is already cancelled");
                return Ok(());
            }
            let was_running = t.status == state::Status::Running;
            let old_status = t.status;
            t.status = state::Status::Cancelled;
            t.worktree = None;
            t.branch = None;
            t.updated_at = Some(state::now_secs());
            rs.save(cfg, cwd)?;
            if was_running {
                eprintln!(
                    "cancelled task '{task}' (was running — in-flight worker may still \
                     complete; stop it manually if needed)"
                );
            } else {
                eprintln!("cancelled task '{task}' (was {:?})", old_status);
            }
            let (done, total) = rs.counts();
            eprintln!("run '{run}': {done}/{total} done");
            // Claim hand-back (backlog `06eb8aa3`): `Cancelled` is terminal —
            // it is exactly one of the statuses the `state set` path releases on
            // — but reaching it through THIS handler released nothing. Same
            // shared helper, so the two routes to the same status behave the
            // same. No frozen exit-code contract here, so an incomplete
            // hand-back is named AND exits non-zero.
            let outcome = release_terminal_task_files(cfg, cwd, &run, &task);
            if let TerminalRelease::Released(n) = &outcome {
                if *n > 0 {
                    eprintln!("condukt: handed back {n} file claim(s) held by task '{task}'");
                }
            } else if let Some(msg) = outcome.warning(&run, &task) {
                eprintln!("{msg}");
                std::process::exit(1);
            }
        }
        StateAction::CheckCriteria { run, task } => {
            let rs = state::RunState::load(cfg, cwd, &run)?;
            let dec_raw = state::load_decomposition(cfg, cwd, &run)?;
            let dec: model::Decomposition = serde_json::from_str(&dec_raw)?;
            let t = dec
                .tasks
                .iter()
                .find(|t| t.id == task)
                .ok_or_else(|| anyhow!("no task '{task}' in run '{run}'"))?;
            let Some(dc) = &t.done_criteria else {
                // No criteria to check → nothing mechanical, verifier still runs.
                println!("{{\"mechanical\":false,\"behavioral\":false,\"skip_verifier\":false}}");
                return Ok(());
            };
            let cls = verify::classify_criteria(dc, t.is_behavioral, t.mechanical_check.as_ref());
            // The task's tree. With no recorded worktree there is no tree to
            // run the command in: the caller's cwd is NOT the task's tree, so
            // running there would report on unrelated code as if it were the
            // task's (backlog 834ccf88). Refuse whenever a command would run;
            // when none would, no tree is an input to the output.
            let run_dir = match rs
                .tasks
                .iter()
                .find(|s| s.id == task)
                .and_then(|s| s.worktree.as_deref())
            {
                Some(w) => Some(PathBuf::from(w)),
                None if cls.mechanical_cmd.is_some() => bail!(
                    "refusing to check criteria for task '{task}' in run '{run}': the task has \
                     no recorded worktree, so which tree to run its mechanical check in cannot \
                     be determined (not running it in the caller's cwd). Record the task's \
                     worktree with `condukt state set --worktree <path>`"
                ),
                None => None,
            };

            // Behavioral (or non-runnable) criteria: the LLM verifier MUST run.
            // Any embedded command is run only to attach evidence — never to
            // skip the verifier, and never to fail this gate.
            if !cls.skip_eligible {
                // `mechanical_cmd` Some ⇒ `run_dir` Some (refused above).
                let evidence =
                    cls.mechanical_cmd
                        .as_ref()
                        .zip(run_dir.as_deref())
                        .map(|(cmd, dir)| {
                            let (passed, output) = run_mechanical(cmd, dir);
                            serde_json::json!({ "cmd": cmd, "passed": passed, "output": output })
                        });
                // `passed` mirrors the evidence run's exit verdict at top level
                // so a consumer reading `passed` and `skip_verifier` together
                // sees (true, false): ran green, verifier still required. It is
                // absent (not false, not true) when no command ran.
                let passed = evidence.as_ref().and_then(|e| e["passed"].as_bool());
                let mut out = serde_json::json!({
                    "mechanical": cls.mechanical_cmd.is_some(),
                    "behavioral": cls.behavioral,
                    "skip_verifier": false,
                    "coverage": cls.coverage.as_json(),
                    "evidence": evidence,
                });
                if let Some(p) = passed {
                    out["passed"] = serde_json::json!(p);
                }
                println!("{}", serde_json::to_string(&out)?);
                return Ok(());
            }

            // Purely mechanical criteria: the verifier may be skipped iff the
            // command passes. A failing mechanical check fails this gate. If the
            // skip_eligible invariant is ever violated (no command), this fails
            // soft to skip_verifier:false rather than panicking an unattended run.
            //
            // Pass cache (backlog ebb0e1b5): a command that already PASSED with
            // the exact same argv on the same worktree content is not re-run;
            // the verdict is identical to a real pass and the JSON carries
            // `"cache_hit": true`. Any key/store failure is a miss (runs).
            let store = pass_cache::store_dir(&cfg.state_dir);
            let mut cache_hit = false;
            let (mut out, gate_failed) = verify::mechanical_skip_verdict(&cls, |cmd| {
                // Unreachable (a command ⇒ a recorded worktree, refused above);
                // if ever reached, fail the gate rather than run elsewhere.
                let Some(dir) = run_dir.as_deref() else {
                    return (
                        false,
                        "no recorded task worktree; mechanical check not run".to_string(),
                    );
                };
                let (passed, output, hit) =
                    pass_cache::run_cached(&store, cmd, dir, run_mechanical);
                cache_hit = hit;
                (passed, output)
            });
            if cache_hit {
                out["cache_hit"] = serde_json::json!(true);
                eprintln!(
                    "condukt: pass-cache HIT for task '{task}': mechanical command not \
                     re-executed (same argv, unchanged worktree content)"
                );
            }
            println!("{}", serde_json::to_string(&out)?);
            if gate_failed {
                std::process::exit(1);
            }
        }
        StateAction::CheckOracle { run, task } => {
            let rs = state::RunState::load(cfg, cwd, &run)?;
            let dec_raw = state::load_decomposition(cfg, cwd, &run)?;
            let dec: model::Decomposition = serde_json::from_str(&dec_raw)?;
            let t = dec
                .tasks
                .iter()
                .find(|t| t.id == task)
                .ok_or_else(|| anyhow!("no task '{task}' in run '{run}'"))?;
            // The recorded worktree, else (after teardown) the durable archive
            // (backlog ea6547c9); with neither, refuse — never the caller's
            // cwd (backlog 834ccf88). A non-fix/feature task's verdict reads
            // no tree (`check_oracle` returns `required:false` up front).
            let run_dir = if t.requires_fp_oracle() {
                let recorded = rs
                    .tasks
                    .iter()
                    .find(|s| s.id == task)
                    .and_then(|s| s.worktree.as_deref());
                proof_archive::task_oracle_dir(cfg, cwd, &run, &task, recorded.map(Path::new))
                    .with_context(|| format!("refusing to check the oracle for task '{task}'"))?
            } else {
                PathBuf::new()
            };
            let out = oracle::check_oracle(
                t.requires_fp_oracle(),
                t.reproduction_tests.as_deref(),
                &task,
                &run_dir,
            );
            println!("{}", serde_json::to_string(&out)?);
        }
        StateAction::VerifierModel { worker, suggested } => {
            let chosen = verify::resolve_verifier_model(&worker, suggested.as_deref());
            // Invariant guard: never emit a verifier model equal to the worker.
            debug_assert!(!verify::same_model(&chosen, &worker));
            println!("{chosen}");
        }
        StateAction::SkepticModel { worker, index } => {
            let chosen = verify::resolve_skeptic_model(&worker, index);
            // Invariant guard: never emit a skeptic model equal to the worker.
            debug_assert!(!verify::same_model(&chosen, &worker));
            println!("{chosen}");
        }
        StateAction::AutonomyCheck { explain } => {
            // Shared predicate (see `policy_is_autonomous`): delegate to the
            // central policy engine instead of reading the raw bool. This
            // preserves the existing stdout bytes + exit contract exactly.
            // `cfg.autonomous` already carries the shared switch (Config::load
            // layers it between config.toml and the env), and any warning about
            // an unreadable switch file was printed to stderr there.
            let autonomous = policy_is_autonomous(cfg);
            if explain {
                // The deciding layer lives HERE and only here: adding it to the
                // plain form would redden the frozen oracle that pins those bytes.
                println!(
                    "{{\"autonomous\":{autonomous},\"source\":\"{}\"}}",
                    cfg.autonomy_source.as_str()
                );
            } else {
                println!("{{\"autonomous\":{autonomous}}}");
            }
            if !autonomous {
                std::process::exit(1);
            }
        }
        StateAction::AutonomySet { mode } => {
            let mode: harness_core::autonomy::AutonomyMode = mode.into();
            harness_core::autonomy::write(cwd, mode)
                .context("writing the shared autonomy switch")?;
            let path = match harness_core::autonomy::switch_path(cwd) {
                Determination::Known(p) => p.display().to_string(),
                // `write` just succeeded, so this cannot be reached; if it ever
                // is, say so rather than printing a path we did not resolve.
                Determination::Undetermined(why) => bail!("{why}"),
            };
            println!(
                "{}",
                serde_json::json!({ "mode": mode.as_str(), "path": path })
            );
        }
        StateAction::AutonomyPath => {
            match harness_core::autonomy::switch_path(cwd) {
                Determination::Known(path) => println!(
                    "{}",
                    serde_json::json!({
                        "path": path.display().to_string(),
                        "source": cfg.autonomy_source.as_str(),
                    })
                ),
                // No path could be resolved, so there is no path to print. Fail
                // loudly instead of emitting a guess (CLAUDE.md §3).
                Determination::Undetermined(why) => bail!("{why}"),
            }
        }
        StateAction::Checkpoint { run, label } => {
            let rs = state::RunState::load(cfg, cwd, &run)?;
            let dir = checkpoint_project_dir(cfg, cwd, &run)?;
            let shas = capture_branch_shas(cwd, &rs);
            let seq = checkpoint::write_checkpoint(
                &dir,
                &run,
                &rs,
                label.as_deref().unwrap_or(""),
                shas,
            )?;
            println!("{seq}");
            eprintln!("checkpoint {seq} recorded for run '{run}'");
        }
        StateAction::Rollback { run, to } => {
            let dir = checkpoint_project_dir(cfg, cwd, &run)?;
            let cp = match to {
                Some(seq) => checkpoint::checkpoint_at(&dir, &run, seq),
                None => checkpoint::latest_checkpoint(&dir, &run),
            };
            let Some(cp) = cp else {
                bail!("no checkpoint to roll back to for run '{run}'");
            };
            restore_checkpoint(cfg, cwd, &dir, &run, &cp, checkpoint::JournalKind::Rollback);
            let depth = checkpoint::load_journal(&dir, &run).len();
            println!("{}", cp.seq);
            eprintln!(
                "rolled run '{run}' back to checkpoint {} ({depth} journal events)",
                cp.seq
            );
        }
        StateAction::WorktreeModeCheck => {
            let retired = config::retired_single_worktree_sources();
            if !retired.is_empty() {
                eprintln!(
                    "condukt: the `single_worktree` setting ({}) is retired (user ruling \
                     2026-10-03, backlog 5e5cf0a9) and ignored: every task runs in its own worktree",
                    retired.join(", ")
                );
            }
            println!("{{\"single_worktree\":false}}");
            std::process::exit(1);
        }
    }
    Ok(())
}

/// The durable per-project state dir for a run's checkpoints/journal — the same
/// dir the run-state and decomposition live in (derived via the public
/// `decomposition_path` so we need no new state.rs API).
/// Shared autonomy predicate consumed by BOTH `state autonomy-check` and `gate
/// check`: delegate to the central policy engine rather than reading the raw
/// `cfg.autonomous` bool. The autonomous flag supplies confidence on a routine
/// (medium risk, medium reversibility) gate — an `Auto` verdict means
/// autonomous; anything else (Escalate) keeps the human in the loop. Factoring
/// it here guarantees the two subcommands stay in lockstep (non-autonomous mode
/// always yields `false`, so every gated task still escalates as today).
pub(crate) fn policy_is_autonomous(cfg: &Config) -> bool {
    let confidence = if cfg.autonomous {
        policy::Level::High
    } else {
        policy::Level::Low
    };
    policy::decide(policy::Level::Medium, policy::Level::Medium, confidence)
        == policy::Decision::Auto
}

/// The dir a run's checkpoints and checkpoint journal live in: the run's own
/// dir ([`state::run_dir`] — canonical, or the legacy per-checkout dir a
/// pre-`43393ce2` run still lives in). `Err` when the main worktree root
/// cannot be determined; there is no fallback dir.
fn checkpoint_project_dir(cfg: &Config, cwd: &Path, run_id: &str) -> Result<PathBuf> {
    state::run_dir(cfg, cwd, run_id)
}

/// The owning Claude session id from the environment, if set — recorded on
/// claims so `state claims` can attribute a lease to a session.
fn session_id_from_env() -> Option<String> {
    std::env::var("CLAUDE_CODE_SESSION_ID")
        .ok()
        .filter(|s| !s.is_empty())
}

/// `Ok` only when `$CLAUDE_CODE_SESSION_ID` names a session whose `condukt
/// testscope` hook left its marker (see `testscope::write_session_marker`).
/// Every other shape — no session id, no ledger location, no marker, or a
/// marker whose existence cannot be told — is an `Err` (CLAUDE.md §3).
fn ensure_testscope_session() -> Result<()> {
    const RESTART: &str = "the testscope hook is not loaded in this session \
         (この session では testscope hook が読み込まれていない); restart the session \
         (session を再起動すること) so the hook is active, then retry";
    let Some(sid) = session_id_from_env() else {
        bail!(
            "refusing `state set --status running`: CLAUDE_CODE_SESSION_ID is unset, so \
             this session's testscope hook cannot be confirmed: {RESTART}"
        );
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let Some(ledger) = testscope::ledger_path(home.as_deref()) else {
        bail!(
            "refusing `state set --status running`: HOME is unset, so the testscope session \
             marker has no location; {RESTART}"
        );
    };
    match testscope::session_marker_present(&ledger, &sid) {
        Ok(true) => Ok(()),
        Ok(false) => bail!(
            "refusing `state set --status running` for session '{sid}': no testscope session \
             marker under {}; {RESTART}",
            ledger
                .parent()
                .map(|p| p.join("sessions").display().to_string())
                .unwrap_or_else(|| ledger.display().to_string())
        ),
        Err(e) => {
            bail!("refusing `state set --status running` for session '{sid}': {e}; {RESTART}")
        }
    }
}

/// Is this status *finished* work, so the task's file claims must go back?
///
/// Exhaustive with no wildcard on purpose, and deliberately identical to
/// [`wt_reconcile`]'s `is_terminal`: `Discarded` is terminal for the completion
/// gate (`state::gate_reasons`), for `state::reconcile_run` and for
/// `wt_reconcile`, and it used to be missing from the one `matches!` that
/// released claims — so a discarded experiment kept its files forever. A new
/// [`state::Status`] variant must be classified here explicitly; guessing either
/// way strands claims or hands a live task's files to another session.
fn releases_claims(status: state::Status) -> bool {
    match status {
        state::Status::Pending | state::Status::Running | state::Status::Done => false,
        state::Status::Failed | state::Status::Verified => true,
        state::Status::Cancelled | state::Status::Discarded => true,
    }
}

/// The outcome of handing one terminal task's file claims back to the registry.
///
/// Three answers, not two. `Released` is the only one that means the hand-back
/// completed; the other two are the ways it did not, kept distinguishable so no
/// caller can read "I could not do it" as "there was nothing to do".
#[derive(Debug)]
enum TerminalRelease {
    /// The task's files were determined AND the registry accepted the release.
    /// The count is how many claims were removed; `0` is the honest, quiet
    /// answer for a task that legitimately touches no files.
    Released(usize),
    /// WHICH files this task holds could not be determined, so NOTHING was
    /// released. `still_held` is what the registry says this run is sitting on,
    /// so the operator is told concretely what is stranded.
    Undetermined {
        why: String,
        still_held: Determination<Vec<String>>,
    },
    /// The files were known, but the registry refused or failed the release.
    Failed { files: Vec<String>, err: String },
}

impl TerminalRelease {
    /// The operator-facing warning, or `None` when — and only when — the
    /// hand-back completed. Callers with no frozen exit-code contract turn a
    /// `Some` into a non-zero exit; `state set`, which has one, turns only the
    /// `Undetermined` variant into a non-zero exit and keeps `Failed` at 0 (the
    /// reasoning is at its call site, and backlog `9a4fb884` records the ruling).
    ///
    /// Every incomplete variant names the failing step ("claim release"), the
    /// run, the task, the underlying cause and the CONSEQUENCE (the files stay
    /// claimed and block other sessions) — the shape
    /// `tests/heartbeat_err_surfaced.rs` pins for the `state set` path.
    fn warning(&self, run_id: &str, task_id: &str) -> Option<String> {
        match self {
            TerminalRelease::Released(_) => None,
            TerminalRelease::Undetermined { why, still_held } => {
                let held = match still_held {
                    Determination::Known(f) if f.is_empty() => {
                        "  (the claim registry currently records no files held by this run)"
                            .to_string()
                    }
                    Determination::Known(f) => {
                        format!("  still held by run '{run_id}': {}", f.join(", "))
                    }
                    Determination::Undetermined(e) => format!(
                        "  what run '{run_id}' still holds could not be read either: {}",
                        e.as_str()
                    ),
                };
                Some(format!(
                    "condukt: claim release NOT PERFORMED for run '{run_id}' (task \
                     '{task_id}'): which files this task holds could not be determined — \
                     {why}\n  consequence: NO file claims were released for this terminal \
                     task, so they stay claimed and BLOCK other sessions from taking them \
                     until they age out through the stale-claim TTL. This is an UNCHECKED \
                     result, not a clean one — 'cannot determine which files to release' is \
                     not 'there is nothing to release'. Inspect with `condukt state claims`; \
                     release explicitly with `condukt state release --run {run_id}`.\n{held}"
                ))
            }
            TerminalRelease::Failed { files, err } => Some(format!(
                "condukt: claim release FAILED for run '{run_id}' (task '{task_id}'): \
                 {err}\n  consequence: this terminal task's file claims were NOT released, \
                 so those files stay claimed and BLOCK other sessions from taking them \
                 until the claim ages out through the stale-claim TTL. Inspect with \
                 `condukt state claims`; release explicitly with `condukt state release \
                 --run {run_id}`.\n  files that stayed held: {}",
                files.join(", ")
            )),
        }
    }
}

/// The files the claim registry currently records as held by `run_id`.
///
/// Only used to NAME what stays stranded when a hand-back cannot be completed,
/// so an unreadable registry is its own answer rather than an empty list.
fn run_held_files(cfg: &Config, cwd: &Path, run_id: &str) -> Determination<Vec<String>> {
    match claim::active_claims(cfg, cwd, state::now_secs()) {
        Ok(reg) => {
            let mut held: Vec<String> = reg
                .files
                .iter()
                .filter(|(_, c)| c.run_id == run_id)
                .map(|(k, _)| k.clone())
                .collect();
            held.sort();
            Determination::known(held)
        }
        Err(e) => Determination::undetermined(format!("the claim registry could not be read: {e}")),
    }
}

/// THE single hand-back path for a task that has reached a terminal status.
///
/// Every route to a terminal status goes through this one function — `state
/// set`, `state reconcile`, `state cancel` and `worktree discard` — so they
/// cannot drift apart again. Before this existed, exactly one of the four (the
/// `state set` handler) released anything, and it did so through an inline block
/// whose `matches!` gate had already fallen out of step with `Status`'s own
/// notion of terminal (backlog `06eb8aa3`: 3/3 verified, gate PASS, 13 files
/// still held and released by hand).
///
/// It deliberately does NOT decide the exit code — the callers do, because they
/// do not agree on one. `reconcile` / `cancel` / `discard` have no frozen
/// contract and treat ANY incomplete hand-back as a failure of the command.
/// `state set` has one (`tests/heartbeat_err_surfaced.rs`: the durable state
/// write already stands) and splits on the variant: `Failed` — a complete
/// observation of a determinate failure, every stranded file named — keeps exit
/// 0, while `Undetermined` — no observation at all — exits non-zero, because the
/// exit code is the only channel a machine consumer reads and §3 forbids mapping
/// "could not check" onto the value that means "checked and clean". The full
/// argument, including what the split costs, is at the `state set` call site;
/// backlog `9a4fb884` records that this was a human ruling, not an inference.
fn release_terminal_task_files(
    cfg: &Config,
    cwd: &Path,
    run_id: &str,
    task_id: &str,
) -> TerminalRelease {
    let files = match task_files(cfg, cwd, run_id, task_id).require() {
        Required::Determined(f) => f,
        Required::Blocked(verdict) => {
            return TerminalRelease::Undetermined {
                why: undetermined_why(&verdict),
                still_held: run_held_files(cfg, cwd, run_id),
            }
        }
    };
    if files.is_empty() {
        // Genuinely nothing to hand back. This is the ONLY quiet non-release,
        // and it is reachable only from a `Known` observation.
        return TerminalRelease::Released(0);
    }
    match claim::release_files(cfg, cwd, run_id, &files) {
        Ok(n) => TerminalRelease::Released(n),
        Err(e) => TerminalRelease::Failed {
            files,
            err: format!("{e}"),
        },
    }
}

/// The reason carried by a `Required::Blocked` give-up, for operator-facing
/// messages. An [`harness_core::verdict::Undet`] always carries a reason (the
/// type has no reason-less form), so this is never a blank.
fn undetermined_why(verdict: &harness_core::verdict::Undet) -> String {
    verdict.as_str().to_string()
}

/// Load and parse a run's decomposition, keeping "could not read it" distinct
/// from anything it might legitimately contain.
///
/// Both file-set readers below go through this, so there is exactly one place
/// that decides what an unreadable or unparseable decomposition means.
fn load_parsed_decomposition(
    cfg: &Config,
    cwd: &Path,
    run_id: &str,
) -> Determination<model::Decomposition> {
    let raw = match state::load_decomposition(cfg, cwd, run_id) {
        Ok(raw) => raw,
        Err(e) => {
            return Determination::undetermined(format!(
                "the decomposition for run '{run_id}' could not be loaded: {e}"
            ))
        }
    };
    match serde_json::from_str::<model::Decomposition>(&raw) {
        Ok(dec) => Determination::known(dec),
        Err(e) => Determination::undetermined(format!(
            "the decomposition for run '{run_id}' could not be parsed: {e}"
        )),
    }
}

/// All `touched_files` across a run's decomposition (deduped).
///
/// Tri-state on purpose (CLAUDE.md §3). `Known(vec![])` means "this run's tasks
/// declare no touched files"; `Undetermined` means "which files this run touches
/// could not be established at all". The previous signature returned `Vec<String>`
/// and mapped BOTH onto the empty vec, so `condukt state claim` against an
/// unreadable decomposition claimed nothing and reported success — "I could not
/// check" published as "there is nothing to guard".
fn decomposition_files(cfg: &Config, cwd: &Path, run_id: &str) -> Determination<Vec<String>> {
    load_parsed_decomposition(cfg, cwd, run_id).map(|dec| {
        let mut out: Vec<String> = Vec::new();
        for t in &dec.tasks {
            for f in &t.touched_files {
                if !out.contains(f) {
                    out.push(f.clone());
                }
            }
        }
        out
    })
}

/// The `touched_files` of one task in a run's decomposition.
///
/// Tri-state on purpose (CLAUDE.md §3), and this is the reader the terminal
/// claim hand-back depends on. `Known(vec![])` is the honest answer for a task
/// that legitimately touches no files; `Undetermined` is the honest answer for
/// all three ways the question cannot be answered — the decomposition cannot be
/// loaded, cannot be parsed, or does not contain this task id.
///
/// Collapsing the second into the first (the old `-> Vec<String>` returning
/// `Vec::new()` on every failure) is the empty-set fail-open CLAUDE.md §3 names:
/// the caller's `if !files.is_empty()` then skipped the release entirely and
/// silently, and the run kept holding files it had finished with.
fn task_files(cfg: &Config, cwd: &Path, run_id: &str, task_id: &str) -> Determination<Vec<String>> {
    let dec = match load_parsed_decomposition(cfg, cwd, run_id) {
        Determination::Known(d) => d,
        // FORWARD the existing Undetermined — it was already recorded at its
        // origin, so re-minting one here would double-count the give-up.
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    match dec.tasks.iter().find(|t| t.id == task_id) {
        Some(t) => Determination::known(t.touched_files.clone()),
        None => Determination::undetermined(format!(
            "task '{task_id}' is absent from run '{run_id}'s decomposition, so the \
             files it touches are unknown"
        )),
    }
}

/// Snapshot each task's current branch tip SHA (best-effort): tasks with no
/// branch, or whose `git rev-parse` fails, are simply omitted — never aborts.
pub(crate) fn capture_branch_shas(cwd: &Path, rs: &state::RunState) -> BTreeMap<String, String> {
    let mut shas = BTreeMap::new();
    let repo = worktree::toplevel(cwd).ok();
    for t in &rs.tasks {
        if let (Some(repo), Some(branch)) = (repo.as_deref(), t.branch.as_deref()) {
            if let Ok(sha) = worktree::git(repo, &["rev-parse", branch]) {
                shas.insert(t.id.clone(), sha.trim().to_string());
            }
        }
    }
    shas
}

/// Restore a checkpoint's run-state snapshot as the current run-state, then
/// best-effort git-reset each recorded worktree to its snapshot SHA, and journal
/// the event. Every side effect is fail-soft: a git or journal error is logged
/// and skipped so an explicit rollback does not abort mid-way.
fn restore_checkpoint(
    cfg: &Config,
    cwd: &Path,
    dir: &Path,
    run_id: &str,
    cp: &checkpoint::Checkpoint,
    kind: checkpoint::JournalKind,
) {
    // 1. Restore the tracking state (atomic save).
    if let Err(e) = cp.run.save(cfg, cwd) {
        eprintln!("rollback: failed to restore run-state for '{run_id}': {e:#}");
    }
    // 2. Best-effort restore each worktree to its snapshot SHA.
    for t in &cp.run.tasks {
        if let (Some(wt), Some(sha)) = (t.worktree.as_deref(), cp.branch_shas.get(&t.id)) {
            let wt_path = Path::new(wt);
            if wt_path.exists() {
                // A recorded worktree that lost its `.git` would have `git
                // reset --hard` walk up and reset the ENCLOSING repository
                // (backlog 4e560a64 follow-up). Refuse it, loudly.
                if let Err(e) = worktree::ensure_own_worktree(wt_path) {
                    eprintln!(
                        "rollback: git reset REFUSED for task '{}': {e:#}; its worktree was \
                         NOT restored",
                        t.id
                    );
                    continue;
                }
                if let Err(e) = worktree::git(wt_path, &["reset", "--hard", sha]) {
                    eprintln!("rollback: git reset skipped for task '{}': {e:#}", t.id);
                }
            }
        }
    }
    // 3. Journal the event.
    checkpoint::append_journal(
        dir,
        run_id,
        &checkpoint::JournalEntry {
            seq: cp.seq,
            kind,
            label: cp.label.clone(),
            created_at: state::now_secs(),
            note: None,
        },
    );
}

/// Run a mechanical check command in `run_dir`, returning (passed, combined output).
/// A spawn failure counts as not-passed with the error text as output.
fn run_mechanical(cmd: &[String], run_dir: &Path) -> (bool, String) {
    match std::process::Command::new(&cmd[0])
        .args(&cmd[1..])
        .current_dir(run_dir)
        .output()
    {
        Ok(out) => {
            let combined = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            (out.status.success(), combined)
        }
        Err(e) => (false, e.to_string()),
    }
}

/// Locate `fugu-router` with [`harness_core::plugin_bin::resolve`] (plugin
/// cache first, numeric version order; `$PATH` second) and, if it is usable,
/// return the resolved program together with its skill fingerprint (stdout of
/// `fugu-router fingerprint`, trimmed).
///
/// Three outcomes, not two: `Ok(None)` = fugu-router is observed not installed
/// (`resolve` → `Known(None)`, or the resolved program vanished before spawn
/// with `NotFound`) — nothing to record into, a soft no-op that marks nothing
/// recorded; `Ok(Some(..))` = usable; `Err` = we could not tell whether it is
/// installed (`resolve` → `Undetermined`), or it exists but could not answer
/// (spawn error other than not-found, or a non-zero exit). The `Err` cases are
/// NOT soft: they surface as an error and nothing is marked recorded.
fn fugu_fingerprint() -> Result<Option<(PathBuf, String)>> {
    let bin = match harness_core::plugin_bin::resolve("fugu-router") {
        Determination::Known(Some(p)) => p,
        Determination::Known(None) => return Ok(None),
        Determination::Undetermined(why) => {
            bail!("could not determine whether fugu-router is installed: {why}")
        }
    };
    let out = match std::process::Command::new(&bin).arg("fingerprint").output() {
        Ok(out) => out,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => bail!("could not run `{} fingerprint`: {e}", bin.display()),
    };
    if !out.status.success() {
        bail!(
            "`{} fingerprint` exited {}: {}",
            bin.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let fp = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(Some((bin, fp)))
}

/// Record completed runs' outcomes to fugu-router. Deterministic and idempotent:
/// only settled, not-yet-recorded runs emit episodes, and each is stamped with
/// `recorded_at` so repeated firings (the Stop hook) never double-record.
///
/// Soft dependency: when fugu-router is not installed this is a clean no-op and
/// does NOT mark runs recorded, so a later invocation (once fugu-router exists)
/// still captures the signal. A failed `fugu-router record` (or a failing
/// `fingerprint` probe) is not soft: the run stays unrecorded, the episodes
/// that did land are remembered in `recorded_episodes`, and this returns `Err`.
///
/// Progress/info lines go to `notes` — stderr for the CLI, the
/// `record-run-failures.log` for `--stop-hook` (see [`RecordNotes`]).
fn record_runs(
    cfg: &Config,
    cwd: &Path,
    run: Option<String>,
    all: bool,
    notes: &RecordNotes,
) -> Result<()> {
    let run_ids: Vec<String> = match (run, all) {
        (Some(r), _) => vec![r],
        (None, true) => state::all_runs(cfg, cwd)?
            .into_iter()
            .map(|rs| rs.run_id)
            .collect(),
        (None, false) => bail!("record-run requires --run <id> or --all"),
    };

    // Probe fugu-router once. Absent → soft no-op (leave runs unrecorded).
    // Present but failing, or undeterminable → error: nothing is marked recorded.
    let (fugu_bin, fingerprint) = match fugu_fingerprint()? {
        Some(found) => found,
        None => return Ok(()),
    };
    // Runs with at least one episode that did not land: `(run_id, "<task>:<role>")`.
    let mut failures: Vec<(String, String)> = Vec::new();

    let mut emitted = 0usize;
    let mut recorded_runs = 0usize;
    for rid in run_ids {
        let mut rs = match state::RunState::load(cfg, cwd, &rid) {
            Ok(rs) => rs,
            Err(_) => continue, // run vanished between listing and load
        };
        // Need the decomposition to recover title/files/class/suggested_model.
        let dec = match state::load_decomposition(cfg, cwd, &rid) {
            Ok(raw) => match serde_json::from_str::<model::Decomposition>(&raw) {
                Ok(d) => d,
                Err(_) => continue, // corrupt sidecar → skip (leave unrecorded)
            },
            Err(_) => continue, // pre-feature run without a sidecar → skip
        };
        let Some(specs) = state::records_for_run(&rs, &dec) else {
            continue; // not settled, or already recorded
        };
        for s in &specs {
            // Exact-match cost resolution: when the task recorded a Task-tool
            // agentId, prefer the real cost from `gauge subagents` over the
            // manually-set `cost_usd` (which SKILL.md prose often leaves at the
            // 0.0 default because description-string matching is fragile).
            // "No data" (gauge absent / no matching id) falls back to
            // `s.cost_usd`; when that was never set either, the cost is
            // UNMEASURED and `--cost` is omitted (never sent as 0 — backlog
            // 55fb3861). An UNDETERMINED gauge does not fall back — the episode
            // is left unrecorded (retried next firing) and surfaced as a
            // failure, so a fabricated fallback cost never lands in fugu-router.
            let worker_key = format!("{}:worker", s.task_id);
            if !rs.recorded_episodes.contains(&worker_key) {
                match gauge_accounting(s.agent_id.as_deref()) {
                    Determination::Known((cost, tokens)) => {
                        if spawn_fugu_record(
                            &fugu_bin,
                            s,
                            "worker",
                            &s.model,
                            (cost.or(s.cost_usd), tokens),
                            &fingerprint,
                            notes,
                        ) {
                            rs.recorded_episodes.push(worker_key);
                            emitted += 1;
                        } else {
                            failures.push((rid.clone(), worker_key));
                        }
                    }
                    Determination::Undetermined(why) => {
                        notes.note(&format!(
                            "condukt: '{}' (worker): cost/token accounting undetermined ({why}); episode left unrecorded",
                            s.title
                        ));
                        failures.push((rid.clone(), worker_key));
                    }
                }
            }

            // Second episode, role=verifier: only when this task carried a
            // verifier model (`state set --verifier-model`). Reuses the same
            // title/files/class/done_criteria/status as the worker episode —
            // it's the same task, judged by a different (verifier) subagent.
            // Measurement only (hypothesis f5f9522a) — never consulted by
            // condukt's own scheduling/routing.
            let verifier_key = format!("{}:verifier", s.task_id);
            if let Some(vm) = s
                .verifier_model
                .as_ref()
                .filter(|_| !rs.recorded_episodes.contains(&verifier_key))
            {
                match gauge_accounting(s.verifier_agent_id.as_deref()) {
                    Determination::Known((cost, tokens)) => {
                        // Same rule as the worker episode: unresolved and
                        // never set → `None` → `--cost` omitted (unmeasured).
                        let verifier_cost = cost.or(s.verifier_cost_usd);
                        if spawn_fugu_record(
                            &fugu_bin,
                            s,
                            "verifier",
                            vm,
                            (verifier_cost, tokens),
                            &fingerprint,
                            notes,
                        ) {
                            rs.recorded_episodes.push(verifier_key);
                            emitted += 1;
                        } else {
                            failures.push((rid.clone(), verifier_key));
                        }
                    }
                    Determination::Undetermined(why) => {
                        notes.note(&format!(
                            "condukt: '{}' (verifier): cost/token accounting undetermined ({why}); episode left unrecorded",
                            s.title
                        ));
                        failures.push((rid.clone(), verifier_key));
                    }
                }
            }
        }
        // Only a run whose every episode landed is recorded. Otherwise save the
        // landed subset (so the retry does not duplicate it) and leave
        // `recorded_at` unset so the next firing retries the rest.
        if !failures.iter().any(|(r, _)| r == &rid) {
            rs.recorded_at = Some(state::now_secs());
            recorded_runs += 1;
        }
        rs.save(cfg, cwd)?;
    }

    if emitted > 0 {
        notes.note(&format!(
            "condukt: recorded {emitted} outcome(s); {recorded_runs} run(s) fully recorded to fugu-router"
        ));
    }
    if !failures.is_empty() {
        let list: Vec<String> = failures.iter().map(|(r, k)| format!("{r} ({k})")).collect();
        bail!(
            "fugu-router record failed (or its gauge cost/token accounting was undetermined) for {} episode(s), left unrecorded for retry: {}",
            failures.len(),
            list.join(", ")
        );
    }
    Ok(())
}

/// `(cost_usd, (tokens_input, tokens_output))` from gauge; each `None` = no data.
type GaugeAccounting = (Option<f64>, Option<(u64, u64)>);

/// Cost and token usage of one Task-tool subagent from `gauge subagents
/// --json`, for one fugu-router episode.
///
/// `agent_id` `None` (the task recorded no agentId) → `Known((None, None))`:
/// nothing to look up, the caller uses its manual fallback. Otherwise the
/// two lookups' answers are combined; either one `Undetermined` makes the
/// whole result `Undetermined` (gauge could not be located or run, or printed
/// unparseable output — backlog 18ebbfe6), which the caller must keep distinct
/// from "no data".
fn gauge_accounting(agent_id: Option<&str>) -> Determination<GaugeAccounting> {
    let Some(id) = agent_id else {
        return Determination::Known((None, None));
    };
    let cost = match state::resolve_agent_cost(id) {
        Determination::Known(c) => c,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    state::resolve_agent_tokens(id).map(|tokens| (cost, tokens))
}

/// Spawn one `<fugu_bin> record --role <role>` for `s` (`fugu_bin` is the
/// program [`fugu_fingerprint`] resolved), reusing its
/// title/files/class/done_criteria/status/duration/route-provenance/
/// lines-changed, but with the given `role`/`model`/`(cost, tokens)` (which
/// differ between the worker episode and the optional verifier episode).
/// Best-effort: a spawn failure or non-zero exit is logged to `notes` and
/// returns `false` (never aborts the caller's sweep over other specs/runs).
fn spawn_fugu_record(
    fugu_bin: &Path,
    s: &state::RecordSpec,
    role: &str,
    model: &str,
    (cost, tokens): GaugeAccounting,
    fingerprint: &str,
    notes: &RecordNotes,
) -> bool {
    let mut cmd = std::process::Command::new(fugu_bin);
    cmd.arg("record")
        .args(["--title", &s.title])
        .args(["--files", &s.files.join(",")])
        .args(["--class", &s.class])
        .args(["--model", model])
        .args(["--status", &s.status])
        .args(state::role_args(s, role));
    // Forward a resolved or manually-set cost unchanged (an explicit 0 is sent
    // as 0). `None` = the cost could not be resolved: OMIT `--cost`, which
    // fugu-router (0.1.41+) records as unmeasured and excludes from every cost
    // aggregate, instead of sending a fabricated 0 that reads as "this task
    // was free" (backlog 55fb3861).
    if let Some(c) = cost {
        cmd.args(["--cost", &c.to_string()]);
    }
    if let Some(dc) = &s.done_criteria {
        cmd.args(["--done-criteria", dc]);
    }
    if !fingerprint.is_empty() {
        cmd.args(["--skill-fingerprint", fingerprint]);
    }
    // Only forward a STRICTLY POSITIVE duration. fugu-router's tri-state
    // `duration_secs` treats 0.0 as "unmeasured" and `record --duration` now
    // rejects a non-positive value with a non-zero exit (fugu-router 0.1.25).
    // A same-second task yields `Some(0.0)` from the derivation here; passing
    // that through would make the child `record` fail. Omitting `--duration`
    // records the episode as unmeasured, which is the correct semantics for a
    // duration we could not positively measure.
    if let Some(secs) = s.duration_secs.filter(|d| *d > 0.0) {
        cmd.args(["--duration", &secs.to_string()]);
    }
    if let Some(b) = &s.route_basis {
        cmd.args(["--route-basis", b]);
    }
    if let Some(c) = &s.route_confidence {
        cmd.args(["--route-confidence", c]);
    }
    if let Some(r) = &s.route_rationale {
        cmd.args(["--route-rationale", r]);
    }
    if let Some(n) = s.lines_added {
        cmd.args(["--lines-added", &n.to_string()]);
    }
    if let Some(n) = s.lines_removed {
        cmd.args(["--lines-removed", &n.to_string()]);
    }
    // Exact-match token resolution, mirroring the cost resolution above:
    // fail-soft, only emitted when both counts resolve.
    if let Some((tin, tout)) = tokens {
        cmd.args(["--tokens-input", &tin.to_string()]);
        cmd.args(["--tokens-output", &tout.to_string()]);
    }
    // Best-effort: a single failed record must not abort the sweep. Both a
    // spawn failure (Err) AND a non-zero exit status count as failure — a
    // status().ok()-only check would silently count a shelled-out
    // `fugu-router record` that exited non-zero (e.g. an old/incompatible
    // binary rejecting a flag) as "emitted".
    //
    // Under `--stop-hook` the child's stdout/stderr are captured and forwarded
    // to the notes log (fugu-router prints a `recorded: ...` line per episode),
    // so nothing reaches the hook's own stdout/stderr; on the CLI they are
    // inherited as before.
    let status = if notes.is_quiet() {
        cmd.output().map(|out| {
            for stream in [&out.stdout, &out.stderr] {
                for line in String::from_utf8_lossy(stream).lines() {
                    if !line.trim().is_empty() {
                        notes.note(&format!("fugu-router record ({role}): {line}"));
                    }
                }
            }
            out.status
        })
    } else {
        cmd.status()
    };
    match status {
        Ok(status) if status.success() => true,
        Ok(status) => {
            notes.note(&format!(
                "condukt: fugu-router record ({role}) failed for '{}': exit status {status}",
                s.title
            ));
            false
        }
        Err(e) => {
            notes.note(&format!(
                "condukt: fugu-router record ({role}) failed for '{}': {e}",
                s.title
            ));
            false
        }
    }
}

/// Where `record-run`'s progress/info and failure lines go.
///
/// `Stderr` is the CLI (`condukt state record-run`): unchanged behaviour.
/// `Log` is `--stop-hook`: each line is appended (with a unix timestamp) to
/// `<state_dir>/record-run-failures.log`, so the Stop hook prints nothing and
/// the turn's result report is not pushed off screen (operator ruling
/// 2026-10-27). Not silent: the log is the durable record, and a line that
/// cannot be appended there is reported on stderr (with the line itself)
/// instead of dropped.
enum RecordNotes {
    Stderr,
    Log(PathBuf),
}

impl RecordNotes {
    fn log(path: PathBuf) -> Self {
        RecordNotes::Log(path)
    }

    fn is_quiet(&self) -> bool {
        matches!(self, RecordNotes::Log(_))
    }

    fn note(&self, msg: &str) {
        match self {
            RecordNotes::Stderr => eprintln!("{msg}"),
            RecordNotes::Log(path) => {
                // One record per line: fold embedded newlines.
                let line = format!("{}\t{}", state::now_secs(), msg.replace('\n', " | "));
                if let Err(e) = harness_core::append::append_line(path, &line) {
                    eprintln!(
                        "condukt: could not append to {} ({e}); record-run note: {msg}",
                        path.display()
                    );
                }
            }
        }
    }
}

fn init(cfg: &Config) -> Result<()> {
    let base = config::base_dir();
    // Loud-fail: a swallowed mkdir here (e.g. a read-only or non-writable parent)
    // used to surface much later as a cryptic I/O error when run-state or a
    // worktree was first written. Name the dir so the root cause is obvious.
    std::fs::create_dir_all(&cfg.state_dir)
        .with_context(|| format!("could not create state dir {}", cfg.state_dir.display()))?;
    std::fs::create_dir_all(&cfg.worktree_base).with_context(|| {
        format!(
            "could not create worktree base {}",
            cfg.worktree_base.display()
        )
    })?;
    let cfg_path = base.join("config.toml");
    if cfg_path.exists() {
        eprintln!("config already exists: {}", cfg_path.display());
        return Ok(());
    }
    let default = format!(
        "# condukt configuration\n\
         # Where worktrees are created (MUST be outside any repo).\n\
         worktree_base = \"{}\"\n\
         # Branch completed work merges back into.\n\
         default_branch = \"{}\"\n\
         # Hard cap on live worktrees per run; `condukt worktree create --run <id>` refuses when exceeded or undeterminable.\n\
         max_parallel = {}\n\
         # Globs that force a touching task to run serially (never in parallel),\n\
         # e.g. [\"**/models.py\", \"**/migrations/**\", \"docs/glossary.md\"].\n\
         shared_globs = []\n\
         \n\
         # Command `condukt state test` runs (via `sh -c`, from the repo root).\n\
         # Omit to auto-detect (cargo test / npm test / pytest).\n\
         # [test]\n\
         # command = \"cargo test\"\n\
         \n\
         # Loop feature: commands for `condukt loop` test-fix cycles.\n\
         # Use with /condukt-loop skill to run test→fix→test until all tests pass.\n\
         #   server cycle: deploy → test\n\
         #   client cycle: build  → test\n\
         #   e2e    cycle: build  → deploy → test\n\
         # [loop]\n\
         # build_command  = \"npm run build\"\n\
         # deploy_command = \"kubectl rollout restart deployment/api && kubectl rollout status deployment/api\"\n\
         # max_iters      = 10\n\
         \n\
         # Multi-sample self-consistency (COST GUARD: opt-in, OFF by default).\n\
         # When enabled, a high-risk task is implemented N independent times,\n\
         # each verified, and a majority vote picks the winner; low agreement\n\
         # escalates the task to opus. N-sample generation is N x the cost, so\n\
         # keep this off unless you want fan-out consensus on risky tasks. A\n\
         # per-task `condukt consensus plan --risk high` forces fan-out even when\n\
         # enabled=false. samples is clamped to a ceiling of 5.\n\
         # [consensus]\n\
         # enabled   = false\n\
         # samples   = 3\n\
         # threshold = 0.5\n",
        cfg.worktree_base.display(),
        cfg.default_branch,
        cfg.max_parallel
    );
    std::fs::write(&cfg_path, default)
        .with_context(|| format!("writing {}", cfg_path.display()))?;
    eprintln!("wrote {}", cfg_path.display());
    Ok(())
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.char_indices();
    match chars.nth(max_chars) {
        Some((idx, _)) => format!("{}…", &s[..idx]),
        None => s.to_string(),
    }
}

/// Auto-generated run id.
///
/// The timestamp alone is only second-granular, so two sessions that ran
/// `state init` within the same second collided on the id — and since the run id
/// is what namespaces worktree dirs and branch refs
/// (`worktree::create_namespaced`), a collision there re-opens the exact
/// cross-session collision the namespace exists to close. The pid suffix
/// disambiguates concurrent initializers: the two `condukt` processes are alive
/// at the same instant, so the OS cannot have handed them the same pid.
///
/// Still `run-`-prefixed and still within the `[A-Za-z0-9._-]` class that
/// `worktree::validate_run_ns` requires.
fn default_run_id() -> String {
    format!(
        "{}-{}",
        chrono::Local::now().format("run-%Y%m%d-%H%M%S"),
        std::process::id()
    )
}

/// Validate raw LLM JSON against a named schemaguard schema BEFORE deserialize.
/// On violations, return a deterministic, structured error enumerating them
/// (so the caller re-asks rather than blindly executing / cryptically failing).
/// Unknown schema name or unparseable JSON is left to the existing serde path
/// (fail-soft: we only ADD a clearer error, never suppress a real one).
fn schema_precheck(raw: &str, schema_name: &str) -> Result<()> {
    let Some(schema) = schemaguard::registry::get(schema_name) else {
        return Ok(());
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Ok(());
    };
    let violations = schemaguard::schema::validate(&value, &schema.fields, "");
    render_schema_violations(schema_name, violations)
}

/// Validate each element of a slice of already-parsed JSON values against a
/// named schema, aggregating violations across elements (path-prefixed with
/// the element index) before bailing. Used for array-shaped LLM output (e.g.
/// consensus verdicts) where `schema_precheck` operates on a single object.
fn schema_precheck_each(values: &[serde_json::Value], schema_name: &str) -> Result<()> {
    let Some(schema) = schemaguard::registry::get(schema_name) else {
        return Ok(());
    };
    let mut violations = Vec::new();
    for (i, v) in values.iter().enumerate() {
        let mut sub = schemaguard::schema::validate(v, &schema.fields, &format!("[{i}]"));
        violations.append(&mut sub);
    }
    render_schema_violations(schema_name, violations)
}

/// Shared bail-with-structured-violations rendering for the two precheck
/// helpers above.
fn render_schema_violations(
    schema_name: &str,
    violations: Vec<schemaguard::schema::Violation>,
) -> Result<()> {
    if !violations.is_empty() {
        let lines: Vec<String> = violations
            .iter()
            .map(|v| format!("  - {}: {}", v.path, v.problem))
            .collect();
        bail!(
            "invalid {schema_name} JSON ({} schema violation(s)) — re-ask required:\n{}",
            violations.len(),
            lines.join("\n")
        );
    }
    Ok(())
}

fn read_decomposition(file: Option<PathBuf>) -> Result<model::Decomposition> {
    let raw = match file {
        Some(p) => {
            std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?
        }
        None => read_stdin_input()?,
    };
    serde_json::from_str(&raw).context("parsing decomposition JSON")
}

/// Read all of stdin for a hook or user command. A read error (including one
/// after a partial read) is `Err`, never an empty or partial `Ok` payload: an
/// empty string would be indistinguishable from "nothing was piped" and a
/// partial one from a complete payload (CLAUDE.md §3: IO failure is
/// cannot-determine; user ruling 2026-11-03, backlog 8004d80f). Every caller
/// handles the `Err` explicitly — verdict hooks give their restrictive
/// outcome, user commands fail via [`read_stdin_input`].
///
/// Unlike `harness_core::hook::try_read_stdin` this does not cap the read:
/// user commands consume arbitrarily large inputs (`verify digest` of a long
/// test log), and a silently truncated payload is exactly the partial `Ok`
/// this function exists to refuse. Non-UTF-8 bytes are decoded lossily (not
/// a read failure; the payload is complete).
fn try_read_stdin() -> std::io::Result<String> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::io::stdin().read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// [`try_read_stdin`] for user commands: a read failure becomes an error that
/// names it (the command exits 1), so it is never misreported as an empty or
/// unparseable input.
fn read_stdin_input() -> Result<String> {
    try_read_stdin().context("reading stdin failed (cannot determine the input)")
}

#[cfg(test)]
mod calibrated_confidence_tests {
    use super::{calibrated_confidence, calibrated_confidence_via_with_env_path};

    /// The legacy invocation supplies none of the new flags: the calibrated
    /// path must be entirely inert (return `None`, no shell-out) so `decide`
    /// keeps using the self-reported `--confidence`. This pins the hard
    /// backward-compat gate without depending on fugu-router being present.
    #[test]
    fn no_new_flags_is_inert_and_falls_back() {
        assert_eq!(calibrated_confidence(&None, &[], &None), None);
    }

    /// With a flag supplied but fugu-router absent (or its `confidence`
    /// subcommand missing), the probe must fail-soft to `None` — never a hard
    /// error — so the caller falls back to `--confidence`.
    ///
    /// This is made HERMETIC by forcing the child's `PATH` to exclude any directory that
    /// actually contains a `fugu-router` executable, so the assertion holds
    /// regardless of ambient machine state (e.g. a dev box where fugu-router
    /// IS on PATH and its episode store has history would otherwise return
    /// `Some(..)`, per `calibrated_confidence`'s shell-out above). Every
    /// other directory (git, gh, tty, ...) stays resolvable.
    ///
    /// The filtered PATH is passed to the fugu-router CHILD only, via
    /// [`calibrated_confidence_via_with_env_path`]; the process-wide PATH is
    /// never mutated. A process-wide swap is visible to every concurrently
    /// spawning test thread and made their bare-name spawns fail with ENOENT
    /// (backlog 7c798579).
    #[test]
    fn flag_supplied_but_probe_unusable_falls_back() {
        let original_path = std::env::var("PATH").unwrap_or_default();
        let sep = if cfg!(windows) { ';' } else { ':' };
        let filtered: Vec<&str> = original_path
            .split(sep)
            .filter(|dir| !std::path::Path::new(dir).join("fugu-router").exists())
            .collect();
        let sep_str = sep.to_string();
        let filtered_path = filtered.join(sep_str.as_str());

        let title = Some("some task".to_string());
        // With fugu-router unresolvable on the child's PATH, `Command::output()`
        // fails to spawn → soft-skip → `None`, regardless of any ambient
        // fugu-router install / episode history on the host. Goes through
        // the `calibrated_confidence_via` shell-out on the bare name:
        // `calibrated_confidence` resolves the host's plugin cache first,
        // which this PATH filter cannot hide.
        assert_eq!(
            calibrated_confidence_via_with_env_path(
                std::path::Path::new("fugu-router"),
                &title,
                &[],
                &None,
                Some(std::ffi::OsStr::new(&filtered_path)),
            ),
            None
        );
    }
}

#[cfg(test)]
mod record_runs_exit_code_tests {
    /// Regression test for the exit-code bug: a shelled-out `fugu-router
    /// record` that spawns successfully but exits non-zero must NOT be
    /// counted as an emitted outcome. Previously `record_runs` only checked
    /// `cmd.status()`'s `Result` (spawn success/failure) via `.ok()`-style
    /// matching and ignored `ExitStatus::success()`, so a non-zero exit
    /// (e.g. an old fugu-router rejecting an unknown `--duration` flag)
    /// was silently counted as success.
    ///
    /// This pins the exit-code-checked emission logic directly against a
    /// real child process (a shell script that exits 1), mirroring exactly
    /// the `match cmd.status() { Ok(status) if status.success() => ...`
    /// pattern used inside `record_runs`.
    #[test]
    fn non_zero_exit_status_is_not_counted_as_emitted() {
        let mut emitted = 0usize;
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", "exit 1"]);
        match cmd.status() {
            Ok(status) if status.success() => emitted += 1,
            Ok(_) => {}
            Err(_) => {}
        }
        assert_eq!(emitted, 0, "non-zero exit must not be counted as emitted");
    }

    /// Symmetric control: a successful (exit 0) child process IS counted,
    /// confirming the assertion above isn't vacuously true.
    #[test]
    fn zero_exit_status_is_counted_as_emitted() {
        let mut emitted = 0usize;
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", "exit 0"]);
        match cmd.status() {
            Ok(status) if status.success() => emitted += 1,
            Ok(_) => {}
            Err(_) => {}
        }
        assert_eq!(emitted, 1, "zero exit must be counted as emitted");
    }

    /// A spawn failure (nonexistent binary) must likewise not be counted.
    #[test]
    fn spawn_failure_is_not_counted_as_emitted() {
        let mut emitted = 0usize;
        let mut cmd = std::process::Command::new("/nonexistent/binary/definitely-not-here");
        match cmd.status() {
            Ok(status) if status.success() => emitted += 1,
            Ok(_) => {}
            Err(_) => {}
        }
        assert_eq!(emitted, 0, "spawn failure must not be counted as emitted");
    }
}

#[cfg(test)]
mod schema_precheck_tests {
    use super::{schema_precheck, schema_precheck_each};

    /// A Decomposition JSON missing the required `tasks` field must be
    /// rejected by `schema_precheck` with a structured, violation-listing
    /// error — deterministically, in-process, before any `serde_json`
    /// deserialize is attempted.
    #[test]
    fn decomposition_missing_tasks_is_rejected() {
        let raw = r#"{"goal": "ship something"}"#;
        let err = schema_precheck(raw, "decomposition").unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("tasks") && msg.contains("re-ask required"),
            "expected a tasks-missing violation, got: {msg}"
        );
    }

    /// A Decomposition JSON missing the required `goal` field is likewise
    /// rejected.
    #[test]
    fn decomposition_missing_goal_is_rejected() {
        let raw = r#"{"tasks": []}"#;
        let err = schema_precheck(raw, "decomposition").unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("goal"),
            "expected a goal-missing violation, got: {msg}"
        );
    }

    /// A valid Decomposition passes the precheck (still deserializes fine
    /// afterward via the existing serde_json path — additive, not
    /// replacing).
    #[test]
    fn valid_decomposition_passes_precheck_and_still_deserializes() {
        let raw = r#"{
            "goal": "ship something",
            "tasks": [
                {"id": "t1", "title": "do it", "class": "serial", "done_criteria": "tests pass"}
            ]
        }"#;
        assert!(schema_precheck(raw, "decomposition").is_ok());
        let dec: crate::model::Decomposition = serde_json::from_str(raw).unwrap();
        assert_eq!(dec.goal, "ship something");
        assert_eq!(dec.tasks.len(), 1);
    }

    /// Unknown schema names are left to the existing serde path (fail-soft):
    /// the precheck never invents a rejection for a schema it doesn't know.
    #[test]
    fn unknown_schema_name_is_inert() {
        assert!(schema_precheck(r#"{"anything": true}"#, "no-such-schema").is_ok());
    }

    /// A verdict missing the required `pass` field is rejected when
    /// precheck-ing an array of verdicts element-wise.
    #[test]
    fn verdict_array_missing_pass_is_rejected() {
        let values: Vec<serde_json::Value> =
            serde_json::from_str(r#"[{"candidate": "worker-a"}]"#).unwrap();
        let err = schema_precheck_each(&values, "verdict").unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("pass") && msg.contains("re-ask required"),
            "expected a pass-missing violation, got: {msg}"
        );
    }

    /// A valid array of verdicts passes the precheck.
    #[test]
    fn verdict_array_valid_passes() {
        let values: Vec<serde_json::Value> =
            serde_json::from_str(r#"[{"candidate": "worker-a", "pass": true}]"#).unwrap();
        assert!(schema_precheck_each(&values, "verdict").is_ok());
    }
}

#[cfg(test)]
mod state_set_tests {
    use crate::state::{RunState, Status, TaskState};

    fn make_run(worktree: Option<&str>, branch: Option<&str>) -> RunState {
        RunState {
            run_id: "r1".into(),
            goal: "test".into(),
            tasks: vec![TaskState {
                id: "t1".into(),
                status: Status::Pending,
                worktree: worktree.map(str::to_string),
                branch: branch.map(str::to_string),
                branch_sha: None,
                updated_at: None,
                model: None,
                cost_usd: None,
                fp_oracle_valid: None,
                findings: None,
                hashkey: None,
                claimed_at: None,
                started_at: None,
                agent_id: None,
                ..Default::default()
            }],
            paused: false,
            terminal_label: None,
            owner_session: None,
            recorded_at: None,
            recorded_episodes: Vec::new(),
        }
    }

    /// worktree/branch が Some のタスクに worktree/branch なしで Set を実行しても
    /// 既存の worktree/branch が消えないこと (None 上書き保護)。
    #[test]
    fn state_set_none_does_not_overwrite_worktree_or_branch() {
        let mut rs = make_run(Some("/path/to/tree"), Some("feature/x"));
        let t = rs.tasks.iter_mut().find(|t| t.id == "t1").unwrap();

        // worktree/branch を None のまま (省略相当) でステータスだけ更新する。
        let new_worktree: Option<String> = None;
        let new_branch: Option<String> = None;
        let clear_worktree = false;
        let clear_branch = false;

        t.status = Status::Running;
        t.updated_at = Some(crate::state::now_secs());
        if clear_worktree {
            t.worktree = None;
        } else if new_worktree.is_some() {
            t.worktree = new_worktree;
        }
        if clear_branch {
            t.branch = None;
        } else if new_branch.is_some() {
            t.branch = new_branch;
        }

        assert_eq!(
            t.worktree.as_deref(),
            Some("/path/to/tree"),
            "worktree must be preserved"
        );
        assert_eq!(
            t.branch.as_deref(),
            Some("feature/x"),
            "branch must be preserved"
        );
        assert_eq!(t.status, Status::Running);
        assert!(t.updated_at.is_some());
    }

    /// --clear-worktree / --clear-branch フラグで既存値を明示的に消去できること。
    #[test]
    fn state_set_clear_flags_erase_worktree_and_branch() {
        let mut rs = make_run(Some("/path/to/tree"), Some("feature/x"));
        let t = rs.tasks.iter_mut().find(|t| t.id == "t1").unwrap();

        let clear_worktree = true;
        let clear_branch = true;
        let new_worktree: Option<String> = None;
        let new_branch: Option<String> = None;

        if clear_worktree {
            t.worktree = None;
        } else if new_worktree.is_some() {
            t.worktree = new_worktree;
        }
        if clear_branch {
            t.branch = None;
        } else if new_branch.is_some() {
            t.branch = new_branch;
        }

        assert!(t.worktree.is_none(), "worktree must be cleared");
        assert!(t.branch.is_none(), "branch must be cleared");
    }
}

/// One test per scrubbed git spawn site in this file. The parent builds repo A
/// (target, branch `abranch`, HEAD commit touches 3 files incl. `a_only.txt`,
/// message with a body and a backlog link) and repo B (decoy, branch
/// `bbranch`, HEAD commit touches 1 file `b_only.txt`, summary-only message),
/// then re-execs this binary with `GIT_DIR=<B>/.git` inherited and cwd = A. The
/// child calls the production function on A and asserts A's answer. The child
/// prints a marker so "no test matched" (exit 0) is not read as a pass.
#[cfg(test)]
mod inherited_git_env_tests {
    use super::*;
    use std::process::Command;

    const CHILD: &str = "GITENV_MAIN_CHILD";

    fn fx(dir: &Path, args: &[&str]) -> String {
        let mut cmd = Command::new("git");
        harness_core::git_env::scrub(&mut cmd);
        let out = cmd
            .current_dir(dir)
            .args(args)
            .output()
            .expect("spawn fixture git");
        assert!(
            out.status.success(),
            "fixture git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn is_child() -> bool {
        std::env::var(CHILD).as_deref() == Ok("1")
    }

    fn init_repo(dir: &Path, branch: &str, changed: &[&str], message: &str) {
        std::fs::create_dir_all(dir).unwrap();
        fx(dir, &["init", "-q", "-b", branch]);
        fx(dir, &["config", "user.email", "t@example.com"]);
        fx(dir, &["config", "user.name", "T"]);
        std::fs::write(dir.join("base.txt"), "base\n").unwrap();
        fx(dir, &["add", "."]);
        fx(dir, &["commit", "-q", "-m", "init"]);
        for f in changed {
            std::fs::write(dir.join(f), format!("{f}\n")).unwrap();
        }
        fx(dir, &["add", "."]);
        fx(dir, &["commit", "-q", "-m", message]);
    }

    /// Build A and B, re-exec `child_test` in A with `GIT_DIR=<B>/.git`, and
    /// fail unless the child ran and passed.
    fn run_child(tag: &str, child_test: &str) {
        let root = std::env::temp_dir().join(format!(
            "condukt-gitenv-main-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let (a, b, home) = (root.join("a"), root.join("b"), root.join("home"));
        std::fs::create_dir_all(&home).unwrap();
        init_repo(
            &a,
            "abranch",
            &["a_only.txt", "a2.txt", "a3.txt"],
            "change A\n\nRationale: why A changed (backlog: abcd1234)",
        );
        init_repo(&b, "bbranch", &["b_only.txt"], "change B");
        let marker = format!("GITENV_MAIN_CHILD_OK {child_test}");
        // Drop the outer run's GIT_* so the decoy GIT_DIR below is the only
        // inherited git variable the child sees.
        let mut child = Command::new(std::env::current_exe().unwrap());
        harness_core::git_env::scrub(&mut child);
        let out = child
            .args([
                "--exact",
                &format!("inherited_git_env_tests::{child_test}"),
                "--test-threads=1",
                "--nocapture",
            ])
            .current_dir(&a)
            .env(CHILD, "1")
            .env("GITENV_REPO_A", &a)
            .env("HOME", &home)
            .env("GIT_DIR", b.join(".git"))
            .output()
            .expect("re-exec test binary");
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let log = format!(
            "child status={:?}\nstdout={stdout}\nstderr={}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let _ = std::fs::remove_dir_all(&root);
        assert!(
            out.status.success() && stdout.contains(&marker),
            "child {child_test} did not pass under an inherited GIT_DIR\n{log}"
        );
    }

    fn repo_a() -> PathBuf {
        PathBuf::from(std::env::var("GITENV_REPO_A").expect("GITENV_REPO_A"))
    }

    // ---- site: gather_review_worthiness_inputs_from_git, `git diff --numstat`

    #[test]
    fn child_review_worthiness_numstat_reads_target() {
        if !is_child() {
            return;
        }
        let got = gather_review_worthiness_inputs_from_git(&repo_a(), "HEAD~1", "HEAD");
        assert_eq!(
            got.files_changed, 3,
            "numstat came from the inherited GIT_DIR repo (B touches 1 file), not A"
        );
        println!("GITENV_MAIN_CHILD_OK child_review_worthiness_numstat_reads_target");
    }

    #[test]
    fn review_worthiness_numstat_ignores_inherited_git_dir() {
        if is_child() {
            return;
        }
        run_child("numstat", "child_review_worthiness_numstat_reads_target");
    }

    // ---- site: gather_review_worthiness_inputs_from_git, `git log --format=%B`

    #[test]
    fn child_review_worthiness_log_reads_target() {
        if !is_child() {
            return;
        }
        let got = gather_review_worthiness_inputs_from_git(&repo_a(), "HEAD~1", "HEAD");
        assert!(
            got.has_rationale && got.has_task_link,
            "commit log came from the inherited GIT_DIR repo (B: summary only), not A \
             (rationale={}, task_link={})",
            got.has_rationale,
            got.has_task_link
        );
        println!("GITENV_MAIN_CHILD_OK child_review_worthiness_log_reads_target");
    }

    #[test]
    fn review_worthiness_log_ignores_inherited_git_dir() {
        if is_child() {
            return;
        }
        run_child("log", "child_review_worthiness_log_reads_target");
    }

    // ---- site: gather_review_order_diff_from_git

    #[test]
    fn child_review_order_diff_reads_target() {
        if !is_child() {
            return;
        }
        let diff = gather_review_order_diff_from_git(&repo_a(), "HEAD~1", "HEAD");
        assert!(
            diff.contains("a_only.txt") && !diff.contains("b_only.txt"),
            "review-order diff came from the inherited GIT_DIR repo, not A:\n{diff}"
        );
        println!("GITENV_MAIN_CHILD_OK child_review_order_diff_reads_target");
    }

    #[test]
    fn review_order_diff_ignores_inherited_git_dir() {
        if is_child() {
            return;
        }
        run_child("order", "child_review_order_diff_reads_target");
    }

    // ---- site: current_branch (uses the process cwd = repo A)

    #[test]
    fn child_current_branch_reads_target() {
        if !is_child() {
            return;
        }
        assert_eq!(
            current_branch(),
            "abranch",
            "current_branch answered about the inherited GIT_DIR repo, not the cwd repo"
        );
        println!("GITENV_MAIN_CHILD_OK child_current_branch_reads_target");
    }

    #[test]
    fn current_branch_ignores_inherited_git_dir() {
        if is_child() {
            return;
        }
        run_child("branch", "child_current_branch_reads_target");
    }
}
