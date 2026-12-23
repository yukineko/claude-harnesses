The **SessionStart** hook injects pending work as context when a session opens.

To drain the whole queue automatically, use `/flow` instead.

## Use the subcommands

- `add` — Append a task (`--repro-test`); see **File only with a reproducing test**. On a GitHub `origin` the row is merged into main (never pushed, user ruling 2026-12-07) before the issue is created; see **`add` lands the row on main before the issue**. A blastguard task (tag `blastguard`, or a title starting with `blastguard`, case-insensitive) must carry `--tag fail-open` or `--tag false-positive`; otherwise it is refused with a non-zero exit before the repro runs and before any gh/store write (user ruling 2026-11-14, so the weekly metric `scripts/blastguard-discovery-rate.py` has no unclassified items)
- `list` — List the store's tasks, filterable by `--tag` / `--status` (`pending` / `done` / `failed` / `cancelled` / `claimed` / `ruled-deferred` (legacy rows written by the abolished `defer`; never written now); `open` is not a status; `claimed` is derived) and `--json`. For a repo store `--project` is an assertion, not a filter — see **Scope**
- `next` — Print the next highest-priority pending task that carries a reproduced repro, as JSON (`--claim` reserves it — see below)
  - `--claim` re-runs the candidate's stored repro at HEAD before handing it out (see **No deferral** below): reproduced → handed out; not reproduced / not demonstrated → **auto-cancelled**, then the next candidate; undeterminable for an infrastructure reason → the claim is refused (non-zero, row untouched)
- `done <id>` — Mark a task done **with evidence**: `--test CMD --red-rev REV` (`--reason fixed|already-fixed|obsolete`), `--doc-only COMMIT`, or `--duplicate-of ID`. Exactly one of those forms is required. A bare `done <id>` is refused
  - **`done` does not execute RED** (user ruling 2026-11-08: 「backlog doneのRED実行はそもそも全面廃止でいい」). There is no temp worktree, no overlay of HEAD's test files, and no run at `--red-rev`. Only the GREEN run at HEAD executes, with its exit status, `<N> passed` check and refusal on anything undetermined unchanged. `--red-rev` is still required; a rev that does not resolve to a commit, or is not an ancestor of HEAD, is refused (no build needed). The resolved rev is recorded **as a claim only** in `closure.red`: `rev`, `executed = false`, `kind = "not-executed"` and a `note` quoting the ruling, with no `exit`. Such a closure never reads as a verified RED: `audit-closures` classes it `green-only` and `list` shows `closed:green`. `--red-overlay` was removed (there is no overlay any more; passing it is a usage error). Older closures with an observed RED (`exit`, `kind = "behavioural"`) still load unchanged.
- `fail <id>` — Mark a task failed (`--reason`). It defers the re-run by 2 days
- `cancel <id> --reason R` — Close as "decided not to do it": terminal, never requeued, recorded as a `discard` closure, no test needed
- `defer <id>` — **Abolished** (user ruling 2026-11-13 「保留はありえない実証されないならclose,実証されたらopen」): always refused non-zero, nothing written. There is no deferral state
- `recheck [--id ID]` — Re-run the stored repro of every open row (`pending` / `failed` / legacy `ruled-deferred`, rows under a live lease skipped) and resolve it: reproduced → stays open (a legacy `ruled-deferred` row becomes `pending`); not-reproduced / not-demonstrated / no recorded repro → auto-cancelled (a `discard` closure recording verdict, cmd, rev, exit code and output tail verbatim; the mirrored issue is closed as by `cancel`); undeterminable → row untouched, named on stderr, non-zero exit after the rest. One `<verdict>\t<action>\t<id>` line per row
- `audit-closures` — Read-only classification of every terminal row's closure evidence (`--json`); never writes the store
- `overlap` — Group queued tasks by declared `touched_files` scope (advisory; undeclared scopes listed separately)
- `edit <id>` — Update a task's title / tags / notes / status; `--repro-test CMD` replaces a pending task's repro (see **File only with a reproducing test**). An edit given `--tag` or `--title` whose result is a blastguard task without `fail-open` / `false-positive` is refused with the store unchanged (the `add` check); `--notes` / `--status`-only edits of legacy untagged rows still pass
- `sync` — Reconcile the store against its GitHub issues (one-way, local wins). It is report-only unless `--apply`. With `--only both` it reads each locally-open mirrored row's issue state via `gh issue view`; a row closed remotely is planned for reopen, and a `gh` failure or unparsable output is reported as UNDETERMINED with a non-zero exit (never "0 to reconcile"). `--only both|create|close|body` selects which arms run. `--limit` truncates the plan to that many tasks
- `session-start` — SessionStart hook: inject pending tasks as context
- `install` / `uninstall` — Wire/remove the SessionStart hook in `~/.claude/settings.json` (standalone use)
- `merge-driver` — git merge driver for the task store — see below
- `lock {acquire,release,status,heartbeat,probe}` — Manage the per-project exclusive lock `~/.backlog/locks/<project-slug>.lock`. `probe` judges the holder's progress (git HEAD + transcript growth). Only a `stalled` holder may be reaped by `acquire`. While the lock is held (active or heartbeat-stale), `next --claim` from any session other than the holder is refused with a non-zero exit. A claimer without `CLAUDE_CODE_SESSION_ID` is refused too, and so is any claim while the lock file is unreadable
- `driver {register,heartbeat,unregister,status}` — Announce/observe a project's queue drivers WITHOUT excluding them. `heartbeat` also refreshes this session's `next --claim` leases


## Install as a plugin

The plugin's `hooks/hooks.json` registers the SessionStart hook (`backlog session-start`).
The registered hook's timeout is 10s.
`backlog install` is for standalone (cargo) use: it merges a `SessionStart` group into `~/.claude/settings.json` (idempotent, ownership-marked).

## Store writes need a linked worktree

`add` / `done` / `fail` / `edit` / `cancel` / `recheck` / `sync --apply` are **refused** (non-zero exit,
nothing written) when the store lies inside the *primary* working tree of a git repo, so run them
from a linked worktree (`git worktree add …`).
If git cannot say which kind of checkout this is, `add` is refused too.
`list` works in the primary tree.
`next --claim` is allowed there too and leaves `git status` clean — except that a candidate whose repro no longer reproduces must be auto-cancelled, which writes the store, so in the primary tree the claim is REFUSED (non-zero, nothing written) and names the candidate; run `next --claim` or `recheck --id` from a linked worktree.
The SessionStart hook skips its requeue in the primary tree and says so.

## `add` lands the row on main before the issue

User ruling: 「backlog addの時点で台帳も更新される。mainにいく、issueができる」.
When `remote.origin.url` is a GitHub remote and the store is in a linked worktree, `add` runs in this order:

1. The row is written to the worktree's store (no issue fields yet).
2. The row is put on the branch checked out in the primary tree (normally `main`).
   `add` builds a commit whose only change is that store file (the branch's store plus this row).
   It **merges** that commit from the primary tree (`git merge --no-ff`) and checks the row is on the branch.
   It does NOT push (user ruling 2026-12-07, "backlog addのpushは禁止して"): the row stays on the local branch until the user pushes.
3. Only then does `add` run `gh issue create`.
4. If the issue is created, its number and URL are recorded on the row (`updated_at` unchanged).
   The row is then merged again, so main's row carries the issue number.

If step 2 fails, `add` creates **no issue** and exits non-zero with the reason.
Failures include: a merge already in progress in the primary tree (left untouched), a detached or unborn primary branch, or a failed or conflicting merge.
The row stays only in the worktree store.
Only a failed merge of `add`'s own commit is aborted.
If step 4 fails after the issue exists, `add` exits non-zero and names the issue number.

If `gh` is absent or fails, the row is still on main, `add` prints `GitHub issue NOT created`, and exits 0.
`backlog sync --apply` mirrors it later.
A non-GitHub remote never merges or creates an issue.
A store in no git repository (pinned outside any checkout) is not landed; its issue is created as before.

## Run standalone from cargo

```sh
cargo install --path .
backlog add --title "Fix X" --project "$PWD" --priority p1 \
  --repro-test "bash tests/repro_fix_x.sh"                  # file an item ONLY if the committed test fails at HEAD
backlog list --status pending                                # see the queue
backlog next                                                 # pick the next item
backlog done <id> --test "cargo test -p x" --red-rev <rev>  # resolve it (GREEN at HEAD; rev is recorded, RED is not run)
backlog done <id> --doc-only <commit>   # or: a doc-only ancestor commit
backlog done <id> --duplicate-of <id>   # or: a duplicate
backlog fail <id> --reason "blocked"   # defer it 2 days (it comes back as pending)
backlog cancel <id> --reason "won't do"   # discard it (terminal, never requeued; recorded as a `discard` closure, no test needed)
backlog lock status         # who holds the project's lock
backlog install             # merge the SessionStart hook into settings.json
backlog uninstall           # remove it again
```

`install`/`uninstall` accept `--dry-run` to print the resulting settings without
writing.

## File only with a reproducing test

- `add` writes a task **only** when `--repro-test CMD` fails behaviourally at HEAD; the task lands
  `pending` with the reproduced repro recorded.
- Any other outcome is refused with a non-zero exit and nothing written to the store: no `--repro-test`,
  not reproduced, undetermined.
- **A RED procedure that can be committed (backlog b3e2bc7e)**: `scripts/check-test-weakening.py`
  blocks a test carrying `#[ignore = "RED: ..."]` with `ignore-added` (`#[ignore] attributes 0 -> 1`)
  even in a brand-new test file (observed 2026-12-23). The only new-file exemption is when every
  counted `#[ignore]` has a reason starting with `backlog` (`#[ignore = "backlog <id>: ..."]`), but that
  form is not the `"RED...` the id write-back below looks for. So: **do not add `#[ignore]`; commit the
  failing RED test as-is in a new test file** and file it with
  `--repro-test "cargo test -p <crate> --test <file>"` (no `-- --ignored`). With no `RED...`
  `#[ignore]`, the id write-back then fails with `error: ... no id-less #[ignore = "RED..."]
  attribute in the file` and exit 1, but **the row is already filed and is not rolled back** (do not
  re-`add`). The write-back is only silently "skipped" for `pytest` / script repros (below).
  The rest of this bullet describes the write-back when the test was committed with
  `#[ignore = "RED: ..."]` (e.g. with an acknowledgment in the commit message).
- If the RED repro does carry `#[ignore = "RED: ..."]`, file it with
  `--repro-test "cargo test -p <crate> --test <file> -- --ignored"`. Once filed, `add` writes the
  minted id back into the file the repro names with `--test <file>` (git-tracked
  `tests/<file>.rs` or `tests/<file>/main.rs`; several are narrowed by the `-p` package's
  `Cargo.toml` `name`), turning `#[ignore = "RED..."]` into `#[ignore = "RED(<id>): ..."]`
  (backlog 3d5285d5, user ruling 2026-11-16). Only the **working-tree file** is rewritten — it is
  not staged or committed (so the caller's index is not swept in; the caller commits it, and until
  then commands needing a clean tree such as `edit --repro-test` refuse). Only `#[ignore` attributes in
  code count (mentions in comments or string/char literals do not). If the repro has test-name
  filters (libtest substring match on the fn name), ONLY the `#[ignore]` of the test they select
  is a target: exactly one must be selected and it must be an id-less RED (another id, a non-RED
  reason, none selected or several selected all fail without rewriting). Only the fn name is
  matched, so a module-path filter such as `tests::red_a` selects nothing and fails without
  rewriting. Known residual: when exactly one tracked file matches, `-p` is not cross-checked
  against its `Cargo.toml` (the repro already ran under that `-p`); a `[[test]] path = ...`
  target outside `tests/` is not found and fails. A repro without filters
  rewrites only when the file holds exactly one id-less RED attribute. A target already carrying
  `RED(<id>)` (same id) is left unchanged. `pytest` / script repros have no
  `#[ignore]` convention: skipped with a stderr note (exit unchanged). Every other failure — a
  `cargo test` repro naming no or several `--test`, no or several matching files, unreadable or
  unwritable file, no id-less `#[ignore = "RED`, a selection above that fails — is not
  success: an `error:` line on stderr and exit 1. The row stays filed (do not re-add; write
  `RED(<id>)` by hand). No other file is guessed at.
- An already-filed task whose RED test is moved under `#[ignore]` gets its stored repro updated
  with `backlog edit <id> --repro-test "cargo test -p <crate> --test <file> -- --ignored"`.
  The command is run exactly as `add --repro-test` runs it (at HEAD in a temp worktree) and the
  same repro record is stored, but only on `reproduced`. `not-reproduced` / `undetermined`
  (including a run without `-- --ignored`, which executes zero tests) exit non-zero naming the
  outcome, and the store is left byte-identical. A task that is not `pending` is refused. Other
  flags in the same `edit` (`--title`, `--tag`, ...) are written only together with an accepted
  repro.
- An exit-0 run that executed ZERO tests is `undetermined`, not `not-reproduced` (refused with
  `repro outcome undetermined`): libtest output whose `passed + failed` summed over every
  `test result:` line (one per test binary) is 0 (an `#[ignore]`d test run without `-- --ignored`
  = `0 passed; 1 ignored`; a filter matching nothing = `filtered out`), or a `cargo test` exit 0
  with no `test result:` line. Non-libtest pytest / script output keeps its exit-code polarity.
- `next` / `next --claim` never hand out a row without a reproduced repro.
- A store holding a row with status `unconfirmed` or `needs-ruling` is refused by `list` and `next`,
  naming the row.
- `backlog audit-open [--json]` audits OPEN rows (pending / failed) as `has-test` / `no-test` /
  `undetermined`, read from the recorded repro.
- `audit-open` runs no test.
- Determined results go to the ledger `~/.backlog/audit-open/<project-slug>.json`.
- A determined row is skipped on later runs, even if a repro is added later.
- An undetermined row is re-examined on the next run.
- An unreadable ledger fails the command.

### No deferral: demonstrated → open, otherwise → closed

User rulings (2026-11-13): 「保留はありえない実証されないならclose,実証されたらopen」 and
「起票しますか?というのはもう聞かないこと。実証されたら起票、そうでないなら破棄。それは自動で実行していくこと。それを仕組みとしていれて」.

- An open row stays open only **while its stored repro still reproduces**. `next --claim` (for the
  candidate it is about to hand out) and `recheck` (for every open row) re-run it and decide.
- The re-run has four verdicts (`evidence::RecheckVerdict`):
  - **reproduced** — a behavioural failure (cargo `test result: FAILED`, pytest exit 1, script exit 1
    or 3..=125). Stays open.
  - **not-reproduced** — exit 0 with at least one test run. Auto-cancelled.
  - **not-demonstrated** (environment unavailable / cannot even be started) — script exit 2 (this repo's
    script convention for "environment unavailable", e.g. `no v9fs dir` from
    `scripts/tests/blastguard-2287ebae-v9fs-target.sh`) or 126/127; exit 0 with zero tests run
    (`0 passed; 0 failed`, a filter matching nothing, a cargo run with no `test result:` line); pytest
    exit 4/5; a stored command that no longer parses or is off the allowlist; a script no longer tracked
    at HEAD. Auto-cancelled.
  - **undeterminable** (infrastructure) — a timeout (including a cargo lock wait), a signal (script exit
    >= 128 or no exit code), a spawn failure, a failed git query, a dirty checkout, a bad
    `BACKLOG_TEST_TIMEOUT_SECS`, a build/compile failure (a broken HEAD must never mass-close tickets),
    a non-zero cargo run with neither `test result: FAILED` nor a build marker, pytest exit 2/3 or a build
    marker. **Never auto-cancelled**: `next --claim` refuses (non-zero, row untouched) and `recheck`
    leaves the row and exits non-zero (CLAUDE.md §3).
- Filing uses the same boundary: `add --repro-test` / `edit --repro-test` write only on reproduced. A
  script exit 2 (formerly read as RED) is not-demonstrated and refused, i.e. discarded.

`add` derives a **content hashkey** from the title and project (title trimmed →
Unicode NFKC → lowercased → runs of whitespace collapsed to one space →
leading/trailing punctuation stripped, folded with `project` via 64-bit FNV-1a
into a 16-hex-digit key), and rejects the add when either of the following is true. `done` never
blocks a re-add of the same title:

- an existing `pending` or `failed` task already has that hashkey, or — in a repo
  store, where the store's repo is every row's identity — the same normalized title
  under a label that is not a real different repo here (e.g. another machine's path;
  if whether it is cannot be determined, the add is refused too), or
- `condukt` (looked up in the plugin cache first, then on `PATH`) is found and `condukt state is-claimed --hashkey <h>` exits 0
  (another live session holds a claim on it). Exit 1 counts as "not claimed"
  only when stdout also carries `"claimed": false`. Any other outcome — `condukt`
  not found or failing to spawn,
  an exit code other than 0/1 (for example 3 = claim registry unreadable),
  exit 0/1 without the matching `claimed` field,
  exit 1 with `"claimed": true` (exit code and field disagree), termination by signal, or no
  answer in time — means the claim check could not be made, and the `add` is
  **refused** with the reason (a possible duplicate of a live claimed task
  cannot be ruled out). "Cannot determine" is never read as "not claimed".

Each rejection can be bypassed intentionally with `backlog add --force`.

Each element of `backlog list --json` carries a `hashkey` field (computed from
title + project, not stored).

The store resolves per repo — `<repo root>/.backlog/tasks.toml`.

- **Reads apply no project filter:** every task in the file is in scope,
  whichever checkout wrote it.

  - In this repo's own store, pending-or-failed tasks by label: macOS 265, WSL 70, `C:/…` 5.

  Run this to re-measure:

  ```sh
  python3 -c "import collections,tomllib; d=tomllib.load(open('.backlog/tasks.toml','rb')); \
    print(collections.Counter(t['project'] for t in d['task'] if t['status'] in ('pending','failed')).most_common())"
  ```

  `--project` therefore becomes an **assertion** about which store you meant —
  naming this repo changes nothing, naming a different one is an error, not a
  filtered listing. `--all` is accepted.
- **A cwd with no repo above it has no store:** `add` and `list` refuse with
  the reason instead of falling back to the cross-project `~/.backlog`. `next` refuses the same way. To opt into a shared store anyway, pin `store_dir` in
  `~/.backlog/config.toml`; a pinned store may hold several projects, so there
  `--project` stays an ordinary filter.

The `project` field is still recorded — it says which checkout filed the task,
and `list` marks it `[project unresolved: …]` when that label was a guess — but
it no longer decides what you can see.

A store is two sibling files: `tasks.toml` (the live queue) and
`tasks.done.toml` (every terminal row — `done` or `cancelled`).
The done file of `.backlog/tasks.toml` is `.backlog/tasks.done.toml`.

- **Reads see the union:** readers return both files' rows.
  `list --status done`, `done <id>` and `edit <id>` see rows that live only in the done file.
  `sync` sees them too, and the near-duplicate scan does not offer a terminal row as a peer.
  The duplicate guard decides exactly as before: a `done` row does
  not block a re-add, wherever it is stored.
- **Terminal wins, and terminal is final:** when an id appears in both files
  (for example a git merge re-introduced a completed task as `pending` in
  `tasks.toml`), the terminal row is the one returned, once; `next` never hands
  it out. `edit --status pending|failed` on a `done`/`cancelled` task is refused
  with a non-zero exit, and `fail` on one is refused too; the task stays
  terminal. `done` on an already-done task is still an idempotent success.
- **A bad done file is an error, not an empty one:** a missing
  `tasks.done.toml` just means nothing was completed yet. One that exists but
  cannot be read or parsed makes `list` and `next` exit non-zero with an error naming that file — never a listing that silently lacks the done rows. `add`, `done`, `edit`, `fail` and `sync` exit non-zero the same way, and never write a store that would overwrite the done rows. The
  SessionStart hook injects a "store UNREADABLE" notice instead of an empty
  queue.
- **Writes partition:** every save writes the terminal rows to the done file and
  the rest to `tasks.toml`. Newly finished rows are appended, so a completion's git diff is
  a pure append. Rows already in the done file keep their position, and are rewritten in place only if their content changed (for example a `sync` stamp or a notes edit). The done file is written first and is not rewritten when nothing
  in it changed. `tasks.toml` is replaced atomically (fsync'd temp + rename). A
  crash between the two writes leaves the row in both files, which
  terminal-wins resolves.
- **Old binaries migrate on the next write:** a `done`/`cancelled` row still in `tasks.toml` is listed normally and
  moves to the done file the next time any command saves the store.

`.gitattributes` marks both `.backlog/tasks.toml` and `.backlog/tasks.done.toml` `merge=backlog`.
`backlog merge-driver <base> <ours> <theirs>` (git's `%O %A %B`) merges them per
task id instead of per line:

- the union of ids; a task deleted on one side (relative to base) and left
  unchanged on the other stays deleted; a task changed on only one side takes
  that side;
- the same id edited differently on both sides is a **conflict**: no side is
  picked, the driver exits non-zero. The same holds for edit/delete and for the same new id added with different content. `<ours>` is left untouched and git marks
  the file unmerged for a human;
- an input that does not parse is a non-zero exit with `<ours>` untouched;
- a row without a string `id`, a duplicate id in one input, or an unknown top-level key is also a non-zero exit
  with `<ours>` untouched. A clean result is written atomically.

Output is rendered with the same writer `backlog` uses when every row
round-trips through the task schema, so merging a store with itself is
byte-identical; rows carrying fields this binary does not know are kept (the
generic TOML rendering is used then).

Run this to configure the driver per repository:

```sh
backlog merge-driver --install   # run inside the repo
```

This copies the running binary to `<git common dir>/backlog/merge-driver` (shared by
linked worktrees, and outside the versioned plugin cache that `prune-plugin-cache.py`
deletes), then sets the repo's `merge.backlog.driver` to
`'<that path>' merge-driver %O %A %B`. The copy is a snapshot of the installing
version: re-run `--install` to refresh it. Any failure exits non-zero, and the driver
key is written only after the copy exists.

The store follows the checkout on purpose: `<repo root>/.backlog/tasks.toml`,
where a linked worktree counts as its own root.

`next --claim` takes a second, WIDER lock first, and records the claim in a
machine-global ledger keyed by project IDENTITY, not by store location:

- lock order, never inverted: `~/.backlog/claims/<slug>.lock` (project-wide),
  then `<store>.tasks.toml.lock` (this checkout)
- ledger: `~/.backlog/claims/<project-slug>.json`; a linked worktree normalizes to its main working tree, so every checkout of one project shares one ledger. `<project-slug>` is the same FNV-1a project hash `backlog lock` uses
- an entry (a **lease**) stops excluding once its holder has not been seen
  alive for 1h (`CLAIM_STALE_SECS`), so a dead claimant cannot strand a task
  everywhere. Entries are kept for 7 days for a human reading the file
- "seen alive" = the newer of the claim time and the holder's last lease
  heartbeat. `next --claim` records the claiming session
  (`CLAUDE_CODE_SESSION_ID`), and `backlog driver heartbeat --session-id S
  --project P` also refreshes S's still-live leases in P's ledger, so a driver
  heartbeating at least hourly keeps its claims however long the task takes
  (backlog 486e83ca). An already-expired lease is not revived. A lease with no
  session (an older binary's entry, or a claim outside a session) ages by claim
  time alone. If the leases cannot be refreshed (for example the ledger is unreadable) the heartbeat exits non-zero saying so; a
  malformed heartbeat field makes the ledger unparseable, which refuses claims
  rather than treating the holder as dead

Every undetermined condition on this path **refuses the claim** and exits
non-zero with the reason on stderr — never `no pending tasks` on exit 0, which
a driver reads as "there is no work". That covers: the ledger lock not being acquired, the ledger being
unreadable/unparseable, the tasks-file lock not being held, and a
project identity that cannot be resolved. A refusal is not an empty queue. The ledger directory not being creatable and the ledger being unwritable are refused the same way.

### The lease never touches the tracked store; `claimed` is derived

A claim (the lease) writes **only** the ledger. The tracked `.backlog/tasks.toml` is not
modified by `next --claim` for the lease (the one exception is the auto-cancel of a candidate whose repro no longer reproduces — the same store write as `cancel`, done only from a linked worktree; commit that store change), and SessionStart's requeue never rewrites rows on account of
claims — so claiming leaves the git worktree clean. `claimed` is a DERIVED status, decided per row from its stored status and its live lease (if any):

- a `pending` row with a live lease is shown `claimed`;
- a `failed` row with a live lease is shown `claimed` only if the lease was
  taken strictly AFTER the row's `updated_at` (a re-claim of an older failed
  task). A row updated at or after the claim — the claimant ran `fail` — is
  not shown `claimed`, and `--status failed` selects it;
- a `done`/`cancelled` row is never shown `claimed`.

This rule is display-only. Exclusion from `next` / `next --claim` is decided
by the live lease alone, so a task its claimant just failed is not listed `claimed`
yet is still not handed out until the lease ages out.

- `next --claim` prints the task with `"status": "claimed"`, as before.
- plain `next` skips leased tasks; `list` (text and `--json`) shows the
  derived status above. The status filter applies to the derived view: `--status claimed` selects the
  rows shown `claimed`. `--status pending` omits leased tasks.
- a row that an older binary persisted as `status = "claimed"` is read as
  `pending`; only a live lease excludes it. It is rewritten as `pending` the
  next time an unrelated command saves the store.
- Only `backlog unclaim <ID>`, run by the holder session, releases a lease.
  `done`, `fail` and `cancel` do not release a lease, and neither does `edit --status pending`. A leased
  non-terminal task stays excluded until the lease ages out (1h after the
  holder was last seen alive) or its holder runs `unclaim`.
- `ask park --task <ID> --question-file <F>` (fde-multiplex): records the question under `~/.backlog/asks/<project-slug>/` first, then releases the claim (a failed write keeps it). `next --claim` skips/refuses a task with an open ask, hands an answered task out before all other pending ones (then sets `consumed_at` on the ask), and exits non-zero if the ask store is unreadable.
- `driver register` is refused when live drivers for the project already fill `driver_slots` (top-level integer in `~/.backlog/config.toml`, default 2); an undeterminable live count or cap refuses too. The parallelguard load cap is not wired yet (TODO in `src/driver/slots.rs`).
- `unclaim <ID>` writes only the ledger (never the tracked store, so it is
  allowed from the primary tree): it removes the live lease on ID when
  `CLAUDE_CODE_SESSION_ID` equals the lease's session, and the task, still
  `pending`, is immediately claimable again. It is refused non-zero with the
  ledger unchanged, naming the case, when there is no live lease, the lease
  belongs to another session, the lease has no session id (holder
  undeterminable), the caller has no `CLAUDE_CODE_SESSION_ID`, or the ledger
  cannot be locked, read or written.
- `list`, plain `next` and `next --claim` locate the ledger the same way (the
  project identity, see above); outside any repo that identity is the
  canonical cwd. If the identity cannot be resolved (for example a dangling worktree
  `.git` link) or the ledger exists but cannot be read or parsed, `list` and
  plain `next` **refuse** (non-zero exit, reason on stderr, nothing on
  stdout) rather than show a possibly-claimed task as pending.
- the store-divergence check does not count leased tasks as queued work.

## Build and test

```sh
cargo test
```

Only the `bin/backlog` launcher is tracked in git.
It execs the per-platform `backlog-<os>-<arch>` binary placed beside it in the deployed plugin, and exits
non-zero (not 0 with empty output) when no build exists for the host.
