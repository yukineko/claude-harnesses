# blastguard — `!`-run Allow (user ruling 2026-12-06)

Source: `crates/blastguard/src/bang_run.rs`, `crates/blastguard/src/bang_transcript.rs`.
Tests: `crates/blastguard/tests/bang_run_allow_red_20261206.rs`,
`bang_run_failopen_red_20261206.rs`, `bang_run_failopen2_red_20261206.rs`.

## 1. Intent

The user flow is: blastguard denies a command; its reason offers a ready-to-paste line; the user runs that
line with `!` in a Claude Code session; after that, the same command is Allow in every local session.

## 2. Source of `!` runs (`bang_transcript.rs`)

- Read from the hook payload's `transcript_path` (JSONL). A run is a line with `type == "user"` whose
  `message.content` is a **string** that is exactly one `<bash-input>CMD</bash-input>` element. Its
  `cwd` comes from the same line.
- Only interactive user lines count. The line must have `entrypoint == "cli"` (a missing entrypoint is
  rejected), and when present, `isSidechain == false`, `isMeta == false` and `userType == "external"`.
  Assistant text, tool_result blocks, `claude -p` prompts (`sdk-cli`) and subagent prompts never count.
- Reads are incremental and bounded: a per-transcript offset lives under `~/.blastguard/bang_offsets/`,
  and each call scans at most 8 MiB. An unreadable transcript or offset ingests nothing, so the normal
  verdict stands (fail-closed: such a case can lose an Allow, never gain one).

## 3. Ledger (`bang_run.rs`)

- Machine-wide `~/.blastguard/bang_runs.jsonl`, one `{cmd, cwd, session_id, ts}` per run. The
  last 8 MiB are read.
- `bang_runs.jsonl` and `bang_offsets/**` are protected gate/config paths (`exclude.rs`, next to
  `learned/`). Bash writes and Write/Edit tool writes to them are Deny, so Claude cannot forge an approval.
- A `cd /ABS && X` input (absolute dir only) is recorded both as `(cwd=/ABS, X)` and as the literal string.

## 4. Matching

- **Exact:** the command string is byte-identical and the cwd is identical, so the result is Allow.
- **Generalisation** applies only when the program word's basename is in the data table
  `GENERALISABLE_PROGRAMS` (currently `adb`). The threshold is 1 run in 1 session, reusing
  `MIN_APPROVALS` / `MIN_SESSIONS` (constants in `crates/blastguard/src/bang_run.rs`, values unchanged; they were `harness_core::asklearn::{MIN_APPROVALS, MIN_SESSIONS}` until ask-learning was retired, 2026-12-14). When it applies, a command without relative
  paths generalises across cwd, and absolute-path argument slots are masked.
- Generalisation is also disabled, leaving exact match only, when any word hits `EXACT_ONLY_DELETE_OVERWRITE`,
  `EXACT_ONLY_INTERPRETERS` or `EXACT_ONLY_WRAPPERS`, when any absolute word is a protected path, or when
  the command contains shell metacharacters or relative path words. This follows the user ruling
  2026-12-06: dangerous commands are exact-match only.

## 5. Ordering and limits

- The overlay runs after the normal verdict. It may only turn a non-system-harm Deny or Ask into Allow,
  or append text. It never touches system harm, and commands containing `$` or a backtick are never allowed.
- Every non-harm Deny or Ask reason gets a line `! <cmd>`, or `! cd <abs cwd> && <cmd>` when the cwd differs
  from `CLAUDE_PROJECT_DIR`. System harm, multi-line commands and cwds with metacharacters get no line.

## 6. Offerable former Ask → Allow in the main session (user ruling 2026-12-08)

- A non-system-harm former Ask (an Ask turned Deny by the 2026-12-04 Ask eradication) for which a `!` line
  could be offered is Allow in an interactive main session. Subagents keep Deny + relay to main.
- Every Ask raised while analysing the command records its declarative rule id (`ruleengine/ask_id.rs`).
  The offer is taken only when each Ask's rule id is on the `former_ask_offer` allowlist in
  `rules/pipeline_overlay.toml`; an Ask with no recorded id, or a poisoned record, refuses the offer.
- Safe-shape allowlist (ruling "only safe forms, unknown forms all Deny"), judged on the brush AST:
  optional plain `cd <literal>` segments, then exactly one allowlisted Ask segment, then segments that are
  Allow on their own, all joined by `&&`; a pipe folds into its first stage and later stages must be pure
  readers. Subshells, brace groups, function definitions, `;`/`||`/`&`/newline lists, redirects,
  assignment prefixes, non-literal words, `pushd`, a second Ask, or any non-`cd` segment before the Ask
  are not offered and keep the Deny. Stages that create names (`ln`/`mv`/`cp`/`install`/`rsync`/`tar`/...)
  are never offered.
- Recursive deletion under `~/.claude` stays Deny: each stage's real cwd (accumulated `cd` targets) and
  operands are canonicalised and compared to the canonical `HOME/.claude`, case-insensitively on macOS;
  an unresolvable `cd` refuses the offer. A linked worktree counts only when its `gitdir:` admin dir
  points back at it.
- `blastguard bang backfill <DIR>` (DIR under `HOME/.claude/projects`) ingests past interactive `!` runs
  from this machine's transcripts into the ledger once, marked `"source":"backfill"`; idempotent.
- `blastguard --help` text lives in `cli_help.rs` (moved out of `main.rs` for the file-growth cap).
