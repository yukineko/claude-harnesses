# tdd

> **Test-first workflow for Claude Code**, written in Rust.

"Test-first" is usually just a claim. `tdd` makes it **verifiable**: `tdd red` /
`green` / `verify` / `oracle` (driven by the `/tdd` skill) record RED then GREEN
proofs, and `condukt state check-oracle` reads them as the F->P oracle.

There is **no Stop hook**. The earlier `tdd gate` (block a stop when
implementation lines were added without a visible test) was discarded by the
2026-12-08 user ruling: an audit of its blocks found them mostly workarounds or
misfires. `tdd gate`, `tdd skip` and `tdd install` no longer exist; `tdd
uninstall` remains only to clean up a Stop hook an older `tdd install` wrote into
`~/.claude/settings.json`. The Stop-gate config keys (`enabled`, `max_attempts`,
`reset_after_secs`, `min_added_impl_lines`, `impl_globs`, `test_path_globs`,
`test_markers`, `mode`) are still parsed so old `tdd.toml` files load, but nothing
reads them.

## Test-first proof (`/tdd` skill)

```
/tdd <behaviour you want>
  Phase 1  design the API (stubs: todo!())
  Phase 2  write the tests
  Phase 3  tdd red   --task <id>   →  RED  (must fail)   → .tdd/<id>.red.json
  Phase 4  implement
  Phase 5  tdd green --task <id>   →  GREEN (must pass)  → .tdd/<id>.green.json
  Phase 6  tdd verify --task <id>  →  RED→GREEN verified
```

`tdd red` refuses to record a proof if the tests already pass (that isn't
test-first), and also refuses (recording no RED) when the command timed out
or produced no exit code (killed by a signal, or waiting on it failed), because no assertion failure was observed; RED is
recorded only for a command that ran and exited non-zero. `tdd green` refuses
without a prior RED proof, and when the tests still fail (exit non-zero): stderr then lists the failing test names and the path of a record file `<state_dir>/refused-green/<task>-<pid>-<nanos>.log` holding the run output (capped at 4 MiB); if that record cannot be written, stderr says so and GREEN is still refused. The test command
comes from `--cmd`, else `tdd.toml`'s `test_cmd` (default `cargo test`).

`tdd oracle --task <id>` classifies the task's RED→GREEN transition from its
proofs and prints a JSON report (`{"transition":"fail_to_pass","valid_fp_oracle":true,…}`);
it exits 0 only for a valid Fail→Pass oracle. A valid oracle requires the RED
and GREEN proofs to have been recorded with the same test command (`cmd`): a
RED of one command followed by a GREEN of a different command (or a proof with
no recorded `cmd`) reports `transition:"command_mismatch"`,
`valid_fp_oracle:false` (exit 1). A missing/corrupt proof reports
`transition:"unknown"` (exit 1); a proof that exists but cannot be read reports
`transition:"undetermined"`, `valid_fp_oracle:false` with the read error under
`"undetermined"` (exit 2) — never as a missing or valid proof. It isn't part of
the `/tdd` skill's own phases — it's the machine oracle `condukt`'s Fail→Pass
gate (`condukt state check-oracle`) calls to verify a `fix`/`feature` task's
RED/GREEN proofs deterministically.

### Proof schema and per-command slots (user ruling 2026-11-17)

`red.json` / `green.json` carry:

- `cmd`, `passed`, `exit_code`, `ts`, `author`; green also `red_proof` (the paired RED file).
- `tree_identity`: the tree the run saw. `head` (HEAD commit sha), `diff_hash` (hash, via
  `git hash-object`, of the uncommitted diff HEAD→working content, untracked files included) and
  `tree` (content-based tree id: the working tree, untracked included, `git add -A`'d into a throwaway
  index and `git write-tree`'d; `.gitignore` honoured, the proof dir `.tdd/` excluded; the same content
  gives the same value before and after a commit; known limit: ignored files and submodule content are
  not seen). A git failure, an unborn HEAD or a gitlink is never filled with an empty string or a
  default: that component is `null`, the reason is under `undetermined.<component>`, and
  `determined` is `false`.
- `tests`: test name → `"pass"` / `"fail"` / `"ignored"`, from the libtest lines of the FULL run log
  (a name reported twice with different results keeps the least favourable: fail > ignored > pass).
- `counts`: `{"determined":true,"passed":N,"failed":N,"ignored":N,"result_lines":K}` (sum of the
  `test result:` lines). With no parsable `test result:` line it is `{"determined":false,"reason":…}`,
  which is NOT `0 passed`.
- `output_tail`: recorded in both red and green.
- green only: `red_failed_tests`, the names the paired RED proof recorded as `"fail"` (`null`, not an
  empty list, when the RED proof has no readable `tests` map, e.g. one written by an older tdd).

**Slots.** One task can hold several test commands. The first command recorded for a task and kind
lives at `<task>.<kind>.json`; later ones at `<task>.<16 hex of fnv1a64(cmd)>.<kind>.json`. A slot is
identified by the `cmd` inside the file, not by its name. Re-running a command overwrites its own slot,
never another command's. `tdd green --cmd X` requires a RED slot for the same command `X` and refuses
otherwise (a RED of one command is no RED for another). `tdd verify` succeeds with at least one RED and
one GREEN.

**Oracle over slots.** With at most one RED and one GREEN the verdict is the single-slot one (including
`command_mismatch`). Otherwise proofs are paired by `cmd` and the oracle is valid (exit 0) only if
EVERY command went Fail→Pass. A command with only one side, a proof with no recorded `cmd`, or two
same-kind proofs of one command is invalid (exit 1); a RED/GREEN pair whose commands differ is never
valid. `slots` in the report lists each command. An unreadable proof is `undetermined` (exit 2), and that side's `has_red` / `has_green` is `null`, not a bool.

**Old layout.** A single-slot `<task>.red.json` / `<task>.green.json` written by an older tdd is read
unchanged as one slot (it only lacks the new fields); one that recorded no `cmd` stays
`command_mismatch`, as before. On the write side, a cmd-less RED at the legacy name
(`<task>.red.json`) counts as the slot of every command. So `tdd green --cmd B` accepts it as its
RED and writes a GREEN, and `tdd red --cmd A` overwrites it. The oracle still reads that RED's
`cmd` as `null`, so the pair stays `command_mismatch` (`valid_fp_oracle:false`) and never becomes
valid. A cmd-less proof at any other name, or one that is not valid JSON, is refused because its
command slot cannot be determined.

**The oracle does not compare trees** (ruling 2026-11-17). Whether the tree changed after GREEN is
compared by `condukt merge` (backlog 7768aeaf); tdd only records the values. From `green.json` alone
7768aeaf can read: whether GREEN's passed set (`tests` entries `"pass"`) contains RED's failed set
(`red_failed_tests`; `null` = unknown), whether `counts.passed > 0` (only when `counts.determined` is `true`; `false`
is undeterminable, not 0), and the content tree id at GREEN (`tree_identity.tree`).

## Config & other subcommands

`tdd` reads `./tdd.toml` (trusted projects only — its `test_cmd` is executed
verbatim), else `~/.tdd/config.toml`, else defaults. A `./tdd.toml` in an
untrusted root is a refusal, not a fallback: `tdd red` / `green` / `verify` /
`oracle` exit non-zero naming the file until `tdd trust` is run there (a linked
worktree does not inherit its main tree's trust — user ruling 2026-11-08; the
session init and condukt register the worktrees they create). Keys that are
still read:

| Key | Default | Meaning |
|---|---|---|
| `test_cmd` | `cargo test` | default command for `tdd red` / `tdd green` |
| `proof_dir` | `.tdd` | where RED/GREEN proofs are written |
| `strict_separation` | off | see below |

### Strict test/impl author separation (`strict_separation`)

`tdd red --author <id>` records who wrote the test into the RED proof; `tdd green
--author <id>` is compared against it. With strict separation on, the same identity
(case/whitespace-insensitive), or a missing `--author` on either side, makes `tdd
green` **refuse** (fail-closed), so one agent cannot write both a wrong
implementation and a test bent to match it. Effective value, highest first:
`--strict-separation` / `--no-strict-separation` on `tdd green` (mutually
exclusive), then `strict_separation` in the config, then **on by default inside a
gate crate** (`crates/<gate>/…`, per `harness_core::fleet::GATE_CRATES`), else off.

Other subcommands: `tdd init` (starter `tdd.toml`), `tdd status` (show the
resolved config), `tdd trust` (honor this project's `tdd.toml` `test_cmd`,
untrusted by default), `tdd oracle --task <id>` (classify RED→GREEN and print
a JSON verdict — see above), `tdd uninstall` (remove the Stop hook).


## Install

Via the plugin marketplace (ships the `/tdd` skill and the `tdd` binary; no hook
is registered). `tdd init` writes a starter `tdd.toml`.
