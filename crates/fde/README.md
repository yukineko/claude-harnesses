# fde

Forward Deployed Engineer harness for Claude Code. For a foreign target
repository it infers a spec, has a human ratify it, denies edits to the target
until then, and records a per-requirement RED / GREEN evidence ledger outside
the target. A deterministic Rust binary plus the `/fde [target-dir]` skill.

**Status: rolled out and enabled** (parked and unparked on 2026-11-03 by user
ruling; see the note in `scripts/parked-plugins.json`).

**Platform:** Unix-like systems, including WSL. Windows is out of scope (user
ruling 2026-11-03; a scope definition, not a limitation). Evidence `CMD`s run
write-confined: `sandbox-exec` on macOS, bubblewrap on Linux/WSL (user ruling
ab3d047d). On Linux `bwrap` is looked up only at `/usr/bin/bwrap` and `/bin/bwrap`
(never via `PATH`); the same write allow-set is bound writable over a read-only
`/`, and two preflights run before every `CMD` (bwrap starts; a write outside the
allow-set fails inside bwrap, otherwise exit 2). The path where `bwrap` is absent
is **not observed** (not tested). See `README.ja.md` for details.

Commands: `fde resolve`, `begin`, `ratify`, `status`, `forget`, `gate` (PreToolUse hook),
`evidence red|green|pass|verify`, `report`. Exit 2 always means undetermined
(deny for `gate`) and is never a pass. The verdict is `fde evidence verify`
(0 complete / 1 incomplete / 2 undetermined). A requirement is complete only
when it is GREEN after RED: a PASS-only requirement is not complete (user
ruling 2026-11-04; `fde evidence pass` still records the PASS, and PASS then
RED then GREEN is complete), so `verify` exits 1 naming it as
`(PASS only, never RED then GREEN)`.
`fde report` prints the listing in every determined case and exits 0 only when
the target is ratified and every requirement is verified RED then GREEN; it
exits 1 (reason on stderr) for an unratified target (not registered, not
ratified, spec changed since ratification) or any unresolved, unmeasured or
PASS-only requirement, and 2 when undetermined. `verify` and `report` thus
differ only for an unratified target (`verify` 2, `report` 1).

`fde ratify` records the target HEAD commit and whether the work tree was dirty
(it needs at least one commit; otherwise exit 2), and every evidence record
carries the HEAD and dirty flag observed just before its command ran. Only
forward history counts: recording needs the ratification HEAD to be an
ancestor of (or equal to) the current HEAD, and `verify` / `report` need
ratification HEAD <= every counted record's HEAD <= current HEAD; a reset,
branch switch, rewritten history or a failed comparison is exit 2. A dirty tree
is recorded and shown by `report`, but is not disqualifying by itself. A
ratification from an earlier fde (no HEAD) still satisfies `status`, but the
evidence commands and `report` exit 2 until it is re-ratified.

An evidence CMD must not move HEAD (user ruling 2026-11-04): right after the
CMD exits, before its exit status is judged, HEAD is observed again; if it
cannot be observed or differs from the pre-CMD HEAD in any way — moved back,
moved forward to a new commit, or anything else — the answer is exit 2 naming
both commits, and nothing is recorded. Forward movement and an unobservable HEAD are refused too (ratified
by the user on 2026-11-05): the record's HEAD would no longer
describe the tree the result belongs to, and a CMD that commits its own fix
could otherwise satisfy the history rule. Only the two observations (before
and after the CMD) are compared: a CMD that moves HEAD and then restores it
(commit then `reset --hard` back, checkout away and back) is not detected.

Every evidence record also carries the ratification HEAD in force when it was
recorded (`ratified_head`), and only records of the current spec fingerprint
**and** the current ratification HEAD count. Re-ratifying at a different HEAD
therefore starts a new evidence epoch: earlier records are kept on disk but
ignored (counted on `report`'s `ignored:` line), and the requirements read as
unmeasured (exit 1) until RED / GREEN / PASS are recorded again. This is how a
human recovers after a reset off the ratified line; note that re-ratifying at
a forward commit also discards the earlier evidence from the answer (kept as
is by user ruling 2026-11-04). Re-ratifying at the same HEAD keeps the records
counting. A record from an
earlier fde that matches the fingerprint but has no `ratified_head` is not
placed in any epoch: recording, `verify` and `report` exit 2 while it exists.

Before ratification the gate denies Bash run in, or naming, the target. The
guarded area is the registered target dir alone: the target repository's other
git worktrees are not listed or checked (user ruling 2026-11-08: a gate must not
look at any other worktree). A
command is split into words by a small conservative lexer (quotes, backslash
escapes, `;&|()<>` operators, redirect targets, `~` as `$HOME`, the value of
`--opt=value` / `NAME=value`); each word is resolved against the payload cwd
and canonicalized (symlinks followed), so `../proj/x`, `rm -rf proj` from the
parent or `link/x` through a symlink are caught. While a target is guarded, a
word the gate cannot resolve (`$`, backtick, unsafe glob or `{`, `~user`, an
unterminated quote) or cannot canonicalize denies the call as undetermined.
A *safe relative glob* (no `..`, not absolute, no `~` / `=`, no dot-leading
glob component; user ruling 2026-12-07) is expanded by the gate itself in the
cwd and every match is canonicalized: any match reaching the target (through
a symlink too) denies, no match is treated as the literal path, and an
expansion that cannot be determined (non-NotFound IO error) denies.
Not seen: aliases / functions / `PATH` resolution, `cd` inside the command,
paths computed at run time; here-doc bodies are lexed as words. There is
one exception: an exact single `fde status`, `fde report` or `fde begin`
invocation (no chaining, redirects, substitution, quoting, env prefixes or
wrappers) is allowed, and so is an exact single
`hostaudit deps scan <target> [--json]` (no redirect, chain or extra args;
`hostaudit digest` stays denied). `fde ratify` is human-only: after the human approves,
they run it themselves (e.g. `! fde ratify [TARGET]` in their Claude Code
prompt, or in their own terminal); the model must not run it.

`fde forget [TARGET]` is human-only too: it removes the target's whole state
directory (registration, ratification, evidence; a corrupt registration
included) and never touches the target (0 removed / 1 not registered / 2
undetermined). When git cannot resolve an existing TARGET (e.g. a registered
root whose `.git` was removed), it is keyed by its canonical path, so such a
root can still be forgotten; an unregistered non-git directory is refused (1). While any target is registered, the gate denies every Bash
command that invokes `fde forget` (detected textually and conservatively). A
registered target whose root directory was deleted is "gone": it no longer
blocks unrelated, fully resolvable work, but its former path stays denied with
a reason naming `fde forget`, and `fde status <root>` exits 1 saying `gone`.
While a target is gone, a Bash call with a word the gate cannot resolve (`$`,
backtick, unsafe glob or `{`, `~user`, an unterminated quote) or cannot
canonicalize is denied as undetermined, with a reason asking the human to run
`! fde forget <root>` (user ruling 2026-11-04). A root that cannot
be stat'ed (other than not-found), or a corrupt registration, still denies
everything.

State lives in `$FDE_STATE_DIR` (default `~/.fde`), keyed by the resolved git
top-level of the target.

Details (Japanese): [README.ja.md](README.ja.md); workflow:
[skills/fde/SKILL.md](skills/fde/SKILL.md).

## Version skew detection (`fde skew`, N11)

Every `fde gate` evaluation records its own version per calling session, in
`<state_dir>/gate-seen/<session id>.json` (`{"version","seen_at"}`; a failed write never changes the
decision). The gate takes the id from the payload's `session_id` and writes no marker when the payload
is unreadable, the id is missing/blank/not usable as a file name (leading `.`, over 200 bytes, or
anything but ASCII alphanumerics and `-` `_` `.`), or a non-blank `CLAUDE_CODE_SESSION_ID` differs
from it. `fde skew [--require X.Y.Z]` (read-only) reads only the marker of `CLAUDE_CODE_SESSION_ID`
and exits 0 with `fde: gate-version-ok: gate=<v> required=<r>` when that version is >= the required one
(default: the CLI's own), else exits 2 with `fde: gate-version-skew: ...` (no usable
`CLAUDE_CODE_SESSION_ID`, e.g. outside a session, or a missing/corrupt/non-semver marker counts as
skew; the message says to run in a new session). What another session's gate records does not change
the answer. The older shared `<state_dir>/gate-seen.json` is not read, written or removed.
`fde ratify --delegated` runs the same check first and ratifies nothing on skew. Not done: verifying
the deployed plugin files themselves.

- `flow-watch` is shipped at `${CLAUDE_PLUGIN_ROOT}/bin/flow-watch` of fde; the flow copy remains until /flow becomes a shim.
