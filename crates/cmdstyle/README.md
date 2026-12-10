# cmdstyle

Tells Claude, before it writes anything, to keep Bash commands short and simple. An instruction injector only: it never judges a command and never blocks. Rejecting a command that was written is blastguard's job.

## What it does

| Hook | Command | Effect |
|---|---|---|
| `SessionStart` (startup, resume, clear, compact) | `cmdstyle session-start` | prints the guidance as `hookSpecificOutput.additionalContext` |
| `SubagentStart` | `cmdstyle subagent-start` | same guidance, injected at the start of the subagent's conversation (subagents write most of the commands) |

The text lives in one place, `guidance.txt` (embedded with `include_str!`, at most 10 lines / 1200 characters, checked by `tests/guidance.rs`).

## Failure behaviour

Unreadable or non-JSON hook input does not change the output: the guidance is still injected and a `cmdstyle:` line goes to stderr, exit 0. An unknown subcommand exits 2. If the launcher has no binary for the host it exits 0 with a `systemMessage` saying the guidance was NOT injected.

## Test

`cargo test -p cmdstyle --test guidance`
