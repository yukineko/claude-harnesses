# テスト仕様書

## 1. この文書について

この文書は、対象リポジトリの仕様(要件と受入基準)と、それぞれを確かめた試験コマンドをまとめたものです。fde というツールが取った記録から機械的に作られています。fde を知らなくても読めるように、用語を下に示します。

- **要件**: 仕様が定める、満たすべき条件です。要件 ID(例: R1)で区別します。
- **受入基準**: 要件を満たしたと判断するための条件です。要件ごとに番号を付けて並べます。
- **失敗確認(RED)**: 修正を入れる前に試験を実行し、期待どおり失敗することを確かめた記録です。
- **合格確認(GREEN)**: 失敗確認の後に同じ試験を実行し、合格することを確かめた記録です。
- **適合済み(PASS)**: 失敗確認を取らず、試験が合格することだけを確かめた記録です。すでに仕様に適合していたものに使います。
- **証跡 ID**: 記載を記録や仕様に結びつける ID です。`EV-<n>` は記録の ID で、n は記録簿の n 番目の記録を指します。`SPEC-<12 桁>` は仕様全体、後ろに要件 ID が付くものはその要件の文、さらに `-A<n>` が付くものは n 番目の受入基準を指します。
- **伏せ字**: 秘密の値や個人のパスを `[REDACTED]` の印や `~` などに置き換えること。既知の形式だけが対象で、完全ではありません。

## 2. 対象

- 対象リポジトリ: `fde-pgconfig`
- 仕様 ID: `fde-pgconfig`
- 仕様 fingerprint (sha256 の全 64 桁): `29b7916e13e833f3f99b4b40abc1f1364a827c4b93c7aa5d8f15baad10d619e2`
- 仕様の証跡 ID: SPEC-29b7916e13e8

## 3. 試験項目

### R1

- 要件文 (SPEC-29b7916e13e8-R1): `These 9 thresholds can be set from the config file: psi_deny_at, mem_available_min_kib, cores_per_agent, kib_per_agent, low_load_psi_below, low_load_mem_available_min_kib, trigger_io, calm_below and consecutive. They currently live at main.rs:48-51 OVERLOAD, load.rs:141-148 and monitor.rs:69-71. gate, admission_limit, is_low_load and monitor use the effective value instead of the compile-time constant. The gate's deny message shows the effective threshold.`
- 受入基準:
  1. ``Setup: PARALLELGUARD_CONFIG points to a temp file containing psi_deny_at = 40, and PARALLELGUARD_PROC_ROOT is a fake /proc with PSI cpu some avg10 = 50. Running the real `parallelguard gate` binary then denies. The same input with no config file allows (50 < 60).`` (SPEC-29b7916e13e8-R1-A1)
  2. ``With mem_available_min_kib = 2097152 and a fake MemAvailable of 1.5 GiB, `gate` denies. With no config it allows.`` (SPEC-29b7916e13e8-R1-A2)
  3. `The deny message contains the effective threshold (40 in the first case), not the constant 60.` (SPEC-29b7916e13e8-R1-A3)
  4. `With cores_per_agent and kib_per_agent set in config, admission_limit equals floor(min(cores/cores_per_agent, MemAvailable/kib_per_agent) * (1 - max_psi/100)) and is never below 1. is_low_load uses low_load_psi_below and low_load_mem_available_min_kib from config.` (SPEC-29b7916e13e8-R1-A4)
  5. `The monitor's IO trigger uses trigger_io, calm_below and consecutive from config. Check this through a pure function or by driving the monitor state machine with the effective values.` (SPEC-29b7916e13e8-R1-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p parallelguard --test pgconfig_r1_effective_thresholds` (失敗確認 EV-1 / 合格確認 EV-8)

### R2

- 要件文 (SPEC-29b7916e13e8-R2): `Every hook invocation re-reads the config file, and the long-lived monitor re-reads it on every tick. A change takes effect at the next hook call or the next monitor tick, with no rebuild, no rollout and no session or monitor restart.`
- 受入基準:
  1. ``Integration test with real process launches: run `parallelguard gate` (allow), change the config file, run `parallelguard gate` again with the same input (deny). Both runs use the same binary, and nothing is restarted between them.`` (SPEC-29b7916e13e8-R2-A1)
  2. `Monitor test: drive the monitor for two ticks with the same IO PSI sample. Lower trigger_io in the config between the ticks. The second tick uses the new trigger_io, with no monitor restart.` (SPEC-29b7916e13e8-R2-A2)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p parallelguard --test pgconfig_r2_reload` (失敗確認 EV-2 / 合格確認 EV-9)

### R3

- 要件文 (SPEC-29b7916e13e8-R3): ``The `parallelguard config` CLI offers set <key> <value>, get <key>, reset <key>|--all and show. show lists the effective value of every key and its source (default|config). set and reset write the file atomically and append one line per change to the history.``
- 受入基準:
  1. `` `config set psi_deny_at 50` writes the file, and `config get psi_deny_at` returns 50 (exit 0). `` (SPEC-29b7916e13e8-R3-A1)
  2. `` `config show` and `parallelguard status` both print a `LOOSENED <key>` mark for every key looser than its default. `config show` also prints all 9 keys with their effective value and source. `` (SPEC-29b7916e13e8-R3-A2)
  3. `If the history line cannot be appended, set fails (non-zero) and the config file is left unchanged, so a threshold is never loosened without a trail. reset still runs (it restores defaults) and reports the history failure on stderr.` (SPEC-29b7916e13e8-R3-A3)
  4. `` `config reset --all` succeeds on an unparseable config file by removing it. `config reset <key>` on an unparseable file exits non-zero and points to `config reset --all`. `` (SPEC-29b7916e13e8-R3-A4)
  5. `` `config reset psi_deny_at` restores the default, and `config reset --all` deletes or empties the config. `` (SPEC-29b7916e13e8-R3-A5)
  6. `set rejects each of the following with a non-zero exit and leaves the file unchanged: an unknown key, a non-number, nan, inf, a negative value, a value outside the allowed range of A2, an integer overflow, and a relation violation.` (SPEC-29b7916e13e8-R3-A6)
  7. `Each set and reset appends one JSON line to the history file (A6) with the time, key, old value, new value and session id (from CLAUDE_CODE_SESSION_ID, or "unknown").` (SPEC-29b7916e13e8-R3-A7)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p parallelguard --test pgconfig_r3_cli` (失敗確認 EV-3 / 合格確認 EV-10)

### R4

- 要件文 (SPEC-29b7916e13e8-R4): `With no config file, behaviour is exactly as today. The defaults equal the current constants.`
- 受入基準:
  1. `With PARALLELGUARD_CONFIG pointing to a missing file, the existing parallelguard test files pass with the same results as before the change.` (SPEC-29b7916e13e8-R4-A1)
  2. ``With no config, `config show` reports every key with source default, and the values equal the current constants (60.0, 1048576, 4, 2097152, 20.0, 4194304, 60.0, 20.0, 3).`` (SPEC-29b7916e13e8-R4-A2)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p parallelguard --test pgconfig_r4_defaults` (失敗確認 EV-5 / 合格確認 EV-11)

### R5

- 要件文 (SPEC-29b7916e13e8-R5): ``A broken config file must not disable the gate or loosen gate/admission decisions (the monitor and rustc-wrapper may fall back to defaults, see A3). A broken file is one that cannot be read, cannot be parsed, has an unknown key, has a non-finite, negative, overflowing or out-of-range value, or breaks a relation. While the config is broken, every path stays on the restrictive side. (1) `gate` fails closed: it denies immediately, without waiting for headroom, with a visible `config: ERROR <cause>` reason. (2) admission_limit returns 1. (3) The monitor and rustc-wrapper keep running with the built-in defaults and log `config: ERROR` through log_event. The single exception to (1) applies ONLY while the config is broken: a Bash tool call whose command is one simple command whose first word, canonicalized, is the same file as the running gate binary (std::env::current_exe canonicalized), and whose second word is `config`. Every word must consist only of the characters [A-Za-z0-9_./:=+-], separated by single spaces or tabs. Anything else is not the exception and is denied: other characters (quotes, backslash, braces, globs, ~, !, ; & | ` $ ( ) < >, newline), a bare `parallelguard` resolved through PATH, or any other path, even one ending in /parallelguard. The deny message under a broken config prints the exact absolute command to run (`<current_exe> config reset --all`). The exception check runs before overload_reason, queue and ledger.``
- 受入基準:
  1. ``Each of these config contents makes `gate` deny with a reason containing `config: ERROR`, even when PSI is 0 and memory is plentiful: unparseable TOML, an unknown key, psi_deny_at = nan, psi_deny_at = inf, psi_deny_at = -1, psi_deny_at = 99 (out of range), and low_load_psi_below >= psi_deny_at. Each deny returns within 1 second, i.e. without waiting out PARALLELGUARD_WAIT_BUDGET_MS.`` (SPEC-29b7916e13e8-R5-A1)
  2. ``With such a broken config, a Bash call whose command is `<gate binary absolute path> config reset --all`, `<gate binary absolute path> config show` or `<gate binary absolute path> config set psi_deny_at 50` is not denied, and the deny message for other calls contains `<gate binary absolute path> config reset --all`.`` (SPEC-29b7916e13e8-R5-A2)
  3. ``With such a broken config, each of these is denied: a script named parallelguard in a temp dir (`/tmp/x/parallelguard config show`), bare `parallelguard config show`, `<gate binary> config show 'x'`, `<gate binary> config show \x`, `<gate binary> config show {a}` and `<gate binary> config show ~`.`` (SPEC-29b7916e13e8-R5-A3)
  4. ``With such a broken config, each of these is denied: `parallelguard config show; rm -rf x`, `true && parallelguard config show`, `parallelguard config show | cat`, `parallelguard config $(echo show)`, a command with a newline, `parallelguard status`, and an Edit tool call.`` (SPEC-29b7916e13e8-R5-A4)
  5. ``With a valid config and an overloaded sample, `parallelguard config show` as a Bash command is denied like any other call. The exception applies only while the config is broken.`` (SPEC-29b7916e13e8-R5-A5)
  6. `With such a broken config, admission_limit (or the admission decision exercised through the binary) returns 1.` (SPEC-29b7916e13e8-R5-A6)
  7. ``With such a broken config, `parallelguard status` and `config show` print `config: ERROR <cause>`, and `config show` exits non-zero.`` (SPEC-29b7916e13e8-R5-A7)
  8. `Boundary checks: PSI exactly equal to psi_deny_at denies, and MemAvailable exactly equal to mem_available_min_kib allows. With the other keys at their defaults, set accepts both A2 range endpoints of each key whenever the A2 relations hold for that value.` (SPEC-29b7916e13e8-R5-A8)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p parallelguard --test pgconfig_r5_broken_config` (失敗確認 EV-4 / 合格確認 EV-12)

### R6

- 要件文 (SPEC-29b7916e13e8-R6): ``'Changeable by instruction' means the model runs one CLI command. `parallelguard config --help` explains every key, its unit and its allowed range. README.md and README.ja.md document the file location, the keys, the CLI, the ranges, the history and the fail-closed behaviour.``
- 受入基準:
  1. `` `parallelguard config --help` prints set, get, reset and show, plus every key name, its unit and its allowed range. `` (SPEC-29b7916e13e8-R6-A1)
  2. ``A test checks that the key names and ranges in README.md and README.ja.md match the `config --help` output.`` (SPEC-29b7916e13e8-R6-A2)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p parallelguard --test pgconfig_r6_help_readme` (失敗確認 EV-6 / 合格確認 EV-13)

### R7

- 要件文 (SPEC-29b7916e13e8-R7): `The parallelguard plugin version is bumped above 0.1.57 in lockstep in crates/parallelguard/Cargo.toml, crates/parallelguard/.claude-plugin/plugin.json and the parallelguard entry of .claude-plugin/marketplace.json (CLAUDE.md).`
- 受入基準:
  1. `` `python3 scripts/check-plugin-versions.py` exits 0, and the three files show the same parallelguard version, greater than 0.1.57. `` (SPEC-29b7916e13e8-R7-A1)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
