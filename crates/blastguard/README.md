# blastguard

A Claude Code **PreToolUse** hook whose only verdict is whether a Bash command
follows **cmdstyle** (user ruling 2026-12-29; spec:
[`docs/specs/blastguard-cmdstyle.md`](../../docs/specs/blastguard-cmdstyle.md)).
It is a single self-contained Rust binary.

- Only the `Bash` tool is judged. Other tools produce no output and exit 0.
- No judgment when the effective cwd is inside a linked git worktree or a temp
  directory (`$TMPDIR`, `/tmp`, `/private/tmp`, `/var/folders`,
  `/private/var/folders`).
- Everywhere else the command is denied unless it conforms: C1 at most 500
  characters; C2 at most 8 simple commands; C3 no `eval` / `alias` / function
  definitions / brace expansion / unquoted globs / process substitution /
  arrays / zsh-only syntax / pipe to a shell / variable as command name; C4
  heredoc body at most 10 lines and `python3 -c` style bodies at most 200
  characters. A command that cannot be read is denied.
- `blastguard session-start` / `blastguard subagent-start` print the cmdstyle
  guidance (`guidance.txt`) as `additionalContext`.
- A panic on the verdict path exits 2 (blocks); it is never an allow.

A command that conforms is allowed whatever it does (for example a recursive
delete). No system-path, protected-path, main-checkout, GHA or secret checks are
made.

The destructive-command detector (`blastguard::detect::detect`) remains in the
library only because riskgrade, condukt, specguard and daily link it; the hook
does not call it.
