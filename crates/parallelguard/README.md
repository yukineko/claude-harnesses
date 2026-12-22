A machine-load gate for Claude Code tool calls, plus a global subagent ledger. The
binary measures; no prompt sentence is involved.

The old per-session Bash/subagent in-flight pools (`acquire` / `release` / `reset`)
were removed by user ruling 2026-12-10 (`parallelguard-load-redesign`). Bash calls
are not counted. See `README.ja.md` for the full description.

* Overload = any PSI `some avg10` >= 60.0, or `MemAvailable` < 1048576 KiB. A load
  that cannot be measured is overload (fail closed).
* `parallelguard gate` (PreToolUse): load stops only two kinds of call (user ruling
  2026-12-22): the main session's `Task`/`Agent` (a new subagent launch) and every tool
  inside a subagent (paused while overloaded; the deny says to retry the same
  operation, not to abandon the task). The main session's other tools (Bash, Read,
  TaskStop ...) are not blocked by load: they pass at once, wait nothing and touch
  neither the queue nor the ledger, so a prompt or an operation that relieves the load
  always goes through (the boundary hooks try the ledger lock once and skip the reclaim
  if it is held). The gate waits up to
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
  behaves as before, the head is removed and proceeds, and anyone else (including a
  session not yet in the queue, which is appended at the tail) is enqueued and denied
  even at normal load, so nobody overtakes. Tickets expire 90 s after `last_seen` or when the owner
  process dies, so one abandoned ticket can hold the line up for at most 90 s per ticket
  (k stale tickets: at most k x 90 s). A head whose ledger acquire is then denied is put back at the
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

## Thresholds config (`config.toml`)

The 9 thresholds can be changed without a rebuild or a restart. The file is
`$HOME/.parallelguard/config.toml` (a non-empty absolute `PARALLELGUARD_CONFIG`
overrides it). Flat TOML keys. It is re-read on every hook call and on every
monitor tick. With no file, every key keeps its default (the previous constants).

| key | unit | min | max | default |
|---|---|---|---|---|
| `psi_deny_at` | % | 25.0 | 80.0 | 60.0 |
| `mem_available_min_kib` | KiB | 524288 | 16777216 | 1048576 |
| `cores_per_agent` | cores | 2 | 16 | 4 |
| `kib_per_agent` | KiB | 1048576 | 16777216 | 2097152 |
| `low_load_psi_below` | % | 1.0 | 50.0 | 20.0 |
| `low_load_mem_available_min_kib` | KiB | 2097152 | 67108864 | 4194304 |
| `trigger_io` | % | 25.0 | 80.0 | 60.0 |
| `calm_below` | % | 1.0 | 50.0 | 20.0 |
| `consecutive` | samples | 1 | 20 | 3 |

Relations: `low_load_psi_below` < `psi_deny_at`, and `calm_below` < `trigger_io`.
Values outside a range are rejected (never clamped). The kill thresholds, `memory.high`,
the freeze thresholds and the existing environment variables are not configurable here.

CLI (a model changes a threshold by running one command):

```
parallelguard config set <key> <value>
parallelguard config get <key>
parallelguard config reset <key>|--all
parallelguard config show
parallelguard config --help
```

* `config show` lists every key with its effective value and source (`default` or `config`).
  Keys looser than the default are marked `LOOSENED <key>` in `config show` and in `status`.
* History: every `config set` / `config reset` appends one JSON line (`time`, `key`, `old`,
  `new`, `session_id`) to `config-history.jsonl` next to the config file. If the line cannot
  be appended, `config set` fails and leaves the file unchanged. `config reset` still restores
  the default and reports the history failure on stderr.
* Fail closed: an unreadable or unparseable config, an unknown key, a wrong type or an invalid
  value makes `gate` deny every call at once with `config: ERROR <cause>` (it does not fall
  back to defaults). `status` and `config show` print `config: ERROR <cause>` and the admission
  limit is 1. The only Bash call still allowed is one simple command that runs this very binary
  by its absolute path with `config` as the second word (for example
  `<gate binary> config reset --all`); the deny message prints the exact repair command.
  The monitor and the rustc wrapper keep using the defaults while the config is broken.
