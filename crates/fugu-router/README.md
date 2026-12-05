# fugu-router

**fugu-style per-model routing for Claude Code orchestration.**

[Sakana AI's fugu](https://sakana.ai/fugu-release/) hides a *trained coordinator*
that routes each request across a pool of specialized models by role
(Thinker / Worker / Verifier), then verifies and synthesizes their work. The
coordinator is learned (evolution strategy / RL).

We can't train Claude's weights. So fugu-router keeps the **shape** — a separate,
deterministic component that decides *which model runs which task* — but replaces
the *trained* judgement with **retrieval over outcomes**:

```
record outcomes ── episodes.jsonl ──▶ k-NN over similar past tasks
(model, pass?, cost)                    │
                                        ▼
                          cheapest tier that historically
                          clears the bar  →  suggested_model
```

This is the honest substitution discussed in `docs/AGENTIC-CODING-GUIDE.md`:
fugu *learns* the router; we *retrieve* a policy. Coarser (per-task, not
per-token), but it needs no API key and no embedding service.

> **`procedures` vs the `playbook` plugin.** fugu-router's `procedures search`
> subcommand retrieves *how similar verified tasks were solved* (k-NN over the
> outcome store) to seed condukt's interpreter. That is distinct from the
> standalone **`playbook` plugin**, which injects curated *knowledge notes* into
> a prompt. The subcommand used to be named `playbook` (hence the internal
> `playbooks.jsonl` store, kept for back-compat); it was renamed to `procedures`
> to remove that collision. `fugu-router playbook …` still works as a hidden alias.

## How it maps to fugu

| fugu | fugu-router |
|---|---|
| trained coordinator | deterministic policy over an episode store |
| agent pool / tiers | Claude tiers `haiku < sonnet < opus` |
| role assignment | per task: `worker_model` + independent `verifier_model` |
| "when to delegate / which model" | cheapest tier whose similar-task pass-rate clears the bar |
| learning (CMA-ES / RL) | retrieval + **online bandit** (Thompson sampling) over logged outcomes |

### Two kinds of learning, on purpose

- **Non-parametric (retrieval):** k-NN over recorded episodes. Instant adaptation
  (one example changes behaviour), fully interpretable, trivially correctable
  (delete a bad episode). Similarity is **semantic-ish** — suffix stemming + a
  domain concept lexicon (`semantic.rs`) bridge synonyms like login ↔ auth ↔
  session that pure lexical matching would miss.
- **Parametric/online (bandit):** Thompson sampling over a Beta(passes, fails)
  posterior per tier (`policy::decide_bandit`, toggled by `explore`). It draws a
  pass-probability for each tier and picks the cheapest that clears the bar, so
  an unproven cheaper tier gets *probed* under uncertainty and the policy updates
  from the result. This is genuine online learning of the reward — not just recall.

**Limit (stated plainly):** routing is per-task, not per-turn; there is no
hidden-state head routing and no neural weight update. The bandit learns the
*reward* (which tier pays off) online; it does not learn a deep representation.
Semantic bridging is lexicon-based, not embedding-based.

## Commands

```
fugu-router route --file decomp.json [--report route.json] [--mode fast|normal|high]  # set suggested_model per task; JSON to stdout
fugu-router record --title "..." --files a,b --class parallel \
                   --model sonnet --status verified --cost 0.12 [--mode fast|normal|high]  # feed an outcome
fugu-router suggest --files src/auth/login.ts "fix login validation" [--mode fast|normal|high]  # one-off
fugu-router confidence --files src/auth/login.ts "fix login validation"  # calibrated pass-probability in [0,1]
fugu-router procedures search --query "fix login validation" --files a,b --k 3
                                                             # k-NN over how similar verified tasks were solved
fugu-router stats [--json]                                   # per-model pass-rate / avg cost (measured only) + duration & cost coverage
fugu-router duration [--json]                                # alias of duration-outliers: duration coverage + per-class outliers
fugu-router import --episodes /path/episodes.jsonl [--playbooks /path/playbooks.jsonl] [--dry-run]
                                                             # merge another machine's stores (content-hash dedup)
fugu-router import --dedup                                   # dedup local stores in place
fugu-router sync [--pull-only | --push-only]                 # sync the record store with sync_repo (git)
                                                             # also runs automatically as the SessionEnd hook
fugu-router harvest [--repo P] [--window-days 3] [--lookback-days 60]
                                                             # turn aged merges into main/master into `merge` episodes
                                                             # (runs in the SessionEnd hook before `sync`)
fugu-router label "<title substr>" --verdict good|bad [--by human] | --latest
                                                             # human teacher signal (see below)
fugu-router audit-recent --class <C> --within <secs>         # exit 0 if a <C> episode was recorded in the window, else 1
fugu-router delegation-stats [--json]                        # fork vs inline (class flow-delegation) comparison
fugu-router duration-outliers [--json] [--threshold 1.5]     # per-class duration outliers (alias: duration)
fugu-router lessons add --kind error-pattern|convention --task-summary "..." --lesson-text "..." [--source-run R]
fugu-router lessons search --query "..." [--k 3]             # cross-project lessons store (JSON array)
fugu-router code-index build [--root P] [--if-stale]         # lexical symbol index over git-tracked .rs files
fugu-router code-index search --query "..." [--root P] [--k N]
                                                             # JSON array; absent index exits 3, unreadable exits 4
fugu-router fingerprint [--dir D]                            # SKILL.md corpus version stamp (see below)
fugu-router init [target]                                    # write fugu-router.toml (default ./fugu-router.toml)
fugu-router install|uninstall [--dry-run]                    # manual (non-plugin) hook wiring
fugu-router prompt                                           # UserPromptSubmit hook (injects a summary)
```

### `route` — the deterministic routing step

Reads a condukt decomposition, rewrites each task's `suggested_model` from
routing memory, and prints the same JSON. Pipe it straight into condukt:

```bash
condukt validate --file decomp.json
fugu-router route --file decomp.json --report /tmp/route.json > decomp.routed.json
condukt schedule --file decomp.routed.json
```

The `--report` file carries the extra advice condukt's schema has no field for —
notably `verifier_model` (an independent, usually different tier) — keyed by task id.

### `record` — the learning signal

After condukt verifies a task, log the outcome so the next run is smarter:

```bash
fugu-router record --title "<task title>" --files "<touched_files>" \
  --class parallel --model sonnet --status verified --cost 0.09
```

`--model` takes a routing tier (`haiku`/`sonnet`/`opus`) or a full Claude model ID.
A full ID is stored under its tier (`claude-opus-5-5` → `model: "opus"`) with the ID kept
as `model_id`, so routing learns from it; a bare tier records no `model_id` (the version
is unknown, not fabricated). A name with no recognizable tier (`claude-fable-5-1`, `gpt-5`)
is kept verbatim and stays outside routing. Legacy store lines carrying a full ID are
folded the same way on every read (`stats`, `route`, `import` dedup).

`--status` other than a pass-word (`verified|pass|passed|ok|true`) counts as a
non-pass. `--cost` is optional (read it from `gauge` if you want cost-aware routing).
Omitting it records the episode's cost as **unmeasured** (`cost_usd` absent), which is
excluded from every cost aggregate (`stats`, `delegation-stats`, the prompt summary,
cost-per-pass routing) rather than averaged in as `$0`. A negative or non-finite `--cost`
is rejected. A stored float `0.0` (the pre-0.1.41 writer's encoding of "unmeasured") reads
back as unmeasured, while `--cost 0` is a **measured** zero: it is stored as the integer `0`
(a form the old writer never produced) and reads back as `$0` (backlog `4fc130d3`)
.

Pass `--skill-fingerprint "$(fugu-router fingerprint)"` to stamp the episode with
the version of the SKILL.md corpus that produced it (stored as
`Episode.skill_fingerprint`, omitted when absent). Without it, a silent SKILL.md
edit that changes behaviour leaves the outcome unattributable to its cause; with
it, outcomes can be stratified by skill version and `evalkit canary` can diff two
versions' goldens.

`--duration <secs>` (optional) records the measured wall-clock duration for the
task — measurement only, never consulted by routing/scoring. `Episode.duration_secs`
is a **tri-state**: `None` = unmeasured (never conflated with a measured `0.0`),
`Some(x)` = a real measurement `x > 0`. **Omit `--duration` to record an episode as
unmeasured**; a non-positive value is **rejected** (non-zero exit) because `0` /
negative would be an unrepresentable/unmeasured measurement. On disk the field is
omitted entirely for unmeasured episodes; for back-compat, a legacy line that wrote
`duration_secs: 0.0` (the old encoding for "unmeasured") is read back as unmeasured
(`None`), never as a measured `0.0`. Unmeasured episodes are excluded from every
duration average (never folded in as `0.0`). `fugu-router stats` and `fugu-router
duration` (alias of `duration-outliers`) both print **duration coverage** as
`recorded/total` so the (historically low) recording rate is visible rather than
hidden behind averages.

`--delegation <fork|inline>` (optional, unset by default) tags the episode with
which subagent delegation strategy produced it, for a fork-vs-inline
cost/duration comparison (see `docs/design-delegation-strategy-measurement.md`
in the repo root). Free text, not validated — same looseness as `--class`.
Omit it for ordinary worker/verifier records unrelated to that comparison; it
is never consulted by `route`/`decide_bandit`.

### The mode axis (`fast` / `normal` / `high`)

`route` and `suggest` accept `--mode fast|normal|high`: a **deterministic
clamp applied after** the policy (`decide`/`decide_bandit`) has already
picked a worker/verifier pair. It never touches the learning logic itself.

- `normal` — identity (the backward-compatible default); the policy's pick
  stands unchanged.
- `high` — shift the worker one tier up, capped at `opus`.
- `fast` — shift the worker one tier down, capped at `sonnet` — `opus` can
  never be selected as worker or verifier under `fast`.

Under both `fast` and `high`, the verifier is **recomputed from the clamped
worker** via `policy::verifier_model` (never carried over unchanged); under
`fast` the recomputed verifier is additionally capped at `sonnet`.

Precedence: `--mode` flag > env `FUGU_ROUTER_MODE` > `config.toml`'s `mode` >
default `normal`. **An invalid value (env or config) is never silently
coerced to `normal`** — it is an explicit error with a non-zero exit.

A `gated` decision (`class=gated`, human-approved opus/opus) is a **no-op
under every mode**, mirroring `policy::downgrade_for_budget`'s own `gated`
no-op.

**Ordering: the mode clamp runs first, `downgrade_for_budget` (budget-pressure
downgrade) runs last.** Budget is a hard resource limit; mode is only a
preference, so budget wins. When a `mode=high` pick gets negated by budget
pressure, the rationale still shows both the upshift and the downgrade that
took it back — `downgrade_for_budget` appends to (never replaces) the
incoming rationale, so a high tier never silently disappears.

`record --mode <fast|normal|high>` (optional) tags the episode with the mode
it was routed under. Omitting it means "not recorded" — this is **never**
treated as `Some("normal")`; those are distinct facts.

### `confidence` — calibrated pass-probability

```bash
fugu-router confidence --files src/auth/login.ts "fix login validation"
```

Prints a single number in `[0,1]`: the k-NN neighbourhood's similarity-weighted
pass-rate (via `Episode::effective_pass`, so human `label`s count), the same
retrieval `route`/`suggest` use. Falls back to the neutral prior `0.5` when
there are fewer than `min_samples` neighbours — insufficient history is never
an error, just a maximally-uncertain answer. Pure and deterministic: same
store state + same inputs → byte-identical output, no LLM involved.

### `fingerprint` — version stamp for the SKILL.md corpus

```bash
fugu-router fingerprint                 # hash SKILL.md files under the cwd
fugu-router fingerprint --dir crates    # hash a specific subtree
```

Walks `SKILL.md` files under `--dir` (default cwd), hashes their sorted
relative-path + content with a std hasher, and prints a short stable hex.
Deterministic: the same corpus → the same hex, a changed/added SKILL.md → a
different hex. Feed it to `record --skill-fingerprint` (above).

### `label` — human teacher signal

`record`'s `pass` comes from the verifier judging *its own* sibling's work, so a
biased verifier can reinforce a bad routing choice. `label` lets a human correct
a recorded episode; the human verdict overrides `pass` in policy aggregation
(`Episode::effective_pass`), de-biasing the self-reinforcing loop (cf. Langfuse
Annotation Queues):

```bash
fugu-router label "add login" --verdict bad  --by human   # most recent title match
fugu-router label --latest     --verdict good             # the last episode recorded
```

`--verdict good|bad` sets the episode's `human_label`; the most recent match wins
(`--latest` ignores the title selector). A labeled-bad episode no longer counts
as a pass for its model in k-NN voting; a labeled-good one rescues a verifier
failure. Pass a title selector **or** `--latest`.

## What the statistics mean (`stats`, banner, `agent-record`)

Every indicator says what population it covers. "No data" is never printed or
stored as `0`: it is `unmeasured` in text and `null` / absent in JSON.

- **verifier vs merge churn.** `models.<tier>.verifier` (`n`, `passes`,
  `pass_rate`) covers scored episodes whose `class` is not `merge`, i.e. real
  verifier verdicts. `models.<tier>.merge_churn` (`n`, `clean`, `clean_rate`)
  covers `class == merge` rows written by `harvest`: "a merge landed and no
  fix/revert followed". That is churn, not a verdict, and is never pooled into
  the verifier pass rate. The legacy `count`/`passes`/`pass_rate`/`avg_cost_usd`
  keys now cover the verifier population only. The UserPromptSubmit banner shows
  the same split (`merge churn <model>` is its own line).
- **unmeasured vs 0.** A rate with `n == 0` is `null` (`unmeasured` in text),
  never `0` or `0%`. A model that has only merge rows reads
  `verifier pass rate unmeasured`.
- **`skipped_lines`.** Number of non-empty store lines that could not be parsed
  and were skipped. Always present in `stats --json`; text, banner and the
  `delegation-stats` / `duration-outliers` reports print a `skipped N` line
  when it is non-zero. `0` means every line parsed. An unreadable store is an
  error in report commands and a stderr warning in routing paths; it is never
  shown as an empty history.
- **`cost_per_verified_pass`** (`n`, `usd`). Over verifier episodes with a
  measured cost only: `usd` = sum of those costs / passes among them. `n` is
  the number of costed verifier rows (the coverage). `usd` is `null` when
  `n == 0` or when those rows contain no pass. Merge rows never contribute.
- **`agent-record` tokens.** The unscored subagent episode gets `tokens_input`,
  `tokens_output`, `tokens_cache_read`, `tokens_cache_creation`: sums of
  assistant `message.usage` deduplicated by `message.id`. When usage cannot be
  determined (no usage, an assistant message without usage, an unparseable
  transcript line) the fields are **absent**, not `0`, and a note goes to
  stderr. A counter missing from a message makes only that counter absent.
- **`agent_id`.** The SubagentStop payload's `agent_id`, stored on the episode;
  absent when the payload had none.
- Model names fold onto tiers through `harness_core::model_policy`
  (`canonical_tier`, banned names excluded); the subagent control list is
  `model_policy::CONTROL_SUBAGENT_TYPES`.

## Integration with condukt

condukt is the orchestration spine; fugu-router is its routing brain. The
`/condukt` skill calls `route` between `validate` and `schedule`, and `record`
after each verify. The coupling is **soft**: if the `fugu-router` binary is
absent, condukt falls back to the interpreter's own `suggested_model`, so nothing
breaks. See `crates/condukt/skills/condukt/SKILL.md`.

## Install

### Plugin
Bundles the `bin/fugu-router` launcher (the per-platform binary is built
locally — it is gitignored — and deployed by `scripts/rollout-plugins.sh`), the
`/fugu-router` skill, and four hooks, all declared in `hooks/hooks.json` and
resolved through `${CLAUDE_PLUGIN_ROOT}`:

- `UserPromptSubmit` → `fugu-router prompt`, which injects a one-block
  routing-memory summary when your prompt looks like coding work.
- `SessionEnd` → `fugu-router session-end-sync`. Claude Code gives SessionEnd
  hooks about 1.5 s, and the declared `timeout` does not raise that (measured
  2026-10-25: the old foreground `harvest; sync` was cancelled mid-push). So
  the hook writes a pending marker recording a pid under
  `~/.fugu-router/session-end-pending/`, spawns a fully detached worker (own
  session via `setsid`, stdin `/dev/null`, stdout/stderr to
  `~/.fugu-router/session-end.log`), and returns within milliseconds. The
  worker takes over the marker with its own pid and runs, sequentially,
  `harvest` (records `merge` episodes for merges into the cwd repo's
  `main`/`master` whose observation window has closed) and then `sync` (pulls
  the record store from `sync_repo` and commits+pushes local appends back),
  then removes the marker. With `sync_repo` unset, `sync` fails and records
  that in `sync-error.json`.
- `PreToolUse` (matcher `Agent|Task`) → `fugu-router agent-model`: when a
  sub-agent spawn names no `model`, sets one learned from condukt's verified
  episodes (every class except `subagent`, excluding unscored ones); prints
  nothing (the caller's default applies, with a one-line stderr reason) when
  there is no learned signal or the store is unreadable. Never blocks. Turn it
  off with `FUGU_ROUTER_AUTO_MODEL=0`.
- `SubagentStop` → `fugu-router agent-record`: appends one class-`subagent`
  usage episode per finished sub-agent, with the real model id read from its
  transcript. The stop payload carries no success signal, so the episode is
  recorded unscored (`outcome: "unscored"`) and never counts as a pass or a
  fail. Its `model_choice` is the spawn-time choice joined through the
  transcript's `.meta.json` `toolUseId` (`unknown` when it cannot be joined).
  An unreadable transcript, or one with no model id, records nothing.
  Claude Code runs the hook before the sub-agent's last assistant lines are
  flushed, so a transcript without a model id is re-read for up to 3 s.

Every pass/fail reader (`route`/`suggest`/`confidence`, the prompt summary,
`stats`' main table, and the `agent-model` hook) skips class-`subagent` and
unscored episodes. `stats` reports sub-agent usage separately, as counts per
tier and per `model_choice`, with no pass rate.

### Manual
```
cargo build --release
cp target/release/fugu-router ~/.cargo/bin/
fugu-router init                       # optional config
fugu-router install --dry-run          # preview settings.json change
fugu-router install                    # merge the UserPromptSubmit hook
```

⚠ `install` writes the **absolute path of the current binary** into
`~/.claude/settings.json`. That entry does not travel with the plugin and is
not refreshed by `scripts/rollout-plugins.sh`, so it silently rots the moment
the binary is moved, renamed, or removed — a hook whose command does not
resolve exits 127, and a `SessionEnd`/`SessionStart` hook's exit code and
stderr reach neither the agent nor the user, so it breaks dark rather than
red. This is not hypothetical: it is exactly how the sync hook was dead
between 2026-07-23 and 2026-08-26. Prefer the plugin install.
Remove with `fugu-router uninstall`. Set `FUGU_ROUTER_DISABLED=1` to no-op.

## Configuration

`~/.fugu-router/config.toml` — see `fugu-router.example.toml`. Key knobs:
`pass_threshold` (how sure before trusting a cheaper tier), `min_samples` (how
much history before leaving the cold-start prior), `sim_threshold` (how similar a
past task must be to count).

| Key | Default | Description |
|---|---|---|
| `store_file` | `~/.fugu-router/episodes.jsonl` | Episode store path (redirect to a git-tracked path to share across machines) |
| `playbook_file` | `~/.fugu-router/playbooks.jsonl` | Playbook store path (same; both stores can be git-tracked independently) |
| `sync_repo` | *(unset)* | Remote git repo URL for `fugu-router sync`. When set, `store_file`/`playbook_file` default to `<sync_dir>/{episodes,playbooks}.jsonl` |
| `sync_dir` | `~/.fugu-router/record-repo` | Local clone path for `sync_repo` |

### Sharing stores across machines

Two ways to share the stores across machines:

**`sync` (managed git remote).** Set `sync_repo` to a git repo URL; the stores
then default to `<sync_dir>/{episodes,playbooks}.jsonl`. `fugu-router sync`
runs, in this order:

1. **clone** if the sync dir is not a checkout yet (and stops there — nothing
   local to push);
2. **commit** whatever `record` appended. This has to come first: the store
   files live *inside* the sync dir, so they are always uncommitted
   working-tree modifications, and `git pull` refuses to run over those
   (`Your local changes to the following files would be overwritten by
   merge`). Committing is local-only, so it happens under `--pull-only` too;
3. **pull** with `--no-rebase` — fast-forwarding when it can, merging when the
   histories diverged. Divergence is the steady state here, not an edge case:
   the moment a second machine pushes, an `--ff-only` pull can never succeed
   again;
4. **push**, skipped only when the branch can be *established* to be level
   with its upstream. If that cannot be determined, it pushes anyway.

`--pull-only` / `--push-only` stop after step 3 / skip step 3.

The sync dir gets a `.gitattributes` declaring `episodes.jsonl` and
`playbooks.jsonl` as `merge=union`, written by `sync` if absent. Two machines
appending to the same JSONL put their additions adjacent at end-of-file, which
the default merge driver calls a conflict; `union` keeps **both** sides' lines.
Duplicates are recoverable (`import --dedup`, content-hash) — a dropped
episode is not.

If `sync` ends in an error, it writes `~/.fugu-router/sync-error.json` and the
`UserPromptSubmit` hook surfaces the failure on every prompt until a later sync
succeeds. This exists because `sync`'s only automatic caller is the detached
SessionEnd worker, whose exit code reaches nobody and whose stderr goes to a
log file — a non-zero exit there is not a signal anyone receives. A sync that
is **killed** cannot write that file; the pending marker covers it: the
`UserPromptSubmit` hook reports, immediately, any marker whose recorded
process is no longer alive (judged by liveness, not by age). A marker whose
process is alive is a sync in flight and is not reported unless it is older
than 15 minutes. An unreadable or unparseable marker or directory, or a
liveness probe that cannot decide, is reported as unfinished. If the hook
cannot write the marker at all, it writes `sync-error.json` instead, which
only a sync that actually succeeds clears.

Note that `sync_repo` is only read when the sync dir has to be **cloned**.
Once the checkout exists, pull and push follow its own `origin`; changing
`sync_repo` afterwards has no effect (use `git remote set-url`).

**Manual (`import`).** Point `store_file` and `playbook_file` at files inside a
git repo you manage yourself. On the receiving machine, after pulling, run
`fugu-router import --episodes /path/to/synced/episodes.jsonl` to merge. The
import deduplicates by content hash so pulling the same episode twice is safe.

`fugu-router import --dedup` rewrites the local stores in place, dropping any
exact duplicates (content-hash comparison; first-seen order is preserved).

### Path normalisation in `record`

`fugu-router record --files ...` normalises absolute file paths to repo-relative
paths at record time. For example, `/Users/yuki/src/harness/crates/x.rs` becomes
`crates/x.rs` when the current working directory is inside the harness repo. This
eliminates machine-specific path segments from the episode store so paths transfer
cleanly across machines and produce better k-NN file-token similarity.

## Cold start

With an empty store (or no similar episode — the bandit only explores once at
least one neighbour exists), routing uses a keyword prior biased **cheap** — start at the
floor and let the verifier's cascade escalation (haiku→sonnet→opus on a failed
check) buy up only the tasks that need it:

- design/refactor/migrate/security keywords → `opus` (high stakes win outright);
- a very wide blast radius (>10 touched files) → `opus`; a medium spread
  (6–10 files) → `sonnet`;
- rename/format/docs/typo → `haiku` (a wide trivial sweep of >5 files → `sonnet`);
- everything else (an ordinary small change) → `haiku`.

The independent verifier is likewise cheap for low-stakes work: an `opus` worker
is checked by `sonnet`, a low-stakes `sonnet` worker by `haiku`, and a `haiku`
worker by `sonnet` (one tier up, to keep the check independent). Serial/design
tasks still get an `opus` verifier. `gated` tasks are never auto-routed (human
approval).

Defaults reinforce the bias: `pass_threshold = 0.6` and `min_samples = 1`, so a
cheaper tier is trusted after a single mostly-reliable similar success, and the
Thompson-sampling explorer adds a small cheap-tier bonus so unproven cheap tiers
get tried first.

## License

MIT
