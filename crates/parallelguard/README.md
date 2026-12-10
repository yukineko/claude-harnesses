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
  Slots are treated as locks, not as a ledger to trust (user ruling 2026-12-10: "do not rely on the
  ledger, look at the process; treat it as a lock"; "a lock only covers the launching period, after
  that just look at the process"). Each slot records a `session_dir` (the payload's `transcript_path`
  minus `.jsonl`) and is re-judged on every reclaim: dead owner -> release; a matching
  `session_dir/subagents/` meta.json with `"finished": true` -> release; no matching meta -> alive for
  30 s after registration, then released as a failed launch; meta present but not finished -> alive
  (no TTL); corrupt meta or unreadable `subagents/` -> alive (fail closed); slots without a
  `session_dir` keep the old owner + TTL rule. Observed: SubagentStop can end as `hook_cancelled`, and a
  subagent is not an OS process, so SubagentStop / PostToolUse release is only an early-release aid.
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
* `rustc-wrapper` (cargo `build.rustc-wrapper`): caps machine-wide concurrent rustc by
  scanning `/proc` (waits, never denies). **No lock file and no socket.** It orders the
  live `parallelguard rustc-wrapper` processes (itself included) oldest first (age =
  `/proc/<pid>/stat` starttime, ties broken by smaller pid) and waits, polling every
  200 ms, until it is within the first N. The wrapper stays visible in `/proc` until
  rustc exits, so no separate lock is needed, and a SIGKILLed process vanishes from
  `/proc` on its own (user ruling 2026-12-10: lock only during launch, then observe
  processes). Unscannable root, unreadable cmdline or unknown age all resolve to "wait".
  N = `PARALLELGUARD_RUSTC_TOKENS` or a load-derived value;
  `PARALLELGUARD_RUSTC_TOKEN_MODE=procscan` pins N to 1. `PARALLELGUARD_PROC_ROOT`
  (default `/proc`) is always honoured. Every wait is bounded (default 600 s,
  `PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS`; a non-positive-integer value uses the
  default): on timeout rustc is NOT started, a message is printed to stderr and the
  wrapper exits 124.
* Scope and shim (W2): when its turn comes, rustc runs as `systemd-run --user --scope
  --quiet --slice=parallelguard-build.slice -p MemoryHigh=<3/4 of MemTotal> -- <rustc> <args>`
  (`PARALLELGUARD_SYSTEMD_RUN` = path, `off` = no scope). A probe
  (`systemd-run --user --scope --quiet -- true`, success cached 60 s in the state dir) runs
  first; if scopes are unusable the wrapper degrades to limit 1 without a scope and prints a
  reason containing "systemd-run" and "縮退" to stderr. rustc's own failure after a good probe
  is passed through as its exit code. `boundary` on SessionStart rewrites the stable shim (a symlink to the native binary `bin/parallelguard-<os>-<arch>`, not an sh script: dash drops env vars whose names contain `-`; the binary acts as the wrapper when argv[0] is `rustc-wrapper`)
  `$PARALLELGUARD_SHIM_DIR/rustc-wrapper` (default `~/.parallelguard/bin`); `parallelguard
  cargo-setup` sets `[build] rustc-wrapper` in `$CARGO_HOME/config.toml` to it (other content
  kept, idempotent, refuses a foreign wrapper or broken TOML).
