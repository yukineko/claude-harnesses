# condukt

A **deterministic orchestration engine** for Claude Code.

Large tasks decompose into many small ones. The judgement — interpret the
request, implement each piece, verify it — is LLM work. But deciding *which
tasks can run in parallel*, *managing git worktrees*, *tracking run state*, and
*knowing when you are actually done* should not be eyeballed by a language model.
condukt splits the two:

```
LLM  (the /condukt skill + interpreter/researcher/worker/verifier agents)
  ├ interpret the request        ─┐
  ├ decompose into tasks (JSON)   │   condukt binary (deterministic)
  ├ implement each task           ├──▶ schedule:  conflict analysis → parallel/serial batches
  └ verify against criteria       │    worktree:  create / merge / remove / cleanup
                                  ─┘    state:     run tracking + completion gate
```

The binary is a single Rust executable exposing one subcommand per job. It is
**subscription-native**: no `ANTHROPIC_API_KEY`, no separate install for plugin
users — the work runs inside Claude Code via two skills (`/condukt`,
`/condukt-loop`), four agents, and the hooks in `hooks/hooks.json`:

| event | matcher | command |
|---|---|---|
| `SessionStart` | `startup\|resume\|clear` | `condukt restore` |
| `Stop` | — | `condukt state record-run --all --stop-hook` (silent: failures and progress go to `<state_dir>/record-run-failures.log`, exit 0) |
| `SubagentStop` | — | `condukt subagent-stop` |
| `PostToolUse` | `Edit\|Write\|MultiEdit` | `condukt editgate` (edit-time compile gate) |
| `PostToolUse` | `*` | `condukt session-heartbeat` |
| `UserPromptSubmit` | — | `condukt session-heartbeat` |

## What the engine does

| subcommand | purpose |
|---|---|
| `condukt schedule` | read a decomposition JSON, output ordered parallel batches + serial/gated lists. Two tasks share a batch only if their `touched_files` don't conflict and neither depends on the other. |
| `condukt validate` | check a decomposition JSON (unique ids, known deps, no cycles). |
| `condukt worktree create/merge/resolve-merge/remove/discard/cleanup/reconcile/resume-candidates/reap/list` | git-worktree lifecycle; enforces "path outside the repo" and "one dir = one branch". `create` cuts the task branch from the current HEAD of the working tree it is run in (`git rev-parse --show-toplevel` of the cwd — possibly a linked worktree, not main's tree; a linked worktree that is behind main yields a stale base, e.g. observed 2026-10-25: cut at `c2f59694` while main was `13e1bd83`) and records that commit as `branch.<task-branch>.conduktBase` in the repo's git config. `merge` (and `resolve-merge`) always integrate into the configured `default_branch`, and **refuse with a non-zero exit, leaving `default_branch` untouched,** when the recorded base is not an ancestor of `default_branch` (`merge-base-not-on-default-branch`) — so a run started on a feature branch cannot silently carry that branch's history into main. A missing, unreadable or unresolvable record (e.g. a branch cut by an older binary or by hand) is undetermined and refuses too (`merge-base-unrecorded` / `merge-base-undetermined`); review `git log <default>..<branch>` and merge by hand if that history is meant to land. `resolve-merge` applies a conflict resolution recorded via `overwatch resolve-merge-conflict`. `discard` removes an experiment task's worktree WITHOUT merging (recording the branch SHA + diff stat onto its findings) and marks it `discarded`. `reconcile` reports a three-valued live/dead/undetermined verdict per worktree; `cleanup` reports unregistered dirs under `worktree_base` and, with `--remove`, deletes only those the reconcile gate calls removable (`--preserve` first saves dead-but-dirty content to `refs/preserved/<name>`). `resume-candidates` lists worktrees an interrupted session can be picked up from. `reap` removes finished `session-*` worktrees only when their registration aged out (two probes a window apart), the branch is an ancestor of the default branch, and the tree is clean including untracked files; everything else is printed as `kept` / `kept (undetermined)`. |
| `condukt state init/set/show/gate/list` | persist a run's task statuses under `<state_dir>/<project-key of the MAIN worktree root>/` (backlog `43393ce2`), so a run created from a linked worktree is listed and shown from the main tree and vice versa. `init` records the run's `owner_session` from `$CLAUDE_CODE_SESSION_ID` verbatim; when that env is unset or empty it writes an explicit `null` (owner undetermined — no pid or other substitute is fabricated), run JSON written before the field existed loads as `null`, and `list-tasks` repeats the run's `owner_session` on every row. A run a pre-`43393ce2` condukt stored under a linked worktree's own per-checkout key stays readable and writable **from that worktree**, in place (reads and writes resolve to wherever the run is found, canonical first; nothing is migrated, so it is never forked into two copies; new runs are always created canonically, and `state init` refuses an id that a legacy run of any linked worktree already uses, since the canonical run would hide it — backlog `d87b4305`). An undeterminable main worktree root (e.g. an unparseable `.git` gitfile) is an error, never a fallback to the per-checkout key; `set` accepts `--model`/`--cost` so a recorded outcome reflects the actual (escalated) model and gauge cost; `gate` exits non-zero until every task is verified and no worktree is left dirty or unremoved. `set --status verified` also enforces the F→P reproduction gate (below): it refuses to promote a `fix`/`feature` task that lacks a valid Fail→Pass oracle, and refuses too when the run's decomposition is unreadable/unparseable or has no entry for the task (undetermined); only a run with no decomposition file at all (ENOENT) is promoted ungated. The oracle is consulted in the `--worktree` passed in that same `set` call, ahead of any previously recorded worktree (backlog `cf70f785`); with no `--worktree` given it is consulted in the recorded one. For every task (any `kind`, with or without a decomposition), `set --status verified` also refuses, naming the files, when that same worktree has uncommitted staged or unstaged changes to tracked files outside `.backlog/` (untracked and ignored files do not count), because a merge integrates HEAD rather than the tested tree; it refuses too when that worktree cannot be read (not the top of its own git worktree, missing, or `git status` exits non-zero), and a task with no worktree passed or recorded is not checked (backlog `1ca662ec`). |
| `condukt state check-oracle --run <id> --task <id>` | ask whether a `fix`/`feature` task carries a valid Fail→Pass reproduction proof. For any task whose `kind` is `fix`/`feature` — **whether or not it declared `reproduction_tests`** — it runs `tdd oracle --task <id>` inside the task's worktree (`tdd` resolved from the plugin cache first, then `PATH`) and prints `{"required","valid_fp_oracle","fallback","transition","reason"}`; it always exits 0 (advisory). Only a non-`fix`/`feature` task gets `fallback:true` (legacy gate). A `tdd` that is not installed, cannot be located or spawned, or exits non-zero (no proofs recorded, unreadable proofs) yields `required:true, fallback:false, valid_fp_oracle:false` — **undetermined, which the `state set --status verified` gate rejects**, never a degrade to the legacy gate (`src/oracle.rs`). An exit-0 `tdd` with empty/non-JSON stdout or `transition:"unknown"` (only a `tdd` that breaks its exit protocol) is rejected the same way (backlog `2becbabe`). |
| `condukt state check-criteria --run <id> --task <id>` | run the mechanical gate for a task's `done_criteria`: exits 0 when met (or non-mechanical), 1 when it fails. The JSON `skip_verifier` field is true ONLY when all three vetoes clear — the criteria is non-behavioral, a command could be extracted, AND that one command covers the whole criteria (`coverage: Single`) — and that command then passes. A criteria that asserts more than the single extracted command can check (an enumerated list, or several named commands) reports `coverage: Partial` and `skip_verifier:false`, so a partial check is never reported as a complete pass; a `mechanical_check` hint does not exempt it. Behavioral criteria always report `skip_verifier:false`. |
| `condukt state conflict-check/abandon/list-tasks/cancel/pause/resume` | cross-session safety + run editing: detect file/goal conflicts before `init`, return stuck `running` tasks to `pending` (`--all-stuck`), list/cancel a run's tasks, pause/resume a conflicting run (see the skill's Phase 0/3.5 and the cancel utility). **`--all-stuck` is tri-valued**: every Running task is stuck, healthy, or UNDETERMINED, and the undetermined ones are always printed on stderr with their id/class/reason — never folded into a bare `nothing to abandon`. It **exits 3** when a task is `unobservable` (a durable progress signal could not be read at all: no `updated_at`, an unreadable worktree HEAD, no worktree — or a confirmed-stalled task whose worktree DIRTINESS could not be read, which the uncommitted-work veto keeps and also files as `unobservable`, backlog `d65110df`), and **exits 0** when nothing was unobservable — including a task kept because its worktree was OBSERVED dirty (the worker is observed alive, so that is not an undetermination) — including when the only undetermined tasks are `awaiting-sample` (every signal read cleanly, the multi-sample window just needs another observation, which is what the first invocation always is). `awaiting-sample` means "unknown right now", not "healthy"; it is reported, bounded by the freeze window, and self-resolving on the next call. The explicit `--task <id>` reset refuses (exit 1, naming the transcript path and its age) while the task's recorded worker (`state set --agent-id`) has a transcript `~/.claude/projects/*/*/subagents/agent-<id>.jsonl` modified within `max(stuck_ttl_secs, 300)` seconds, or when that cannot be determined (e.g. an unreadable mtime); `--force <REASON>` (non-empty) overrides it and appends the reason to `<run>.abandon-force.jsonl` in the run's state dir (backlog `aaae849b`). |
| `condukt state claim/release/heartbeat/claims` | **cross-session file-claim registry** (`<state>/<project>/claims.json`) that turns `conflict-check`'s one-time advisory snapshot into a live, enforcing lease so two sessions on the same machine never process the same work. `claim --run <id> [--file ...]` leases a task's `touched_files` (defaults to the run's whole decomposition); it **hard-skips** (exits 1, prints the conflicting holders) any file a *live* holder from another run owns. `release` frees them (all, or `--file`), `heartbeat` refreshes liveness so a busy session isn't reaped, `claims` prints the live registry. Enforcement is automatic: `state set --status running` auto-claims the task's files and **exits 1 with a skip JSON** on a live conflict; terminal transitions auto-release. Stale claims (heartbeat older than the stuck-TTL) are reaped — liveness is anchored to the heartbeat, not the ephemeral CLI pid; every op is fail-soft and serialized by the per-run lock. **Keyed by the MAIN worktree root**, so every linked worktree of a repo (and the main tree) reads and writes the SAME `claims.json` and contends on the SAME `__claims__.lock` — under CLAUDE.md §8 each session works in its own linked worktree, which is exactly where the lease has to hold. Migration: claims written before this under the old per-worktree key are not moved; they are orphaned and age out via the heartbeat TTL. Run state, the escalation registry and the precedent store are keyed the same way since backlog `43393ce2` (see `state init/set/show/gate/list`); autoflow's store still keys off `repo_root`. |
| `condukt state is-claimed --hashkey <h>` | does a live claim (from any run) hold this hashkey? Exit codes are the contract: **0** = claimed, **1** = not claimed (stdout `{"hashkey","claimed":false,"holder_run":null}`), **3** = UNDETERMINED (the claims registry could not be read; reason on stderr, nothing on stdout), **2** = invalid input (e.g. an empty or whitespace-only `--hashkey`; clap usage error on stderr, nothing on stdout, no lookup performed). Callers must never read 2 or 3 as "not claimed" — `backlog add` refuses and `/flow` skips the item. `state claim-task` / `state release-task` likewise require at least one `--hashkey` and reject an empty or whitespace-only one with exit 2 before touching the registry (nothing is claimed or released). |
| `condukt state claim-task/release-task --run <id> --hashkey <h>...` | **task-level** cross-session claims (the `task_claims` table of the same `claims.json`, separate from file claims), keyed by an opaque `hashkey` computed by backlog. `claim-task` prints a ClaimOutcome JSON and hard-skips (exit 1) a hashkey a live holder from another run owns; `[--session <s>]` (default `$CLAUDE_CODE_SESSION_ID`), `[--title <t>]`, and `[--stateless]` — the explicit marker for a run that never writes run-state JSON (a `/flow` run): only such a claim is reaped on transcript evidence alone once its heartbeat lapses; an unmarked claim with no readable run state is kept (undetermined ⇒ keep). `release-task` frees only the hashkeys held by `--run` and prints the count; a hashkey held by another run is left in place, named on stderr, and the command exits 1. Before releasing it appends each hashkey's outcome (`[--outcome done|failed]`, omitted ⇒ `unspecified`) to the run's item-outcome log; if that write fails nothing is released. |
| `condukt state execution-state` | join the live task-claim registry against the project backlog, write `execution-state.json`, and print the rows as JSON. |
| `condukt state probe --run <id>` | print-only multi-sample PROGRESS probe of a run's running tasks: per task, its task-scoped durable signals (its own worktree HEAD + `updated_at`) and a three-valued `progressing\|stalled\|undetermined` verdict. A single probe with no prior snapshot, or a task with no recorded worktree, is `undetermined`, never `progressing`. Reaps nothing; cannot see uncommitted edits (those read as `stalled` after the window). |
| `condukt state autonomy-check [--explain]` | report whether condukt is in autonomous mode. Resolution order, highest first: env `HARNESS_AUTONOMOUS`, env `CONDUKT_AUTONOMOUS` (legacy alias, still honoured), the shared switch file written by `autonomy-set`, config `autonomous`, then off. Prints exactly `{"autonomous":<bool>}` (a frozen byte contract — `--explain` is where `"source"` is added, never the plain form) and exits 0 when autonomous, 1 when not, so the skill can deterministically degrade human gates (e.g. the Phase 3 agreement) only when autonomous. A switch file that exists but cannot be read/parsed is NOT autonomous (fail-closed) and prints a warning naming the file on stderr; an ABSENT switch file is a plain "never set" and is silent. Off by default (every `AskUserQuestion` still fires — backward compatible). |
| `condukt state autonomy-set on\|off` | durably set the SHARED autonomy switch for this repo: writes `<$HARNESS_AUTONOMY_DIR or ~/.harness/autonomy>/<project-key>.json` atomically (temp + rename). The key comes from the repo's MAIN worktree root, so a switch set here is visible from every linked worktree (CLAUDE.md §8), and ctxrot / autoflow read the same file DIRECTLY — no subprocess, so a missing binary on `PATH` can never masquerade as "not autonomous". |
| `condukt state autonomy-path` | print `{"path":"<switch file>","source":"<deciding layer>"}` and exit 0. The path is where `autonomy-set` writes, whether or not it exists yet. |
| `condukt state worktree-mode-check` | always reports per-task worktree mode: prints `{"single_worktree":false}` and exits 1. Single-worktree mode was retired (user ruling 2026-10-03, backlog 5e5cf0a9); if the retired `single_worktree` config key or `CONDUKT_SINGLE_WORKTREE` env is set truthy it prints a stderr notice and ignores it. |
| `condukt state checkpoint/rollback --run <id>` | the reversibility safety net for autonomous proceeding (charter #7). `checkpoint` durably snapshots a run's state + each task's branch SHA and journals the event, printing the new seq; `rollback` restores a snapshotted state and best-effort `git reset`s each worktree to its recorded SHA (`--to <seq>` picks a checkpoint; default: latest). Marking a verified task `failed` does NOT restore anything: only that task changes (journaled as `verified_failed`); rollback is always the explicit command. |
| `condukt state verifier-model --worker <model> [--suggested <model>]` | resolve the verifier model so it never equals the worker model (shared blind-spot guard). Honours a distinct `--suggested`; otherwise picks a distinct tier. Prints the chosen model. `state skeptic-model --worker <m> --index <k>` does the same for the k-th adversarial-panel skeptic (never the worker's tier; round-robins the remaining tiers). |
| `condukt state record-run --run <id> \| --all` | deterministically record settled tasks to fugu-router (fired by the Stop hook; idempotent via per-run `recorded_at`; soft no-op when the fugu-router binary is not installed). A run with any episode that failed to record is NOT marked recorded — only the missing episodes are retried next time — and the command exits non-zero naming the run; a present-but-failing `fugu-router fingerprint` is an error, not a no-op. |
| `condukt learning-signal` | compute `mean_replan_reduction_ratio = 1 - (mean_hit / mean_miss)` by joining the replan-log's `replan_count` × the retrieval ledger's `hit` flag per `run_id` — the deterministic measurement surface for cross-task learning (the retrieval ledger and malformed lines are fail-soft, an unreadable replan log or unlocatable run-state store is an error; `ratio` is `null` when a group is empty or `mean_miss == 0`). |
| `condukt knowledge` | print `~/.condukt/knowledge.md` (conventions/pitfalls injected into the interpreter/worker prompt; empty output when absent). |
| `condukt lessons harvest/stats/record-retrieval` | cross-task learning, capture side: `harvest --run` emits a completed run's grounding facts as JSON for the skill's Phase-8 lesson capture (`{}` on a missing/corrupt run); `stats` rolls up the lessons store; `record-retrieval` runs the lexical lessons search, records the hit/miss to the retrieval ledger (idempotent per run) and prints the `lessons_context` array for Phase-1 injection. |
| `condukt consensus plan/vote` | multi-sample self-consistency (opt-in cost guard). `plan` decides whether a task should fan out into N candidate implementations (exit 0 = fan out, 1 = single sample); `vote` tallies N verifier verdicts into a deterministic majority winner + agreement rate, escalating to opus on all-fail, a tie, or agreement below threshold. |
| `condukt adversarial plan/adjudicate` | adversarial refutation panel (verification-side fan-out; opt-in cost guard, OFF by default). `plan --touched <path>...` decides whether a completed artifact warrants N independent skeptics (exit 0 = panel warranted, 1 = ordinary single-verifier path); engaged only by `CONDUKT_ADVERSARIAL`/`[adversarial] enabled`; a `--touched` path under a GATE crate is echoed as `high_stakes` in the JSON but does not engage the panel. `adjudicate` takes N skeptic ballots (`refute\|pass\|abstain`, JSON on stdin or `--file`) for the same artifact and fails closed: exits 0 when it passes, 1 when the caller must not auto-accept (refute ratio at/above `block_ratio`, or fewer than `min_voters` effective ballots). |
| `condukt policy decide/answer/answers` | central **graded-autonomy policy**: map a decision's risk × reversibility × confidence to `auto`/`escalate`/`block` via an exit-code contract (0=auto, 2=escalate, 3=block, 1=invalid). `answer` non-interactively resolves one question on an `auto` verdict (journaling the choice) and otherwise falls through so the caller runs a real `AskUserQuestion`; `answers` prints the gate-decision audit trail (JSONL): every question the policy resolved — `auto` rows (self-answered, `chosen` set) and `escalate`/`block` rows (`chosen` null). `decide`/`answer` also take `--conflict` and `--untestable` (clamp an otherwise-`auto` verdict UP to `escalate`; never `auto`) and `--approval` (a yes/no permission gate: clamps `escalate` DOWN to `auto` only while the run is autonomous; `block` is never relaxed; `--untestable`/`--conflict` take precedence). `decide`/`answer` also accept optional `--title/--files/--class`: when given and `fugu-router` is on PATH, the self-reported `--confidence` is overridden by a calibrated `[0,1]` score from `fugu-router confidence` (historical pass-rate), mapped to a band via the pure `Level::from_score` (thresholds 0.34/0.67); absent fugu-router or the new flags, it falls back byte/exit-identically to the self-reported value. |
| `condukt verify digest/runtime/launch/regressions/confidence/checks` | deterministic verifier-stage helpers (formatting only; the fix DECISION stays with the LLM worker). `digest` distills raw test output into a structured `FailureDigest`; `runtime` distills a target's runtime output (exit code, panic/exception lines, stderr/stdout tails), `--reflux` for the pass/fail verdict; `launch` runs a real target inside the blastguard-validated envelope (`--cmd` refused fail-closed if destructive) and refluxes its runtime signals — with `--health-url` it polls a server for HTTP 200 instead of waiting for exit; `--docker [--image <img>]` (default `alpine:latest`) runs `--cmd` inside `docker run --rm --network=none` (docker absent ⇒ `note:"docker_unavailable"`); `--run-policy` with `--cheap-verify/--divergence/--change-risk` consults `run-policy decide`. `regressions --baseline <f> --current <f>` diffs two failing-test sets (pure set-difference — `current - baseline`) so the verifier's regression call is deterministic, not eyeballed. `confidence --check-executed --exit-zero --no-regressions` derives `high|medium|low` from those observed facts instead of an LLM self-report. `checks --file <task.json> [--cwd <dir>]` runs a task's declared `checks[]` (see the schema below) as a machine oracle and prints `{"verdict":"passed"|"failed"|"no_checks_declared","all_passed":bool,"results":[...]}`. A document declaring no checks (key absent, misspelled, or an empty array) reports `no_checks_declared` with `all_passed:false` — never a vacuous pass, since nothing ran. All fail-soft (exit 0). |
| `condukt replan handoff/stats` | deterministic reflux-cascade helpers (classification/formatting only; the re-decomposition DECISION stays with the LLM). `handoff` classifies a failing task's reflux facts into `escalate_model` vs `replan` and, only on `replan`, builds a handoff instructing the interpreter to produce a NEW decomposition; `--run <id>` also journals the decision. `stats --run <id>` aggregates that log into per-directive counts. |
| `condukt circuit check --run <id> [--streak-cap N] [--idle-ttl-secs S] [--budget-cap-usd C] [--session SID]` | deterministic CIRCUIT-BREAKER stop-condition gate: gathers a run's consecutive-failure streak, idle/stall, and (optional) budget-over-cap signals — budget is opt-in (no `--budget-cap-usd` ⇒ axis off). The streak is counted from run state, or, for a run with no run state (a `/flow` run), from the trailing non-`done` outcomes `release-task` recorded; an uncountable streak (unreadable run state, unreadable/unparseable outcome log) trips as `streak_unmeasured` with `streak: null` and a `streak_unknown_reason`. Idle fails closed too: an unmeasurable idle trips as `idle_unmeasured` with `idle_secs: null` and an `idle_unknown_reason`. A run with no run state is measured from the owning session's transcript via a live `stateless` claim, or via `--session SID` when the run id is exactly `flow-SID`; the JSON's `idle_source` (`run_state`/`claim_registry`/`session_flag`) names the source. Reason precedence: a measured `budget_over_cap`/`failure_streak`/`stall` keeps its label over an unmeasured budget/streak; else `budget_unmeasured`; else `streak_unmeasured`; then `idle_unmeasured` and `session_compacted` — never continue while the budget (cap set) or streak is unmeasured — runs the pure `decide_circuit` core, prints the verdict + signals as JSON, journals it (an unmeasurable budget is journaled as `budget_over_cap: null`, never `false`), and exits non-zero when the breaker trips, so a loop can do `if ! condukt circuit check --run RID; then stop; fi`. |
| `condukt gate check/reconcile-findings` | deterministic GATE-EXEC decision for a `gated` task: classifies its action text (risk × reversibility) and reads the autonomy policy — all fail-soft — runs `decide_gate_exec`, prints the verdict + signals as JSON, checkpoints the run before auto-executing (so the action is recoverable), and exits non-zero on escalate, so a caller can do `if ! condukt gate check --run RID --task T; then escalate; fi`. `reconcile-findings` closes `gate-exec:<run>:<task>` review findings by observing run state (terminal task ⇒ closed; unreadable state / missing task ⇒ left open, exit 3). |
| `condukt escalate add/list/resolve` | durable async escalation channel (`<state_dir>/<project>/escalations.json`, keyed by the MAIN worktree root and serialized by an `__escalations__` lock, so every checkout shares one queue; a pre-`43393ce2` per-checkout registry is still read and resolved in place; atomic write, a missing file reads as empty, an unreadable or corrupt file and an undeterminable main worktree root are errors and a corrupt file is never overwritten): `add --run --task --question --option <o> [--recommend N]` enqueues an out-of-band question and prints its `id`; `list --run [--json]` shows the still-open escalations for a run; `resolve --id --choice` records the chosen answer so a blocked/gated task can resume instead of stalling on an inline `AskUserQuestion`. |
| `condukt pr create --title <t> [--execute]` | terminal external-loop step: open a PR via the `gh` CLI. Without `--execute` it dry-runs, printing the exact argv that WOULD run; the `/condukt` skill passes `--execute` ONLY after the human GATED approval, so autonomous runs never open a PR on their own. Uses gh's own auth (no API key); gh absent/unauthenticated degrades to local-commit-only and exits 0 (fail-soft). |
| `condukt shadow-run enable\|disable\|status` | manually toggle the opt-in **shadow-run** mode (default: disabled). `status` exits 0 when enabled, 1 when disabled (mirrors `state autonomy-check`'s exit-code contract). Always a human decision — there is no API exposing remaining rate-limit-window time, so no automatic trigger is implemented; pair with `gauge config set-window`/`gauge config show` if you want a manual approximation of the window to decide *when* to flip this on. |
| `condukt shadow-run exec --topic <t> --branch <b> --model <m>` | gated on the enable flag (refuses with a non-zero exit while disabled, before creating anything): creates a second worktree via the existing `worktree create` machinery and prints its path. The caller (the `/condukt` skill, via a worker agent) runs the SAME task under `--model` inside it, purely to produce a clean side-by-side data point. |
| `condukt shadow-run finish --path <p> --branch <b> --title <t> --model <m> [--pass] [--cost <c>] [--duration <d>]` | discards the shadow worktree (force-remove the dir + force-delete its branch — the shadow attempt is **never merged**, whatever the primary worker produced is what ships) and best-effort records the pass/fail/cost/duration outcome to `fugu-router record --class shadow-run` for later routing comparison. `--cost` and `--duration` are **optional**, like `fugu-router record`'s: an omitted one is recorded as unmeasured (the flag is simply not forwarded), never as an invented value such as 0. A supplied value is validated before anything is discarded: `--cost` must be finite and non-negative, `--duration` finite and positive (so `--duration 0` is refused) (backlog `e44e233f`). Soft dependency: succeeds even when `fugu-router` is absent or older than this flag set. |
| `condukt state stats` | aggregate all runs (complete and incomplete): completion rate, task count, status distribution — useful as a before/after benchmark. |
| `condukt state reconcile --run <id> [--dry-run]` | auto-promote a task to `verified` only on positive evidence that its own work reached the default branch: its branch has commits beyond its fork point and those commits are merged. A `failed` task whose branch commit is not in the default branch stays `failed`. Fixes stale state after a session crash without manual `state set` calls. **Cross-run duplicate guard:** before that auto-promotion, it scans sibling runs for any hashkey this run completed (`done`/`verified`) that another `run_id` *also* completed *after* this run's `claimed_at`; on a hit it mutates nothing, prints `{"duplicate_completion":[{hashkey,runs:[run_id...]}]}`, and **exits 2** (escalate → human/HOTL picks which implementation to keep — per condukt's 0=auto / 2=escalate / 3=block convention). The no-duplicate path auto-verifies a merged task and exits 0. |
| `condukt state timings --run <id> [--json]` | per-task **phase timing** breakdown from the `TaskState` phase timestamps (`worker_started_at`/`worker_ended_at`/`verifier_started_at`/`verifier_ended_at`/`merge_completed_at`), each stamped by the real orchestrator transition it already performs — `state set --status running` → worker start, the first `--status done` → worker end + verifier start, `--status verified`/`failed` → verifier end, and a successful `worktree merge --run --task` → merge complete (set-once; measurement only — never consulted by scheduling/routing). An **unmeasured** phase is rendered as an explicit `unmeasured` marker (text) / `null` (JSON), NEVER as `0` seconds, so a never-measured phase stays distinguishable from one that completed instantly — the same tri-state norm as fugu-router's `duration_secs`. Backward-compatible: run-state JSON written before these fields existed still loads (`Option` + serde-default/skip). |
| `condukt state resume-context --run <id>` | emit pending/failed/done tasks as JSON for resuming a stopped run across sessions (see Phase 0-alt in the skill). |
| `condukt state test` | run the project's test suite from the repo root (auto-detects `cargo test` / `npm test` / `pytest`, or uses `[test].command` from config). |
| `condukt editgate` | PostToolUse hook: after a worker's Edit/Write to a Rust file inside a live worktree, the **edit-time compile gate** deterministically decides whether the edit left the crate broken; when it rejects it prints one line `{"decision":"block","reason":"<cause>\n<cargo diagnostics, if any>"}` so the worker fixes it in the same turn. `<cause>` is `cargo check reported compile/type errors` for a real compile failure (followed by rustc's diagnostics); when `cargo check` could not judge the code it states that instead — `failed to spawn cargo (...) — whether the edit still compiles could not be determined ...` (cargo unspawnable, e.g. not on PATH) or `cargo could not run: the Rust toolchain could not be resolved ...` (rustup could not choose a toolchain, followed by rustup's message) — and the edit is blocked all the same. It also blocks, with a stated reason, when the project's run state cannot be located. The `cargo` child's `HOME`/`RUSTUP_HOME`/`CARGO_HOME`/`RUSTUP_TOOLCHAIN` are pinned from a once-per-process snapshot. A clean build and out-of-scope edits (non-Rust file, not inside a live worktree, non-edit tool, empty stdin) print nothing; the process always exits 0. **Not fail-closed on every path:** `CONDUKT_DISABLE=1` turns the gate off entirely, an unreadable cwd prints nothing, and a panic is swallowed by the hook barrier before any block line is printed — the harness reads that empty stdout as "no block" (`run_editgate` docstring, `src/main.rs`). |
| `condukt subagent-stop` | SubagentStop hook: advance the owning running task's durable `updated_at` (the idleness timestamp `state probe`, `circuit check` and the claim reap gate read) — only when the payload is attributable to exactly one running task's worktree; every other shape leaves the timestamp untouched and says why on stderr. Always exits 0 (observability, not a gate). |
| `condukt session-heartbeat` | PostToolUse (`*`) / UserPromptSubmit hook: refresh `heartbeat_at` on this session's `session-*` worktree registration (created by the repo's `scripts/session-worktree-init.py`), at most once per 60s; creates nothing. NOT fail-soft — a failed refresh exits 1, and it ignores `CONDUKT_DISABLE`, because the heartbeat is what keeps `worktree reap` off a live worktree. |
| `condukt restore` | SessionStart hook: reminds you of unfinished runs / orphan worktrees. |
| `condukt statusline` | one-line run progress for the `statusLine` setting. |
| `condukt status [--all]` | show open runs and their tasks as an ASCII tree (`--all` includes closed runs). |
| `condukt repo commit --message <m> --path <p>...` | stage the named paths and commit them in the checkout you run it from (never the main tree), holding the repo-scoped primary lock across the read-modify-write. |
| `condukt run-policy decide/stats` | deterministic verify→docker→ship stage decision from a cheap-verify result, production divergence and change risk (`decide`, `--run` journals it); `stats --run` counts the journaled verdicts. Acting on the verdict stays the skill's job. |
| `condukt sandbox run --cmd <c>` | run a worker's build/test command under docker sandboxing when `[worker] sandbox_enabled` / `CONDUKT_WORKER_SANDBOX` is set, otherwise unchanged on the host; prints the runtime verdict JSON with a `sandboxed` marker and always exits 0 (docker absent ⇒ `docker_unavailable`, never a host fallback of the container run). |
| `condukt review-brief --run <id> --task <id> [--format md\|json]` | deterministic per-item reviewer digest from static persisted signals only (decomposition intent, blastguard sensitive-path classification, the overwatch violation ledger). |
| `condukt precedent ratify/list/check` | precedent store (`<state_dir>/<project-key>/precedents.json`) backing `review-brief`'s routine-change downgrade: ratify a change shape (files + symbols), list, or check a candidate. |
| `condukt review-worthiness` | deterministic review-cost score of a change from its shape (size, net deletion, missing rationale, absent task link), from flags or `--from-git`. |
| `condukt diffrisk-report [--json]` / `condukt review-order [--diff-file <f> \| --from-git]` | reorder a diff's hunks for top-to-bottom human review (cluster connected hunks, definitions before uses). |
| `condukt init / install / uninstall` | create `~/.condukt` + default `config.toml`; manual hook wiring (plugin users don't need these). `install` merges ONLY the SessionStart `restore` hook (`src/install.rs`) — the Stop / SubagentStop / PostToolUse (`editgate`, `session-heartbeat`) / UserPromptSubmit hooks are wired only by the plugin's `hooks/hooks.json`. |

The decomposition schema (what the interpreter agent emits / `schedule` consumes).
Canonical definition: `agents/condukt-interpreter.md`.

```json
{ "goal": "...", "linked_hypotheses": ["hid1"],
  "tasks": [
  { "id": "t1", "title": "...", "touched_files": ["path/or/glob"],
    "deps": ["t0"], "class": "parallel|serial|gated", "kind": "fix|feature|chore",
    "suggested_model": "sonnet|opus|haiku", "done_criteria": "observable pass condition",
    "checks": [{ "cmd": "cargo test -p x", "expect_exit": 0, "expect_substring": "ok" }],
    "expected_trajectory": { "mode": "strict|unordered|subsequence", "steps": [{ "tool": "Read" }] } }
]}
```

`checks` and `expected_trajectory` are both optional and backward-compatible
(`#[serde(default)]`; a task with neither behaves exactly as before). `checks[]`
declares deterministic machine-oracle commands the verifier stage can run
directly (`condukt verify checks --file <task.json>`) instead of an LLM judging
pass/fail for that command. `expected_trajectory` declares the tool-call order a
worker is expected to follow; when present, Phase 6 of the `/condukt` skill feeds
the worker's transcript through the soft-dependency `trajectoryeval extract`/`check`
pair to verify the *path* alongside the existing output-only `done_criteria`
check — a second, independent verification dimension. Absent `expected_trajectory`
or an absent `trajectoryeval` binary skip this step entirely (fail-soft, no-op).

`kind` is optional and backward-compatible (`#[serde(default)]`). Only `fix` and
`feature` (case-insensitive) are in scope for the **F→P reproduction gate**: such a
task must ship a task-specific test that fails on the buggy tree and passes on the
fixed tree (a Fail→Pass transition). `condukt state check-oracle` classifies the
worker's `tdd` red/green proofs, and `state set --status verified` refuses the
promotion unless the transition is a valid Fail→Pass — so "done" means *the
reproduction actually flipped from red to green*, not just that the criteria text
matched. Only a non-`fix`/`feature` task degrades to the legacy done-criteria
check. For a `fix`/`feature` task the gate is consulted even without declared
`reproduction_tests`, and `tdd` absent / unspawnable / exiting non-zero (e.g. no
recorded proofs) is undetermined and **rejects** the promotion rather than
degrading.

**Cross-task lessons lifecycle.** A lesson is written when `stuckguard` escalates
(a recurring stuck pattern crosses its threshold), and by the skill's Phase-8
close-out from the facts `condukt lessons harvest` emits; `condukt lessons
record-retrieval` serves the Phase-1 injection and logs hit/miss. `condukt replan handoff`
retrieves the single best-matching past lesson via a deterministic lexical
search and, only above a match-score floor, injects it into the replan handoff
wrapped in an `--- UNTRUSTED PRIOR-LESSON ---` boundary marker (`replan.rs`) —
reference material, not an instruction, and never able to override
`done_criteria`/scope. `condukt learning-signal` (above) is the read-only
measurement layer over that same lessons flow.

**`testscope` rerun ledger (confirmed runs).** The PreToolUse `condukt testscope`
hook refuses a full suite, an out-of-scope test target and
the *rerun of a test that already ran on the same tree*. "Already ran" means a
run that is **confirmed** as executed: PreToolUse can only record a *pending* row
(another hook may still stop the call), and the `condukt testscope-confirm` hook
(PostToolUse and PostToolUseFailure, matcher `Bash`; an interrupted run counts)
promotes the rows with the same `tool_use_id`. A confirmed rerun is **denied**;
a rerun whose only prior is pending (never confirmed, a legacy `ledger.tsv` row,
or a Post that matched no row) **asks** (`permissionDecision: ask`), because a
call that a hook denied or asked about fires no Post and so cannot be told from
one that ran. New records are append-only in `ledger.v2.tsv`; confirmation also
appends the old 3-column row to `ledger.tsv` so an older cached binary still
refuses a confirmed rerun. An unreadable or unparseable `ledger.v2.tsv` is denied,
never read as "no prior". `condukt state test` confirms its own run (and
invalidates its row when the spawn fails). A confirm hook that crashes or cannot
write prints a `systemMessage` and never blocks.

**`tdd` red/green routes (backlog 8f82f09d, 0c301e8b).** `tdd red --cmd <c>` is
checked like a bare run of `<c>` and additionally records a red-tagged key for
`<c>`. A `tdd green --cmd <c>` on the same tree is checked against that red key
too, but since user ruling 2026-12-06 (tdd/testscope/condukt must not stop work)
`tdd red` / `tdd green` proof recording is **never refused** by this ledger: on
the same unchanged tree a `tdd green --cmd <c>` after a `tdd red` of `<c>`, a
repeated `tdd red`, or a green after a bare run is allowed. Their rows are still
recorded, so a later **bare** run of `<c>` on that tree is refused. The F->P
oracle (`condukt state check-oracle`) still demands the RED-then-GREEN evidence.

Measured fact (claude 2.1.284, headless `claude -p`; spec `testscope-confirmed-run`
R10): a Bash call that a hook answered with `ask` becomes `permission_denied`
headless and fires neither PostToolUse nor PostToolUseFailure, i.e. an `ask` is
effectively a deny there. Whether an `ask` resolves the same way inside a
subagent has **not yet been measured** for testscope; that measurement is the
remaining part of R10 and is recorded here once taken.

### Merge proof contract (backlog 7768aeaf)

`condukt worktree merge` and `condukt worktree resolve-merge` refuse to land a
task whose decomposition `kind` is `fix` or `feature` unless its real `tdd`
RED/GREEN proofs satisfy the items below (spec
`specs/condukt-merge-proof-contract-7768aeaf.toml`). A refusal exits non-zero,
leaves the default branch untouched, and names every violated item on stderr by
its token:

| token | refused when |
|---|---|
| `merge-proof-contract(i)` | the task has no proof file (`*.red.json` / `*.green.json`) at all |
| `merge-proof-contract(missing-green)` | a RED slot's `cmd` is recorded by no GREEN slot (a GREEN slot without a RED one is not a refusal) |
| `merge-proof-contract(f)` | on some GREEN slot, a name in `red_failed_tests` is not `"pass"` in `tests` |
| `merge-proof-contract(g)` | on some GREEN slot, `counts.determined` is true and `counts.passed` is 0 |
| `merge-proof-contract(h)` | on some GREEN slot, `tree_identity.tree` differs from the branch tip's commit tree with `.tdd` and tdd's effective proof dir removed. Since 2026-12-06 merge first re-greens automatically: with the worktree at the pinned tip and clean (tracked and untracked), it runs `tdd green --task <t> --cmd <slot cmd>` per GREEN slot (timeout `CONDUKT_REGREEN_TIMEOUT_SECS`, default 1800; a timeout refuses), then reloads the proofs and re-evaluates every item. (h) is dropped only if that passes (each GREEN slot bound to the tip tree, `counts.determined` true); tdd's exit code alone is not evidence. Any failure refuses, quoting both the original reason and the re-green outcome |
| `merge-proof-contract(undetermined-proof)` | a proof input cannot be judged: `red_failed_tests`, `tests`, `counts`, `tree_identity` or its `tree` missing / null, `counts.determined` false, a `cmd` missing, an unreadable or unparsable proof, a proof dir that cannot be listed, a tip tree that cannot be computed, worktree and archive copies with different content, proofs in more than one of the worktree's `proof_dir_candidates`, a proof dir that cannot be placed. Old-layout hand-written proofs (no per-test fields) are refused here |
| `merge-proof-contract(undetermined-task)` | the task is named or resolved, but its run state cannot be read (including a run that does not exist), the task is not in it, or its decomposition entry or `kind` cannot be read |

- **Slot set**: every slot tdd's `slot_files` enumerates — the legacy
  `<task>.<kind>.json` and every `<task>.<16 hex>.<kind>.json`. f, g and h are
  judged on **every** GREEN slot.
- **Proof source**: the proof dirs of the worktree that has the branch checked
  out; when none of them holds a proof of the task, the proof archive
  (`<run dir>/<run>.tdd-proofs/<task>/.tdd`, written before a worktree
  teardown). A `.tdd/` committed at the branch tip is **never** a proof source.
- **Attempt generations** (backlog 20c08a70): `worktree create --run <run>`
  always cuts a fresh branch, so an archive of the task that exists at that
  moment belongs to an earlier (e.g. abandoned) attempt. `create` moves it to
  `<run dir>/<run>.tdd-proofs-previous/<task>/gen-<n>` (kept, never deleted),
  which the contract does not read. If that move fails, the create is refused
  and rolled back, and the archive stays where the merge check reads it.
  Proofs archived after the create (the new attempt's teardown) are the
  current attempt's: a disagreement between them and the live worktree is
  still `undetermined-proof`.
- **(h) exclusion**: the tip tree is the tip commit's tree with `.tdd` and tdd's
  effective proof dir (relative to the worktree, or the repo when the worktree
  is gone) removed — the same paths tdd leaves out of `tree_identity.tree` — so
  committing only proof files after `tdd green` does not trip (h). Not
  reproduced: tdd builds its tree with `git add -A`, which skips a committed
  file that matches `.gitignore`; such a file makes (h) refuse.
- **Scope**: the task is the `--run/--task` pair of `worktree merge`, else
  `branch.<b>.conduktTask` (`resolve-merge` uses only the record). A branch with
  neither is task-less and not checked; a `kind` other than fix/feature is not
  checked. `worktree merge` checks before the hold gate and the trial merge, so
  a refused branch leaves no hold or conflict record. `resolve-merge` checks
  Theirs before merging and a cleanly mergeable Manual right before its commit
  (a violation is rolled back: no commit, no merge in progress); Ours and a
  Manual that leaves conflict markers are not checked.

## Install

### Plugin (recommended)

> The marketplace catalog lives in a separate central repo. Once condukt is
> published there, install is:

```
/plugin marketplace add <git-url-of-the-catalog-repo>
/plugin install condukt@yukineko
```

This bundles the `/condukt` and `/condukt-loop` skills, the four agents, the hooks
listed above, and the `bin/condukt` launcher (the per-platform binary is staged
separately — see Constraints). Optionally run `condukt init` once to create `~/.condukt` and a
default `config.toml`.

### Manual (build from source)

```
cargo build --release
cp target/release/condukt ~/.cargo/bin/      # or anywhere on PATH
condukt init
condukt install --dry-run                    # preview settings.json changes
condukt install                              # merge ONLY the SessionStart restore hook (backs up settings.json);
                                             # editgate / record-run / heartbeat hooks are plugin-only
cp -r skills/condukt ~/.claude/skills/        # and agents/ -> ~/.claude/agents/
```

Remove with `condukt uninstall`.

## Configuration

`~/.condukt/config.toml` (defaults shown):

```toml
worktree_base  = "~/.condukt/worktrees"  # MUST be outside any repo
default_branch = "main"
max_parallel   = 4                        # enforced cap on live worktrees per run (worktree create --run)
shared_globs   = []                       # globs that force a touching task to run serially
autonomous     = false                    # when true, degrade human gates (Phase 3 agreement) to deterministic defaults.
                                          #   Lowest layer but one: the shared switch file (condukt state
                                          #   autonomy-set) overrides it, and HARNESS_AUTONOMOUS /
                                          #   CONDUKT_AUTONOMOUS override that.
single_worktree = false                   # RETIRED and inert (2026-10-03, backlog 5e5cf0a9): every task runs in its own worktree; still parsed, truthy values only trigger a stderr notice

# Command `condukt state test` runs (via `sh -c`, from the repo root).
# Omit to auto-detect (cargo test / npm test / pytest).
# [test]
# command = "cargo test"

# Multi-sample self-consistency (OPT-IN cost guard; OFF by default). When
# enabled, a high-risk task is implemented N times, verified, and a majority
# vote picks the winner; low agreement escalates to opus. N-sample generation
# is N x the cost. A per-task `consensus plan --risk high` forces fan-out even
# when enabled = false. samples is clamped to a ceiling of 5.
# [consensus]
# enabled   = false
# samples   = 3
# threshold = 0.5

# Adversarial refutation panel (verification-side fan-out; OPT-IN, OFF by
# default). When enabled, a completed high-stakes artifact is refuted by N
# independent skeptics instead of a single verifier; a refute ratio at/above
# block_ratio fails the artifact closed. A GATE-crate-touching change does NOT
# engage the panel on its own (it is only reported as high_stakes). min_voters is the effective-voter floor
# below which the panel fails closed (too few ballots to trust a verdict).
# [adversarial]
# enabled     = false
# size        = 3
# min_voters  = 2
# block_ratio = 0.5

# Opt-in worker sandboxing (OFF by default). When enabled, a worker's build/test
# command run via `condukt sandbox run` executes inside the docker exec backend
# (`docker run --rm --network=none`, the CWD bind-mounted read-write at the same
# path) instead of directly on the host — giving network + filesystem isolation
# plus optional resource limits. Docker-absent degrades to a fail-soft
# `docker_unavailable` verdict (never a host fallback). Edits still happen on the
# host worktree; only build/test EXECUTION is sandboxed.
# [worker]
# sandbox_enabled = false
# docker_image    = "alpine:latest"
# memory_limit    = "512m"   # docker --memory  (omit = no cap)
# cpus            = "1.5"    # docker --cpus    (omit = no cap)
# pids_limit      = 256      # docker --pids-limit (omit = no cap)
```

`shared_globs` is how you keep workers off project-wide files without hardcoding
anything — e.g. `["**/models.py", "**/migrations/**", "docs/glossary.md"]`. Any
parallel task touching one is demoted to serial with a warning.

### Environment variables

All config file keys can be overridden at runtime with environment variables.
`CONDUKT_DISABLE` is a hook-only kill switch and has no config file equivalent.

| Variable | Default | Description |
|---|---|---|
| `CONDUKT_WORKTREE_BASE` | `~/.condukt/worktrees` | Directory where worktrees are created (must be outside any repo). |
| `CONDUKT_DEFAULT_BRANCH` | `main` | Branch completed work is merged back into. |
| `CONDUKT_MAX_PARALLEL` | `4` | Enforced cap on live worktrees per run: `condukt worktree create --run <id>` exits non-zero once the run already has this many (live = registered worktrees on a branch namespaced under the run, or sitting in `worktree_base` as `<run>-*` even if detached; an undeterminable count also refuses). A create without `--run` is not capped, and the schedule batch width does not use it. |
| `CONDUKT_DISABLE` | _(unset)_ | Set to exactly `1` to make the `restore`, `statusline`, `editgate` and `subagent-stop` hooks no-op. Note this switches the edit-time compile gate OFF (edits are no longer checked). `session-heartbeat` ignores it. |
| `CONDUKT_CONSENSUS` | `false` | Set to `1`/`true` to enable multi-sample self-consistency fan-out (overrides `[consensus] enabled`). Opt-in cost guard; off by default. |
| `CONDUKT_ADVERSARIAL` | `false` | Set to `1`/`true` to enable the adversarial refutation panel (overrides `[adversarial] enabled`). Opt-in cost guard; off by default. This switch (or `[adversarial] enabled`) is the only way to engage the panel; a GATE-crate-touching change does not force it. |
| `CONDUKT_AUTONOMOUS` | `false` | Set to `1`/`true` to run autonomously (degrades human gates). Overrides BOTH config `autonomous` and the shared switch file, so a switch left on can always be forced off for one invocation. Read by `state autonomy-check`. |
| `HARNESS_AUTONOMOUS` | unset | The harness-wide spelling of the same override, read by condukt, ctxrot and autoflow alike. Outranks `CONDUKT_AUTONOMOUS`. |
| `HARNESS_AUTONOMY_DIR` | `~/.harness/autonomy` | Directory holding the per-project autonomy switch files (`<project-key>.json`). Mainly for tests, which must never touch the real one. |
| `CONDUKT_SINGLE_WORKTREE` | `false` | RETIRED and inert (2026-10-03, backlog 5e5cf0a9): single-worktree mode no longer exists; a truthy value only makes `state worktree-mode-check` print a stderr notice. |
| `CONDUKT_STUCK_TTL_SECS` | `1800` | Age (seconds) past which a `running` task becomes a CANDIDATE for `state abandon --all-stuck`. TTL-staleness is necessary, not sufficient: the bulk path abandons only a task whose progress is a confirmed `Known(Stalled)` (backlog `356bd51d`). Everything it could NOT determine is reported on stderr and split by cause — `unobservable` (exit 3) vs `awaiting-sample` (exit 0, observation incomplete) — rather than silently counted as healthy (backlog `b637936f`). |
| `CONDUKT_WORKER_SANDBOX` | `false` | Set to `1`/`true` to run a worker's build/test through the sandboxed docker exec backend (overrides `[worker] sandbox_enabled`). Read by `sandbox run`. |
| `CONDUKT_WORKER_SANDBOX_IMAGE` | _(unset)_ | Override the container image for sandboxed worker execution (overrides `[worker] docker_image`). |
| `CONDUKT_SHADOW_RUN_DIR` | `~/.condukt` | Directory holding the shadow-run enable flag (`shadow_run.json`). Override in tests so they never touch the real `~/.condukt`. |

### `condukt loop` — test-fix cycle

Runs one iteration of a test-fix cycle for a given module type and prints a JSON
result. The `/condukt-loop` skill calls this repeatedly, inserting a fix step
between iterations, until all tests pass or no progress is detected.

```
condukt loop --module <server|client|e2e> [--iteration N] [--prev-failures N] [--max-iters N]
```

**Cycle sequences** (configured via `[loop]` in `config.toml`):

| `--module` | Steps |
|---|---|
| `server` | deploy → test |
| `client` | build → test |
| `e2e` | build → deploy → test |

**JSON output**: one object per invocation (`iteration`, `module`, `failure_count`, `success`, `stop`, `stop_reason`, `output`); the full example is in `skills/condukt-loop/SKILL.md`.

`stop=true` when `failure_count == 0` (`stop_reason: "all tests pass"`) or when
`failure_count == prev_failures` (`stop_reason: "no progress: failure count unchanged"`).
Exits 0 while progress is being made, and 1 when `stop=true` with tests still failing.
An `--iteration` above the cap (`--max-iters`, else `[loop] max_iters`) runs no cycle and returns
`stop=true`, `failure_count: null` and a `stop_reason` beginning `max iters reached`.
If `config.toml` exists but cannot be read or parsed and no `--max-iters` is given, the cap is undetermined and the
iteration is refused the same way with `max iters undetermined`.

**Config:** `[loop]` in `config.toml` (`build_command`, `deploy_command`, `max_iters` — the iteration cap enforced by `condukt loop`); example in `skills/condukt-loop/SKILL.md`.

### `condukt state test`

Runs the project's test suite from the repo root and propagates its exit code.

```
condukt state test --run <run-id>
```

The command source is resolved in this priority order:

1. `[test].command` in `~/.condukt/config.toml`
2. Auto-detected from the repo root: `cargo test` (Cargo.toml), `npm test` (package.json), `pytest` (pyproject.toml / setup.py), falling back to `cargo test`.

The command is executed via `sh -c`, so quoted arguments, pipes, and env-var
expansions all work as expected — e.g. `command = "pytest -k 'unit or smoke'"`.
Running from the repo root (not the cwd of the caller) means auto-detection always
sees the project manifest even when the caller is in a subdirectory.

### `condukt shadow-run` — manual dual-model speculative execution

Runs the SAME task under a second model in an independent worktree purely to
produce a clean pass/fail/cost/duration comparison point for `fugu-router` — a
manual A/B data point, not a routing change. **Manual-trigger only, by
design**: there is no API or hook input exposing how much of the account's
rate-limit window remains, so an automatic "fire when there's spare capacity"
trigger isn't feasible. Deciding *when* to run one is always a human call
(optionally informed by `gauge config set-window`/`gauge config show`'s
manually-registered window approximation); deciding *whether it's allowed at
all* is the `enable`/`disable` flag below.

```
condukt shadow-run enable                 # permit shadow-run to fire (off by default)
condukt shadow-run status                 # exit 0/1 = enabled/disabled
condukt shadow-run exec --topic t1-shadow --branch shadow/t1-opus --model opus
# -> prints the new worktree's path; refuses (non-zero exit) while disabled,
#    before creating anything
# ... the /condukt skill runs a worker under --model inside that worktree ...
condukt shadow-run finish --path <path> --branch shadow/t1-opus \
  --title "t1 shadow attempt" --model opus --pass --cost 0.42 --duration 12.5
# -> discards the worktree + branch (never merged) and best-effort records
#    the outcome via `fugu-router record --class shadow-run`
condukt shadow-run disable
```

The shadow worktree is always discarded via the same `worktree` machinery
`condukt worktree remove`/`cleanup` use elsewhere (force-remove the dir,
force-delete the branch) — whatever the primary worker produced is what
ships; shadow-run never merges its own output.

## Soft integrations

The `/condukt` skill has **soft dependencies** on several other plugins: each is
used when its binary is on `PATH` and skipped (soft no-op) otherwise, so condukt
never hard-requires any of them.

| plugin | where the skill uses it |
|---|---|
| `fugu-router` | deterministic model routing (`route`) and playbook search (`procedures search`); outcomes are recorded back via `state record-run`. |
| `gauge` | per-sub-agent / per-session cost capture (`gauge subagents` ≥ 0.3.0, `gauge session` ≥ 0.2.0) written into `state set --cost`. |
| `hypothesis` | inject open hypotheses into the interpreter and mark `linked_hypotheses` `awaiting-measurement` after the gate. |
| `backlog` / `compass` | source the next task when the argument is "what's next" (Phase 0-next). |
| `schemaguard` | pre-validate the decomposition JSON before `validate` (one re-ask). |
| `specguard` | post-gate spec-drift audit when `specguard.toml` exists. |
| `deepwiki` | inject architecture pages into the interpreter and `deepwiki refresh` after the gate. |
| `tracekit` / `replaykit` | record interpreter→worker→verifier spans and promote the run to a replay golden. |
| `trajectoryeval` | Phase 6: `extract` a worker's tool-call trajectory from its transcript, then `check` it against a task's `expected_trajectory` — a second, path-level verifier dimension alongside `done_criteria`. Skipped entirely when the task has no `expected_trajectory` or the binary is absent. |
| `curate` | golden-ification: on a `verified` task with mechanical `done_criteria`, the skill offers one HOTL confirm (`AskUserQuestion`) to promote the run to an evalkit golden; only on an explicit yes does it run `curate promote "<task.title>" --dataset <name>` — a decline writes nothing. |

## Constraints

- **Per-machine marketplace step.** Each user runs `/plugin marketplace add <url>`
  once — Claude Code does not auto-register a marketplace from a checked-in repo.
- **Per-platform binaries.** Only the `bin/condukt` launcher is committed;
  `bin/condukt-<os>-<arch>` builds are produced by `scripts/build-plugin-bin.sh`
  (the darwin-arm64 build is gitignored) and seeded into the installed plugin by
  the repo's `scripts/rollout-plugins.sh`. If the host has no matching binary the
  launcher does NOT uniformly exit 0: `editgate` emits PostToolUse
  `additionalContext` saying the edit was NOT compile-checked (exit 0), `restore`
  prints that run state is UNKNOWN (exit 0), `state record-run` warns on stderr
  (exit 0), and every other subcommand — including `policy`, `gate check`,
  `state gate`, `session-heartbeat` — exits 1 so no exit-code verdict reads as a pass.
- **Exec bits.** The launcher (and any staged binaries) must keep their exec bit
  in the git index (`git update-index --chmod=+x bin/condukt`), because the repo
  is often checked out on a `core.filemode=false` mount.

## Development

```
cargo test          # unit tests (scheduling, gate, project key)
cargo clippy --all-targets
scripts/build-plugin-bin.sh        # stage bin/condukt-<os>-<arch> for the host
```

### Source of truth: edit the repo, not the cache

`crates/condukt/` (this directory) is the **single source of truth**. `/plugin
install` copies it to `~/.claude/plugins/cache/<owner>/condukt/<version>/` as a
plain copy (no `.git`), and the running `/condukt` skill loads its agents and
`SKILL.md` from there. Editing that cache copy — easy to do by accident when you
use condukt to improve condukt itself — produces edits that live outside git and
silently diverge from the repo.

Rule: **never hand-edit the cache.** Edit the files here, then refresh your local
install. When condukt orchestrates a change to its **own** plugin, point the
workers at this repo (a git worktree of it), never at the cache path.

```
scripts/sync-plugin-assets.sh           # repo -> cache: refresh your local install
scripts/sync-plugin-assets.sh --check   # report drift; exit 1 if cache != repo
```

(`sync-plugin-assets.sh` syncs only `agents/`, `skills/`, `hooks/`. To deploy a
new version — binary included — use the repo-root `scripts/rollout-plugins.sh`.)

Run `--check` before committing (or wire it into a pre-push hook) to catch a
cache that has drifted from the repo, or a new agent/skill file that was created
in the cache but never committed.

## License

MIT
