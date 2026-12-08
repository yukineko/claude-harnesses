# blastguard

A Claude Code **PreToolUse** hook that **denies only operations that may harm the
system** before they run.

> **Policy (overrides everything below; user ruling 2026-12-08):** *may harm the
> system → Deny; everything else → Allow.* Stopping rm or writes inside a project
> is not the goal. Harm targets and the "may reach" rule are enumerated in
> [`docs/specs/blastguard-policy.md`](../../docs/specs/blastguard-policy.md).
> Design principle (user ruling 2026-12-08): stability comes from an enumerated denylist of
> prohibitions (system/protected/main paths, disk-destroying commands, sudo/doas/`su -c`,
> git-repointing env vars and options, undetermined variables at target paths, unquoted globs,
> the repo's `permissions.deny`; policy section 2b); everything not on it is accepted.
> Guarding broadly because the criterion cannot be met is poor quality — resolve
> more instead. Text below that contradicts this (project-destruction denies, Ask,
> main-tree protection) describes pre-migration behaviour slated for removal.

It is a single self-contained Rust binary that reads the pending
tool call from stdin, decides allow/deny/ask with a pure function, and — on
anything but an allow — emits the PreToolUse JSON. **Empty** stdin and an
**unmatched tool** are cases where it determined there is nothing to judge, so
it stays silent (allow, exit 0).

Three cases are *undetermined*, not *safe*, and none of them is a silent allow:

| case | resolves to |
|---|---|
| an internal panic during analysis | **deny** (`catch_unwind`) |
| a panic anywhere else on the verdict path (stdin read, parse, approval memory, printing the decision) | **block**: exit 2 with the panic on stderr (`run_verdict_guarded`; until 0.2.75 this was `run_hook`'s exit 0, i.e. an allow) |
| stdin non-empty but unparseable | **ask** → hardened to deny where no human can answer |
| a matched tool whose operand (`tool_input.command`, `file_path`) is missing or not a string | **ask** → hardened |

Until 2026-08-02 the last two were silent allows, and this paragraph said
"Empty/invalid input … determined there is nothing to judge" — which described
the first case correctly and used it to cover the other two. A tool call *was*
being made and blastguard could not read it; that is the definition of failing
to determine. See `src/main.rs` for the entry boundary and
`detect::unreadable_operand` for the per-tool one.

**Subscription-native:** one hook + one bundled binary, no API key.

## What it blocks

It matches `Bash`, `Edit`, `Write`, `MultiEdit`, and `NotebookEdit`.

### Bash commands

| Pattern | Example |
|---|---|
| Recursive `rm` | `rm -rf dir`, `rm -fr dir`, `rm -r -f dir` |
| Wildcard `rm` | `rm *`, `rm -f *`, `rm path/*` |
| `git clean` force + dir/ignored | `git clean -fdx`, `git clean -fd` |
| `git reset --hard` (exception: the literal rev `HEAD`, run in a linked worktree checkout that `git status --ignore-submodules=none` positively reports clean and whose index has no assume-unchanged / skip-worktree entry, is allowed; probe failure keeps the deny) | `git reset --hard HEAD~3` |
| Working-tree discard | `git checkout -- .`, `git checkout --force` |
| Truncating redirect (single `>`) | `echo x > existing` (judged by recoverability — see [Truncating redirects](#truncating-redirects-are-judged-by-recoverability)) |
| Bash write into a system directory | `echo x > /etc/paths.d/zz`, `… \| tee /etc/sudoers.d/x`, `cp evil /etc/paths.d/zz` |
| File truncation / wipe | `truncate -s0 f`, `shred f` |
| Filesystem / device writes | `mkfs.ext4 …`, `dd of=/dev/sda` |
| Recursive permission/owner change | `chmod -R 777 .`, `chown -R root .` |
| Mass delete via find | `find . -delete`, `find . -exec rm …` |
| Fork bomb | `:(){ :\|:& };:` |
| Raw network socket path | `… > /dev/tcp/host/port` |
| Interpreter program that destroys / names a gate path | `python3 -c "import shutil; shutil.rmtree('/')"` (deny), `perl -e "unlink q{.githooks/pre-commit}"` (ask) |
| Interpreter program from stdin | `cat x.py \| python3 -`, `python3 /dev/stdin`, `python3 <<EOF` (the program is not on the command line, so it is refused) |

Inline-eval interpreters (`python3`/`perl`/`ruby`/`node`/`php`/`lua` with
`-c`/`-e`/…) are no longer denied for their **shape**: the program text is
audited (`analyze_code_interpreter` in `src/detect/interpreter/invocation.rs`,
`interpreter_code_verdict` in `src/detect/interpreter.rs`). Since 0.2.481 the
audited text is the argument read off the command line as written — newlines
and runs of blanks kept (`faithful_tail` in `src/detect/payload.rs`) — not the
whitespace-split tokens re-joined by one space, which let a `#` comment swallow
the call on the next line (`python3 -c "import os # x<NL>os.chmod(…)"` was
allowed). A re-join that cannot be checked against the source and has lost a
word's separators is an ask, never an allow. Since 0.2.491 the word is
dequoted with POSIX line continuation (`first_shell_word` in
`src/detect/words.rs`): a backslash-newline is removed when unquoted or inside
double quotes — `python3 -c "o\<NL>pen('/etc/hosts','a')"` is judged as the
`open('/etc/hosts','a')` python receives — and kept literally inside single
quotes (and `$'…'`); a real newline is never joined. A program that demonstrably deletes something, or whose
embedded shell line is destructive, is a deny; one that names a protected
gate/config path is an ask; a benign program such as `python3 -c "print(1)"`
is allowed (0.2.59). Since 0.2.483 (backlog 6cac93af) whether a program
**writes** — which turns on the recoverability / system-directory probe of its
path literals — is decided for every `open(`-family call (`open`, `io.open`,
`codecs.open`, `os.fdopen`, `pathlib.Path.open`, Node `fs.open`/`openSync`,
Ruby `File.open`, Perl three-argument `open`) by parsing its mode
(`src/detect/interpreter/open_mode.rs`), not by listing `'w'` spellings: a
literal mode containing `w`, `a`, `x`, `+` (or Perl's `>`) is a write, a mode
that cannot be determined statically (variable, expression, `*args`/`**kwargs`)
is treated as a write, and an absent or read-only mode (`'r'`, `'rb'`, `'rt'`)
is not. `os.open` flags are a write unless every term is a read-only flag
(`O_RDONLY`, `O_CLOEXEC`, …); an integer mode/flags operand is a write unless
it is `0`. Since 0.2.485 a call is the name, optional whitespace or newline,
then `(` (`open ('/etc/hosts','a')`); the mode-taking file classes (`FileIO`,
`ZipFile`, `GzipFile`, `TarFile`, `BZ2File`, `LZMAFile`) and `shelve`/`dbm`
`open` follow the same rule (dbm flag: only `'r'` is a read; `shelve`'s
default `'c'` is a write); and any non-call use of the name `open`
(`from io import open as o`, `from os import open`, `o = open`) makes the
whole program undetermined, i.e. a write. Since 0.2.489 a known-Python
program (no `exec`/`eval`/`getattr`-style marker, no f-string) is read with the
Python lexer, so `open` in a string or `#` comment counts for nothing, and a
non-ASCII character in a code token (full-width `ｏｐｅｎ`, which Python
NFKC-normalises to `open`) makes it undetermined; other program text is scanned
raw, where any non-ASCII letter is undetermined. So `open('/etc/hosts','a')`,
`'r+'`, `'x'` and `mode='a'` are denied like `'w'` was; `Path.write_text` and
Node `appendFileSync` are not covered by this rule. Running a script **file** (`python3 app.py`,
`python3 -m …`) is not judged. A `>` in program text whose "target" cannot be
determined (`print(1 > 0)`, a backticked `` `<k(r)>/x.json` `` in a comment) is
an `ask` marked "Recommended: do not run this." — never a deny, never an allow
(user ruling R2, 2026-10-14). Since 0.2.140 this also holds for the line-level
redirect scan over the body of a quoted-delimiter here-document fed to a
non-shell interpreter (`python3 - <<'PY'`), when that body is closed by its
delimiter line (backlog 4a1cf1ad).

### File operations

- **Write** that replaces a file with **empty content** (wipes it), or that
  overwrites **git internals** (`.git/**`) → denied. This deny is checked
  before the protected-path `ask`, so a Write over `.git/config` or
  `.git/hooks/**` (both also protected) stays a deny.
- **Write / Edit / MultiEdit / NotebookEdit** of a **protected gate/config
  path** (see below) → `ask` (hardened to deny where no human can answer):
  blastguard can see that the path controls which gates run, but not whether
  the new bytes strengthen or disarm it.
- **Write / Edit / MultiEdit / NotebookEdit** into a **system directory**
  (`/etc/paths.d/x`, `/Library/LaunchDaemons/x.plist`, `/usr/local/bin/x`; the
  same `SYSTEM_DIRS` set and reason as a Bash redirect) → denied (user ruling
  2026-11-01, 0.2.184). The path is judged as written and again where the
  kernel really writes it, so a dangling file symlink, a chain of them, or a
  directory symlink into `/etc` is the same deny. A target inside a safe root
  (a project checked out under `/opt`) is exempt, as for a redirect. A target
  whose symlinks cannot be resolved (a loop, an unreadable link) → `ask`.
  `/var` (`$TMPDIR`, `/var/tmp`) is not in the set.
- Other **Edit / MultiEdit / NotebookEdit** calls are partial edits → allowed.

**This table lists shapes, not verdicts.** Since 0.2.51 the delete/truncate
rows above (`rm`, `find -delete`, `truncate`, `shred`, `>`, `git clean -f`,
`chmod -R`, `chown -R`) resolve to an `ask` instead of a `deny` when — and only
when — every target can be *proven* to sit inside the project tree or `/tmp`;
see [The location axis](#the-location-axis-blast-radius--0251). Anything that
cannot be proven, leaves those roots, or touches a protected path is denied
exactly as before. A truncating `>` is further relaxed by recoverability
(see [Truncating redirects](#truncating-redirects-are-judged-by-recoverability)).

## What it excludes (never blocks)

Routine edits/deletes of repo **config files** are always allowed, even when the
shape looks destructive:

- `.claude/**` and any nested `.claude/`
- `**/settings.local.json`, `**/.claude/settings.json`
- `**/package.json`
- `**/*.toml`, `**/*.yaml`, `**/*.yml`, `**/*.lock`
- `.config/**` and any nested `.config/`

Truncating redirects to `/dev/null`, `/dev/stdout`, `/dev/stderr` are also fine.

Two carve-outs from the `.claude/**` exemption (`src/exclude.rs`
`is_config_file`): `.claude/plugins/**` and `.claude/projects/**` are state
(deployed binaries, transcripts), not config, and are never exempt; and a
repository checked out under `.claude/worktrees/<name>/` is source — the path
*inside* the checkout is matched against the list (so its `Cargo.toml` is still
exempt, its `src/main.rs` is not).

Protected gate paths outrank this exemption and are never exempt: Claude Code settings
and hook wiring (`.claude/settings.json`, `settings.local.json`,
`.claude/hooks.json`, `.claude/hooks/**`), `.githooks/**`, `.git/hooks/**`,
`.git/config` (it decides `core.hooksPath`),
shell rc files (`.zshrc`, `.bashrc`, `.profile`, …), the gate config tomls
(`deny.toml`, `donegate.toml`, `blastguard.toml`, …, `.precommit-audit.toml`),
and the deployed plugin cache's executables and hook wiring
(`.claude/plugins/cache/**/bin/**`, `.claude/plugins/cache/**/hooks/**`) — the
full list is `PROTECTED_GLOBS` in `src/exclude.rs`. Writing to one (Write, Edit,
`>`, `cp` onto, `sed -i`, …) is an `ask`; disarming one without writing to it
(`rm`, `mv` away, `chmod -x`) is a `deny`. A
deployed launcher without its exec bit dies with `Permission denied` and
emits no finding, so the gate goes dark rather than red (backlog 1b82a049).
For the plugin cache paths, removing read/exec (`chmod -x`, `chmod 644`), `rm` and
`mv` are denied; a write (a truncating redirect, `cp` onto, Write/Edit) resolves
to `ask`, which hardens to deny where no human can answer. Reads and `chmod +x`
stay allowed.

## Design bias

The detector only **denies** *clearly* destructive, hard-to-undo patterns, and
stays out of the way of ordinary work: a single non-recursive `rm file.txt`,
appends (`>>`), and fd redirects (`2>&1`, `>&2`) are all allowed. (Exception:
a non-recursive `rm` whose operand is a `.git` entry is denied — in a linked
worktree that is the `gitdir:` file, and removing it severs the checkout;
backlog eba15868.)

**Ambiguity does not fall through to allow.** This paragraph used to say it did,
which was the pre-`Ask` two-valued behaviour and the opposite of what ships:
forcing every construct the analyser cannot read into `Allow` is the fail-open
`model.rs` exists to name and remove (CLAUDE.md 3 cites it as the worked
example). Unanalysable constructs resolve to `Decision::Ask` — not a verdict
about the command, a refusal to guess about one. Prose that describes a safer
system than the code implements is the trap CLAUDE.md 4 forbids, so the
behaviour is stated here instead.

An `ask` produced by the analyser is only emitted where a human can answer it;
in a headless or agent-driven session `Decision::hardened` collapses it to a
`deny`, never to an allow. "Can answer" is `interactive::ask_available`:
`CLAUDECODE=1` **and** `CLAUDE_CODE_ENTRYPOINT=cli` (the only value measured to
be an interactive terminal), overridable with `BLASTGUARD_ASK=never|always|auto`
(unset = `auto`; an unrecognised value behaves as `never`).

**Note — a repeated deny stays `deny`** (operator ruling 2026-09-18,
「ユーザの指示を2度やぶるgateはいらない。2度目はaskせよ」, superseded by the Ask
eradication ruling 2026-12-04, 「permissionのAskは自律運用の邪魔なので根絶したい」;
`downgrade_on_repeat` in `src/main.rs`). When blastguard has already denied the
same effect (tool + command or `file_path` + deny reason) in the same session,
the repeat is recognised and the reason says so, but it is emitted as `deny`
(rule `overlay-repeat-stays-deny`); no `ask` is ever emitted. It never
produces an `Allow`. The ledger is `harness_core::repeat`
(`~/.claude/harness-state/repeat/<CLAUDE_CODE_SESSION_ID>/`); an unset session
id or a ledger IO failure keeps the deny.

**A registered `/flow` driver session never gets an `ask`** (user ruling
2026-11-21,「非破壊はAllow、他はDeny」, refined「またaskされてたけど、これもallowに」).
When the payload's `session_id` has a live registration in the backlog driver
registry (`~/.backlog/drivers/<project slug>/<fnv1a64(session)>.driver`,
heartbeat within 1800 s; read by `src/flow_driver.rs`, project = the canonical
main tree of the payload `cwd`), the Table B.5 layer gives no objection to a
top-level run of a regular file in the session scratchpad
(`/private/tmp/claude-<uid>/<slug>/<session id>/scratchpad/`) or under the own
worktree's `target/` (no same-line writer of it; no injecting variable except a
system-only `PATH`), and every `Ask` still left is printed as `deny` with its
original reason (block log kind `ask-hardened-to-deny`, exact payload
recorded). The repeat-deny downgrade above is skipped there, so a `deny` stays a
`deny`. No registration, a stale one, another session's, or a registry that
cannot be read leaves every verdict unchanged. An unparseable payload carries
no readable session id and is not affected.

What an intervention actually prevented is reviewable after the fact with
`blastguard retro` (see [Retrospective](#retrospective)).

## The location axis (blast radius) — 0.2.51

**Through 0.2.50 the rules judged the SHAPE of a command and never its
LOCATION.** Measured on 0.2.50, real PreToolUse payloads piped into the hook
binary:

```text
rm -rf target   -> deny: recursive rm (-r) can delete an entire directory tree
rm -rf /tmp/foo -> deny: recursive rm (-r) can delete an entire directory tree
rm -rf /usr/lib -> deny: recursive rm (-r) can delete an entire directory tree
rm -rf /        -> deny: recursive rm (-r) can delete an entire directory tree
```

One verdict and one reason for four blast radii that differ by orders of
magnitude. That is not a strict gate but an uninformative one, and an operator
who cannot clear `rm -rf target` does not stop deleting `target` — they reach for
a route with LESS analysis behind it (a python `shutil.rmtree`, a generated shell
script, a bypass-permissions session). The false positives were pushing work out
of the gate's sight.

So 0.2.51 adds an **allowlist of safe roots** (not a denylist of dangerous paths:
a denylist resolves the unlisted case to allow, which CLAUDE.md 3 forbids).
Placement is three-valued in `src/scope.rs` — `Inside` / `IsRoot` / `Outside`,
plus `Undetermined` — and **only `Inside` may relax a verdict**.

- **Safe roots**: the session's `cwd` (its worktree), `CLAUDE_PROJECT_DIR`, and
  `/tmp` / `/var/tmp` (plus `$TMPDIR`). `/`, `/usr`, `/mnt/c/Users`, `$HOME` and
  friends can never become one (`NEVER_A_ROOT`, plus a two-component minimum).
- **What relaxes**: when EVERY target resolves to a strict descendant of a safe
  root, the `deny` becomes an **`ask`** — not an `allow`. Covered verbs:
  recursive/wildcard `rm`, `find -delete` / `-exec rm`, `truncate` / `shred`,
  truncating `>` redirects, `git clean -f`, `chmod -R` / `chown -R`.
  **Exception — recursive `rm` of literal operands** (user rulings 873651b9 and
  3aa215e1: "work products and anything recoverable may be deleted"): it is
  judged by WHAT it destroys. Strictly inside a worktree storage root, `/tmp`,
  `/private/tmp`, `$TMPDIR`, `$HOME/.cache`, `$HOME/Library/Caches`, ignored
  build output in a git work tree, or a git subtree with nothing untracked /
  modified / ignored → `allow`; a git subtree where git reports such content →
  `deny` naming it; the root of any of those areas, `$HOME`, anything directly
  in `$HOME`, or a system directory → `deny` even inside a safe root (0.2.94).
  A git work-tree root is `deny` too, EXCEPT a clone root that lies strictly
  inside `/tmp`, `$TMPDIR`, a cache root or worktree storage: that is an
  `allow` by the earlier class. Anything it cannot determine keeps the
  verdicts above. A build-output-named directory git does not report ignored
  (a tracked `target`) is judged by recoverability like any other git
  subtree. `/var/tmp` is a departure from the spec's "`/var` outside
  `$TMPDIR` is a system dir": paths STRICTLY under `/var/tmp` /
  `/private/var/tmp` are judged by the git classes (and the home / root
  refusals) like any other path, but `/var/tmp` is NOT a temp root — nothing
  there is an `allow` merely for being there. `$TMPDIR` is only a temp root
  when HOME is known and it is not a system directory (e.g. `TMPDIR=/etc`),
  not `$HOME` or an ancestor, and not below `$HOME` (0.2.95).
  Full table: `src/deletion.rs` and the README.ja.md section
  「再帰 `rm` は「何が消えるか」で判定する」.
  **Exception — linked worktree checkouts** (user ruling 2026-11-07, 0.2.287:
  work products in a managed disposable place may be deleted): git's
  working-tree discards (`restore`, `checkout --force` / `-- .` / `-- <path>`,
  `reset --hard`, `clean -f[dx]`, `switch --force` / `--discard-changes`,
  `stash -u` / `-a`) are `allow` when the directory git discovers its repo
  from (`-C <dir>`, else the segment's resolved cwd, `cd D && ` included) is
  ITSELF a linked worktree checkout directly under a worktree storage root —
  observed on disk (a real directory whose `.git` is a `gitdir:` FILE, no
  symlink below the storage root), never inferred from the path string. Only
  for one plain `git` command line (`git_worktree_eligible`), with no global
  option but `-C` (once) and a `--work-tree` naming the same checkout. A
  primary tree, a checkout subdirectory, an unresolvable or `..` spelling, a
  compound line and every probe failure keep the verdicts above. **Narrowed
  by user ruling 2026-11-20 (backlog 606a93ab):** the unconditional `allow`
  applies only to the session's OWN checkout (the one containing the session
  cwd). In any other linked checkout (another session's; also when there is no
  session cwd) a discard is `allow` only when `git status --porcelain
  --untracked-files=all --ignore-submodules=none` (plus `--ignored` for
  `clean -x`/`-X`) is empty and every `git ls-files -v` entry is `H`; any
  uncommitted change, or a probe that fails or times out, is `ask` (subagent:
  `deny`). Cleanliness is of the whole checkout, not per pathspec; `stash
  drop` / `clear` stay `deny` (`refs/stash` is shared by every worktree of a
  repo). A recursive wildcard `rm` whose literal parent is STRICTLY inside such
  a checkout (`rm -rf <wt>/subdir/*`) is `allow` under the `/tmp`-wildcard
  line rule; a protected parent (`<wt>/.githooks/pre-*`) and the checkout
  itself (`<wt>/*`) keep their verdicts. `git clean`'s confinement is now
  judged against the directory `-C` / `--work-tree` name (it used to be the
  session cwd); an unplaceable one keeps the old base.
- **What does not** (each pinned by a test in `tests/scoped_destructive.rs`):
  anything outside every safe root; anything that is not a literal path (`$VAR`,
  `~`, `` `pwd` ``, `*`, `{}`); an unresolvable `cd`; a relative operand a `cd`
  takes out of the tree; **a safe root itself** (`rm -rf .` takes `.git` with
  it); **protected gate paths** (`.git`, `.claude/settings.json`,
  `.githooks/**` are not excused by being nearby — the one exception is a
  copy strictly inside a linked git worktree checkout under a worktree storage
  root, named by an absolute path in a single plain command or a
  Write/Edit, which is that checkout's own work, per the 2026-10-03 user
  ruling — a relative path after a leading `cd D && ` counts as `D/<path>`
  when `D` is a literal, existing, absolute directory with no `.`/`..` and
  the rest is joined by `&&` only, see `literal_cd_and_rest`); **a symlink that leaves the
  tree** (real paths are resolved first); and an unfiltered whole-tree walk such
  as `find . -delete`.
- **`ask` only where a human can answer.** In headless runs, condukt workers and
  cron, `Decision::hardened` turns it straight back into a `deny`. **0.2.53
  qualified that sentence**: the approval memory (below) is consulted BEFORE
  hardening, so a headless run CAN be allowed by an approval a human gave in an
  interactive session for this exact effect — which is the point of the feature,
  since the autonomous sessions are the ones drowning in unanswerable asks. That
  approval is a record of a human decision about these parameters, these real
  paths and this content, and it lapses the moment any of them moves. **With an
  empty memory (first use) the threat model is identical to 0.2.50.**
- Library use (`detect::detect`) stays location-blind. The real-path resolution
  is an injected `scope::RealPathResolver` that only the hook binary supplies, so
  `detect` is still pure and condukt / specguard / daily's `sh -c` verdicts are
  unchanged.

## Truncating redirects are judged by recoverability

A single `>` (and `N>`, `&>`) to a target that is not `/dev/null` & co. or an
exempt config file is no longer a flat deny. In order (`src/detect.rs`, the
truncating-redirect arm; `src/reversible.rs` `probe`):

1. A protected gate/config path → `ask`; a target inside a system directory →
   `deny`. The system-directory check is made on the text **and** on where the
   kernel really lands it (deepest existing ancestor canonicalised, so
   `<proj>/esc/etc/new.conf` with `esc -> /` is `/etc/new.conf`; backlog
   2287ebae). The `>>` append loop makes the same two checks.
2. The target **does not exist** → allowed (no prior bytes to destroy) —
   unless its real landing could not be resolved (e.g. an unsearchable
   ancestor), which is an `ask`.
3. The target is inside a git work tree whose `git status` answered **and** it
   lies inside this session's safe roots (or a linked worktree checkout under
   a worktree storage root) → allowed, unattended. By operator ruling
   2026-09-18 this covers tracked-clean, tracked-modified **and untracked**
   files alike — `RecoverableFromGit` means "inside a work tree", not "git
   holds these bytes" (see the doc on `reversible::Recovery`).
4. The target exists outside any git work tree and sits strictly inside the
   real `/tmp` or `/private/tmp` (never `$TMPDIR`) → allowed, unattended (user
   ruling 2026-10-28: truncation there is disposable work). Only when every
   one of these is observed: no glob/expansion, no `.git` component and not a
   protected path, no symlink and no residual `..` between the root and the
   target, no `.git` entry in any directory from the target up to the root,
   and the target is a regular file with exactly one hard link
   (`temp_disposable_redirect_target`). Any IO error keeps step 5.
5. Otherwise the location axis below applies: confined to a safe root → `ask`
   (deny headless); anything else, including a probe that did not answer, →
   `deny`.

Since 0.2.150 (backlog 1fd5a731) the `>` and `>>` scans do not read the body
of a **quoted-delimiter** here-document (`<<'EOF'`, `<<"EOF"`, `<<\EOF`) that is
effectively the whole command and is fed to `cat`, `tee` or `git commit -F -`
(no `|`, `;` or `&`, a closed body, only blank or comment lines after it),
whatever file the opener writes to. The shell never runs a redirect in that
body, so `cat > src/x.rs <<'EOF'` whose body holds `/// corrupt => \`Err\`` is no
longer denied as ``> `Err` ``. The opener's own target is still judged by the
steps above, and every other rule still reads the body. An unquoted delimiter,
an unterminated body, an interpreter or shell reader, or any command after the
here-document keeps the body in the scan, as before
(`redirect_view_without_quoted_here_document_body` in `src/detect/heredoc.rs`).

Measured on the 0.2.108 debug build (2026-10-14): `echo hi > existing.txt` on
an untracked file in the session's git repo → allow; the same to an existing
file under `/tmp` outside any repo → `ask` (interactive) / `deny` (headless).
Step 4 (2026-10-28) changed the second case to allow;
`tests/tmp_truncation_recoverable.rs` pins it.

## Approval memory: an `Ask` a human answered is not asked again — 0.2.53

`Ask` is correct and it is also **repetitive**. A command a human approved five
minutes ago is asked about again on the next run, and the next. That is not a
cosmetic complaint: it is the exact failure mode that got the sibling crate
`taintguard` **retired by user ruling on 2026-08-24**, because a gate that asks
about ordinary work teaches its operator to stop reading the question. 0.2.53
removes the repetition **without removing the question**.

### The key is the EFFECT, never the script

An approval's fingerprint contains three things. Change any of them and it is a
different key:

| component | what changing it does | why it is in the key |
|---|---|---|
| whitespace-normalised command text | approving `chmod -R 755 sub` says **nothing** about `chmod -R 777 sub` | the effect lives in the parameters |
| every token's **resolved real path** | re-pointing a symlink after the approval **moves** the key rather than inheriting it | `exclude.rs` deliberately does not canonicalize, so "approve once, then swap the link" would otherwise become available the moment a memory exists |
| every target's **content hash** | a target that changed under a standing approval is **re-judged** | 「過去に実行されても変更があったときは再度判断すべきである」 |

And it is bounded by WHERE the effect lands: a fingerprint is only computable
when every token resolves **strictly inside** a safe root
(`scope::Placement::Inside` — the one variant that module documents as allowed to
relax a verdict). An effect reaching outside the project is not "approved with
caveats"; **it is not representable in this store at all.**

### One direction only: `Ask` → `Allow`

The downgrade lives in the **single** `Decision::Ask` arm, so `Deny` is
structurally out of reach — not "not currently downgraded" but unreachable from
this function's only mutating arm. It never widens a blast radius and never
manufactures an approval.

### Recording happens on PostToolUse, the only place a human's "yes" is observable

A `PreToolUse` hook **cannot know what the human answered**. So the store has two
tiers:

1. **PreToolUse** — no approval on record: return the `ask`, and leave behind a
   PENDING fingerprint of the world as the human is about to see it.
2. **PostToolUse** (`blastguard record-approval`) — promote the pending entry.
   **The tool having actually RUN is the evidence they said yes**: a `Deny` never
   reaches `PostToolUse`, and a refused `Ask` never runs, so only
   actually-executed commands are ever recorded.

A pending entry is **never** an approval. Treating it as one would approve every
command blastguard had merely asked about, including the ones that were refused.
Promotion **consumes** the pending entry: one ask, one approval.

The same asymmetry is why the fingerprint cannot simply be recomputed at
`PostToolUse` time — by then the command has already changed the very targets it
hashes (`rm -rf x` leaves `x` absent), so a recomputed key would describe a state
no future `PreToolUse` ever observes. The recorder therefore looks the entry up
by command identity alone and promotes the fingerprint `PreToolUse` computed:
**the state the human actually looked at.**

### Every unknown resolves to "no approval", i.e. the ask stands (CLAUDE.md §3)

`Lookup` is three-valued (`Approved` / `NotRecorded` / `Undetermined`), not a
bool. None of the following can produce `Approved`:

- **expansions, substitutions, quoting** (`$VAR`, `` `cmd` ``, `'`, `"`, `\`) —
  a value that only exists at run time means the same TEXT is not the same
  EFFECT; and quoting is something the whitespace tokeniser cannot faithfully
  split, so an **imperfect tokenisation degrades to "ask"** rather than being
  papered over with a second, driftable copy of `detect`'s parser;
- any token that does not resolve strictly inside a safe root (`Outside` and
  `IsRoot` both refuse);
- a target that exists but cannot be read, or exceeds the 64 MiB hashing cap;
- store IO failure, an entry that does not parse, or an entry that **does not
  name the fingerprint it is filed under** (so a truncated or hand-edited file
  cannot earn an approval from its filename alone);
- an empty store → `NotRecorded`, i.e. first use, i.e. ask.

**No path returns `Approved` on the strength of something it failed to read.**

### Anti-vacuity controls (`tests/approval_memory.rs`)

Measuring only "it stopped asking" passes when nothing ever asked, so both
directions are measured. Observed RED before GREEN — four controls failed on
exactly the four "the memory works" assertions:

| # | control | expected |
|---|---|---|
| 0 | baseline with no memory | **asks** (without this, every "does not ask" below is vacuous) |
| i | second run, same command, same parameters, unchanged target | does not ask |
| ii | parameters changed (`755`→`777`, extra operand) | **asks again** |
| iii | target content changed | **asks again** |
| iv | effect reaching outside the project | **asks however often it runs**, and **no entry is created** in `approved/` |
| v-a | same sequence against a **different store** | **asks** (proof that (i) is reading the store) |
| v-b | PostToolUse step **omitted** | **asks** (proof that a pending is not an approval) |
| — | `Deny` after any number of recorded runs | still `Deny` |
| — | a command containing an expansion | never recorded |

Not a `TempDir`, on purpose: **`/tmp` is a blastguard safe root**, so a project
built under it has no "outside" and control (iv) would be unwritable.
`CARGO_TARGET_TMPDIR` sits under `target/`, which is not a root, so the
inside/outside distinction survives.

### Where it lives

`~/.blastguard/approvals/{pending,approved}/`, overridable with
`BLASTGUARD_APPROVALS_DIR` — an override that exists not for convenience but
because control (v-a) is unwritable without it. One file per approval rather than
an index: concurrent sessions share this store, an index would need a lock, and
that lock's failure would have to resolve to `Undetermined` on every read.
Writes go through temp + rename, so a reader never sees a half-written entry.


## Subagent Ask relay: enqueue only (the relay itself moved to `askrelay`)

User rulings, 2026-11-14 (verbatim): 「sub agentのAskはmainで裁定する」,
「この仕組みはコードで強制する、どうせわすれる」, 「gateにそんな例外は追加してほしくない」.
The relay's hooks (Stop, PostToolUse, PostToolUseFailure) and the `dismiss`
command moved to the separate **`askrelay`** GATE plugin on 2026-11-17 (see
`crates/askrelay/README.md`). blastguard keeps only two things:

1. **Enqueue + deny note (PreToolUse).** Inside a subagent nobody can answer a
   permission prompt, so an `Ask` is hardened to a `Deny` (`harden_for_subagent`,
   unchanged). When it was a Bash `Ask` and the main session itself could ask
   (`interactive::ask_available`), a `queued` record (id `bgr-<12 hex>`) is
   appended to `~/.blastguard/relay/<session_id>.jsonl` (override:
   `BLASTGUARD_RELAY_DIR`) through `harness_core::relay` — the queue format
   shared with `askrelay` — and the id is appended to the printed deny reason.
   A true `Deny`, a main-session `Ask`, and a headless subagent `Ask` are never
   queued. If the record cannot be written the verdict is still `Deny`, and the
   reason says the record failed and why.
2. **Denial record.** A main-session `Deny` of a Bash call whose command and cwd
   are byte-identical to a queued entry is recorded on it (`mark_denied`), and
   the deny reason names `askrelay dismiss <id> --reason "<why>"`.

**Fail-closed without askrelay.** `harden_for_subagent` stays here, so a
subagent's `Ask` is still a `Deny` when `askrelay` is not installed or is
disabled; what is lost then is only the main-session reminder (nothing blocks
the main session's Stop on the queued entry). The queue path, the
`BLASTGUARD_RELAY_DIR` variable, the `bgr-` id prefix and the JSONL format are
unchanged.


## Why it exists

In agentic coding, a single `rm -rf`, `git reset --hard`, `git clean -fdx`, or
`>`-overwrite can wipe out uncommitted work or a huge directory in an instant.
These are irreversible, and because they arrive buried inside a stream of tool
calls, expecting a human to catch each one by eye isn't realistic. blastguard is
a safety net dedicated to intercepting only that small set of destructive-yet-
irreversible patterns before they run — deterministically, via a pure function —
and it favors reliably stopping the clearly dangerous over casting a wide net
that gets in the way of ordinary work. Undetermined outcomes (a panic inside the
analyser) resolve to a deny, not to a silent allow — see the table at the top
of this README for how each undetermined case is resolved.

## Also a library

`src/lib.rs` exposes the same detection to other crates in this repo (pure, no
I/O): specguard's forge runs an LLM-generated `test_cmd` through `detect::detect`
before ever handing it to `sh -c`, and condukt's verifier refuses a destructive
verify command the same way.

The graded risk/reversibility classifier (`classify`) and the diff-level risk
signals (`diffrisk`) that used to live here moved to the `riskgrade` crate on
2026-11-17 (user ruling: blastguard holds the command-safety verdict only); see
`crates/riskgrade/README.md`. riskgrade still reuses `detect::detect` for its
local-destruction tier.

## Build

The CLI surface is minimal: `--version` / `-V`, `--help` / `-h` and `--protects`
(the gate's protection statement from `src/protection.rs`: PROTECTS / AGAINST /
GROUNDS lines) short-circuit before stdin is touched; `retro` runs the
[retrospective](#retrospective); `record-approval` reads a PostToolUse payload
(the approval-memory recorder); `relay mark-executed | mark-relayed | stop |
dismiss` is the [subagent Ask relay](#subagent-ask-relay-a-subagents-ask-is-adjudicated-in-the-main-session);
otherwise it reads a PreToolUse payload from stdin.

| env var | effect |
|---|---|
| `BLASTGUARD_ASK` | `never` / `always` / `auto` (default): whether an `ask` may be emitted or is hardened to `deny` (see [Design bias](#design-bias)) |
| `BLASTGUARD_APPROVALS_DIR` | approval-memory store location (default `~/.blastguard/approvals`) |
| `BLASTGUARD_RELAY_DIR` | subagent Ask relay queue location (default `~/.blastguard/relay`) |
| `BLASTGUARD_BLOCK_LOG_DIR` | block log directory (default `~/.blastguard/blocks`; file `blocks.jsonl`) |
| `CLAUDE_PROJECT_DIR`, `TMPDIR`, `HOME` | read by the hook to build the safe roots |
| `CLAUDE_CODE_SESSION_ID` | keys the repeat-deny ledger |

```sh
cargo build --release -p blastguard   # -> target/release/blastguard
make bins                             # refresh bundled per-platform binaries
cargo test -p blastguard              # unit + integration tests
```

### Where integration-test fixtures live (backlog 37955e32)

Integration tests that drive the real hook binary build their fixtures —
including repos made with `git init` / `git worktree add` — under
`neutral_base()` from `tests/support/neutral_base.rs`:
`$HOME/.blastguard-test-fixtures/blastguard-worktree-root-fixtures/run-<pid>-<nanos>[-n]`
(when `BLASTGUARD_TEST_FIXTURE_DIR` is set it is the only candidate, with
`blastguard-worktree-root-fixtures/run-*` below it). Each test-binary run
creates its own directory with `create_dir`.

- **Never under `target/`**: a nested `.git` left in a worktree's ignored
  `target/` makes the forced `git worktree remove` check answer Ask (subagent:
  Deny), correctly, so the worktree could not be removed without a prompt.
- **Never on a safe root**: `/tmp`, `/private/tmp`, `/var/tmp` are temp safe
  roots; `$TMPDIR` (macOS `/private/var/folders/...`) is a temp root and a
  system directory for the deletion principle. Either lets the fixture's
  location decide the verdict. Before use, two calibration probes against the
  real hook (`rm -rf` outside the cwd exactly Deny, inside the cwd exactly Ask)
  must pass, or the base panics.
- **Self-clean**: at process exit (`atexit`) each run deletes its OWN run
  directory, only if `symlink_metadata` shows a real directory (not a symlink)
  whose canonical path is the one it created. A failure is reported on stderr;
  it never panics and never deletes anything else.
- **Prune**: at start, a run deletes `run-*` entries DIRECTLY in the dedicated
  `blastguard-worktree-root-fixtures` directory that are real directories
  (symlinks and non-directories are skipped), untouched for 24 hours, and whose
  canonical path is exactly `<canonical dedicated dir>/<name>` — leftovers of
  runs killed before their self-clean. Anything doubtful is skipped;
  `remove_dir_all` does not follow symlinks inside the tree.
- Some tests that create no git repo still put scratch under
  `CARGO_TARGET_TMPDIR`.

The hooks (`hooks/hooks.json`): **PreToolUse** with matcher
`Bash|Edit|Write|MultiEdit|NotebookEdit` (timeout 10) calls
`${CLAUDE_PLUGIN_ROOT}/bin/blastguard`; **PostToolUse** with matcher `Bash`
(timeout 10) calls `${CLAUDE_PLUGIN_ROOT}/bin/blastguard record-approval`.
The subagent-Ask relay hooks (PostToolUse / PostToolUseFailure `mark-executed`,
PostToolUse `SendMessage` `mark-relayed`, Stop `stop`) are no longer
blastguard's: they belong to the `askrelay` plugin (`crates/askrelay`).
blastguard only enqueues a subagent Ask and still denies it in the subagent.
`bin/blastguard` is a POSIX-sh launcher that execs the matching
`blastguard-<os>-<arch>` build. If no build is bundled for the host platform,
the launcher prints a warning to stderr **and emits a PreToolUse decision**
saying the call was not evaluated: `ask` when `BLASTGUARD_ASK=always`, or when
it is `auto`/unset and `CLAUDECODE=1` with `CLAUDE_CODE_ENTRYPOINT=cli`;
`deny` otherwise (the same policy as `interactive::ask_available`). It does not
exit silently, because a silent exit 0 is an allow. (Until this was fixed the
launcher exited 0 with no output — a fail-open — and this README said so.)

## Retrospective

The implementation lives in overwatch since 2026-11-17 (`crates/overwatch/src/retro.rs`, `overwatch::retro`). blastguard keeps the CLI (`blastguard retro`, unchanged) and its reason -> rule-id table (`blastguard::rule_id::rule_id`), which it injects into `overwatch::retro::scan_dir`; overwatch cannot depend on blastguard because blastguard already depends on overwatch.

A gate's own log answers "what did it say", never "did it prevent anything".
`blastguard retro` answers the second by joining each PreToolUse verdict in the
Claude Code transcript to the `tool_result` for the same `toolUseID`:

```sh
blastguard retro                              # this project, inferred from cwd
blastguard retro --project /path/to/repo
blastguard retro --dir ~/.claude/projects/-path-to-repo
blastguard retro --list                       # one row per intervention
blastguard retro --rule-id rm-recursive       # listing narrowed to one rule (implies --list)
```

Without `--list` it prints a per-rule count table. An unknown argument, or a
flag missing its value, exits 2.

Each intervention gets a tri-state outcome — `executed-anyway` (a human said
yes, so the gate prevented nothing that time), `not-executed`, or `unknown`. A
missing `tool_result` is never counted as a prevention: an abandoned turn or a
truncated transcript would otherwise inflate the gate's apparent value.

Gates that block by exiting non-zero rather than printing PreToolUse JSON
(`guard-maintree-bash.py` and friends) are parsed too, so the review compares
every gate that stopped a call on the same footing.

Reading no transcripts prints `UNDETERMINED` and exits **2** rather than an
empty table — "I measured nothing" must not render as "nothing was wrong",
which is the failure mode this whole crate is built to remove.

Two things the report deliberately does not claim: an approval does **not**
establish that stopping was wrong (only that nothing was prevented), and a
command the agent rephrased and re-ran is **not** detected — so prevention
counts are an upper bound. Both qualifiers are printed with the numbers.

## Block log: every block records exactly what it blocked

User ruling, 2026-11-14 (verbatim): 「…完全なコマンドが残っていないため、これ以上は
切り分けられません。というのは大変愚かなので記録をとること。止めたなら止めた責任をとる」.

Every printed `Deny` or `Ask` appends one JSON line to blastguard's own
`~/.blastguard/blocks/blocks.jsonl` (override: `BLASTGUARD_BLOCK_LOG_DIR`, file
`<dir>/blocks.jsonl`), independent of overwatch (`harness_core::blocklog`, `crates/harness-core/src/blocklog.rs`; moved out of blastguard 2026-11-17, blastguard makes the calls). An `Allow`
writes nothing. Fields: `v` (2), `ts`, `blastguard_version`, `session_id`,
`agent_id` (null outside a subagent), `cwd` (payload value, opaque, never
inspected), `tool_name`, `command` (Bash, byte-exact, never truncated),
`file_path` (file tools), `tool_input` (the full payload value),
`tool_input_capped`, `tool_input_bytes`, `tool_input_sha256` (of the compact
JSON serialization), `decision` (printed `deny`/`ask`), `decision_kind`
(`deny`, `ask`, `ask-hardened-to-deny` for a subagent/headless Ask,
`deny-downgraded-to-ask` for a repeat deny, `panic-blocked` for a panic on the
verdict path blocked with exit 2), `original_decision` (the detector's own
verdict before hardening/downgrade: `deny`, `ask`, or `undetermined` for a
panic; present and non-null for every `decision_kind`, so a downgraded repeat
of a headless-hardened Ask says `ask` and a downgraded real Deny says `deny`;
absent only in v1 records, where absence never means `deny`), `actor`, `system_harm`, `reason` (exactly as
printed), `rule_id`, and `raw_payload` (the raw stdin, only when the payload
could not be parsed or the verdict path panicked).

Only the `tool_input` copy is capped: above 1 MiB of compact JSON (a large
`Write` content) it is `null` with `tool_input_capped: true`; the length, the
hash, `command` and `file_path` are kept. Nothing is redacted; the log is local
under `$HOME` and never sent anywhere.

The record is written after the verdict is decided and before it is printed.
It cannot change the verdict. If it cannot be written (or the write panics), the
printed reason gets a paragraph containing `could NOT be recorded` with the
error, and stderr warns too — a lost record is never silent. The overwatch
ledger line below is still written.

This is the complement of the relay: the relay queues only a subagent's Bash
`Ask` for re-execution in the main session; the block log records every block,
true `Deny`s and main-session `Ask`s included.

## Context recorded in the violation ledger (overwatch)

Each Deny/Ask appends one line to overwatch's
`~/.overwatch/<project-key>/overwatch/violations.jsonl` after the decision has
been printed (a failed append only warns on stderr; the decision is unchanged).
Optional fields: `decision` (final `deny`/`ask`), `tool`, `command` (Bash,
verbatim), `target` (file-tool path), `cwd` (as given), `actor`
(`subagent`/`interactive`/`headless`), `system_harm` (`true` only for a
system-harm deny). Older lines lack these fields, which means **unknown**, not
false. Commands are stored verbatim and may contain secrets; the ledger is
local under `$HOME` and there is no redaction.

### `blastguard log` — read-only ledger listing

The implementation lives in overwatch since 2026-11-17 (`crates/overwatch/src/blastguard_log.rs`, also reachable as `overwatch blastguard-log [OPTIONS]`); `blastguard log` is kept as a compatibility path that dispatches to it with the same arguments and output.

```
blastguard log [--decision deny|ask] [--rule <id>] [--since <RFC3339|Ns|Nm|Nh|Nd>]
               [--system-harm] [--subagent | --interactive] [--json]
```

Lists the `source=blastguard` lines of the current project's `violations.jsonl`
in file order. Never reads stdin, never modifies the ledger. `--since` takes
`<digits>s|m|h|d` ago or an RFC3339 timestamp in UTC `Z` form only (offsets
such as `+09:00` are rejected). Text mode prints
`decision=<v> actor=<v> system_harm=<v> rule=<id> tool=<v> cwd=<v>` followed by
`command=<v>` (Bash) or `target=<v>` (file tools); a line with unknown tool
prints both as `unknown`. Values are escaped: `\n` `\r` `\t` as two-char
escapes, other chars below 0x20 and 0x7f as `\xHH` (lowercase), backslash as
`\\`, and C1 controls (U+0080-U+009F), U+2028/U+2029 and bidi controls
(U+061C, U+200E, U+200F, U+202A-U+202E, U+2066-U+2069) as `\u{XXXX}`
(uppercase hex), no quoting, so one entry is always one line and a value
cannot visually reorder it. Limits: values are not quoted and spaces / `=`
are not escaped, so a value containing ` key=...` (e.g. a cwd
`/tmp/x command=ls`) can look like an extra token on the same line. Use
`--json` for exact, unambiguous parsing. `--json` prints one
object per line (`ts, rule, decision, tool, command, target, cwd, actor,
system_harm`). A field missing from an old ledger line is
`unknown` (text) / `null` (JSON), never guessed. **A filter never matches an
unknown field**; such entries are dropped and stderr reports how many were
`excluded`. Exit codes: `0` success (an absent ledger prints `no ledger at
<path>` on stderr), `2` usage error, `3` ledger path/read failure (stdout empty),
unparsable line (`line <N>` on stderr; valid entries are still printed) or
stdout write failure. Commands are printed verbatim and may contain secrets
(the ledger is local under `$HOME`).
