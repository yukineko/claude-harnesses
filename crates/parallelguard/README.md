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
* `post` (PostToolUse `Agent|Task`): binds the slot to the agent id for an async
  launch, otherwise releases it. `subagent-stop`: releases the agent's slot.
  `boundary` (SessionStart/UserPromptSubmit/Stop): reclaims dead/expired slots only.
* `parallelguard status` prints the load sample, the admission limit and the ledger
  live count (UNKNOWN when unreadable); `parallelguard --protects` prints the
  protection statement.
