# parallelguard: thresholds changeable by config and by instruction

## User request (2026-12-15, verbatim)
「parallel guardの閾値はconfigなりで動的変更できるようにして。なんなら指示でもってかえられるようにして」

## Current state (target = /home/hiroyuki_nakayama/src/.harness-worktrees/fde-pgconfig)
The thresholds are compile-time constants. Only a few side values can be changed, through env vars (`PARALLELGUARD_WAIT_BUDGET_MS`, `PARALLELGUARD_RUSTC_TOKENS`, ...).

- crates/parallelguard/src/main.rs:47-51
  ```
  /// Overload thresholds fixed by the 2026-12-10 ruling.
  const OVERLOAD: Overload = Overload {
      psi_deny_at: 60.0,
      mem_available_min_kib: 1_048_576,
  };
  ```
- crates/parallelguard/src/load.rs:141-148
  ```
  const CORES_PER_AGENT: u32 = 4;
  const KIB_PER_AGENT: u64 = 2 * 1024 * 1024;
  const LOW_LOAD_PSI_BELOW: f64 = 20.0;
  const LOW_LOAD_MEM_AVAILABLE_MIN_KIB: u64 = 4 * 1024 * 1024;
  ```
  The doc says these are trial values: 「閾値は試行値」.
- crates/parallelguard/src/monitor.rs:69-71
  ```
  const TRIGGER_IO: f64 = 60.0;
  const CALM_BELOW: f64 = 20.0;
  const CONSECUTIVE: u32 = 3;
  ```
- crates/parallelguard/src/tool_gate.rs:8-13: `pub struct Overload { pub psi_deny_at: f64, pub mem_available_min_kib: u64 }`. The tool gate already takes its thresholds as a value.
- `admission_limit(sample)` and `is_low_load(sample)` in load.rs read the constants directly.

## Wanted behaviour
1. Every threshold above can be set in a config file. The hook re-reads the file on every invocation, so a change takes effect at the next hook call, with no rebuild, no rollout and no session restart.
2. A CLI changes the file, so a model can carry out an instruction such as 「閾値を上げて」 by running one command. The CLI also shows the values in effect and where each one came from.
3. With no config file, behaviour is exactly as today (same defaults).
4. A broken or out-of-range config must not silently disable the gate (CLAUDE.md §3: 「閾値の sanitize はゲートを無効化しない範囲に clamp する」). It must also not read as "no problem". The failure is visible in `status` / `config show`.
