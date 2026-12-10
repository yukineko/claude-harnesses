A machine-load gate for Claude Code tool calls, plus a global subagent ledger. The
binary measures; no prompt sentence is involved.

The old per-session Bash/subagent in-flight pools (`acquire` / `release` / `reset`)
were removed by user ruling 2026-12-10 (`parallelguard-load-redesign`). Bash calls
are not counted. See `README.ja.md` for the full description.

* Overload = any PSI `some avg10` >= 60.0, or `MemAvailable` < 1048576 KiB. A load
  that cannot be measured is overload (fail closed).
* `parallelguard gate` (PreToolUse, every tool): waits up to
  `PARALLELGUARD_WAIT_BUDGET_MS` (default 5000) for headroom, else denies with a
  "retry" (`再試行`) message. `Task`/`Agent` also take a slot in a machine-wide
  ledger whose size is computed from the measured load.
* Cross-session FIFO queue (`src/queue.rs`, `$STATE_DIR/queue/queue.json`, keyed by
  `session_id`): a session denied for overload is enqueued first (the deny says
  `順番待ち` and `再試行`, with how many are ahead). Once load is fine, an empty queue
  behaves as before, the head is removed and proceeds, and anyone else is
  re-enqueued and denied. Tickets expire 90 s after `last_seen` or when the owner
  process dies. A head whose ledger acquire is then denied is put back at the
  FRONT (`Queue::enqueue_front`), not the tail. A missing `session_id` or an
  unreadable/corrupt/unlockable queue denies (never read as an empty queue).
* `post` (PostToolUse `Agent|Task`): binds the slot to the agent id for an async
  launch, otherwise releases it. `subagent-stop`: releases the agent's slot.
  `boundary` (SessionStart/UserPromptSubmit/Stop): reclaims dead/expired slots only.
* `parallelguard status` prints the load sample, the admission limit (unbounded under low load: all PSI some avg10 < 20 and MemAvailable >= 4 GiB, trial thresholds) and the ledger
  live count (UNKNOWN when unreadable); `parallelguard --protects` prints the
  protection statement.
* `rustc-wrapper` (cargo `build.rustc-wrapper`): caps machine-wide concurrent rustc via
  flock tokens (waits, never denies). If the token mechanism is broken it never runs
  unlimited: it degrades to one at a time (fallback flock -> abstract socket -> `/proc`
  scan). The `/proc` scan waits until no OLDER other `parallelguard rustc-wrapper`
  exists (age = `/proc/<pid>/stat` starttime, ties broken by smaller pid; this total
  order prevents waiters deadlocking on each other). Unscannable root, unreadable
  cmdline or unknown age all resolve to "wait". `PARALLELGUARD_RUSTC_TOKEN_MODE=procscan`
  The wait is bounded (default 600 s, `PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS`; a
  non-positive-integer value uses the default): on timeout rustc is NOT started, a
  message is printed to stderr and the wrapper exits 124.
  `PARALLELGUARD_RUSTC_TOKEN_MODE=procscan`
  forces this stage (`PARALLELGUARD_PROC_ROOT` overrides the scan root).
