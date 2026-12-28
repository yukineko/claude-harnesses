# Blastguard rulings

Moved verbatim from the per-project memory directory on 2026-12-13 (user ruling: memory dir <= 10240 bytes; non-rules live in repo docs, rules are enforced by mechanisms). One section per ruling note; dates and quotes preserved. Emails removed. Where a note cited a rule/test file that exists in the repo, it is listed under "enforcing rule/test".

### blastguard-cmdstyle-only-20261229 (SUPERSEDES every ruling below)

User ruling 2026-12-29, verbatim:
「blastguardはコマンド実行の範囲のいとし、それ以外のことは一切するな。そして、cmdstyleにのっとっているかどうか、それ以外のコマンドについてはすべて拒否するだけとせよ。worktree内、temp内の処理についての判定はするな」
「cmdstyleを独立にする意味があると思ってないので、それも統合する。」
Earlier the same day: 「blastguardの処理ばかりやっていて、実用性がまったくない状態になっている。今の作業をやったあと、今後システムの破壊をするもの以外のすべてを凍結する」 (scope answer: 「blastguard の判定も縮小」).
Spec: docs/specs/blastguard-cmdstyle.md. The rulings below describe the removed analyser and no longer bind blastguard's decision; they are kept as history.

### askrules-own-worktree-container-ruling

- source memory file: `askrules-own-worktree-container-ruling.md`
- description: 2026-11-28 ruling — askrules \"own worktree\" = any real linked worktree directly under a fixed container; other sessions' worktrees are not excluded
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-28 (AskUserQuestion 「コンテナ内なら可 (推奨)」): blastguard Ask learning treats any real linked worktree directly under a fixed container (`<main parent>/.harness-worktrees`, `<main>/.claude/worktrees`, `~/.condukt/worktrees`) as Worktree class for learned Allow. The spec line "another session's worktree is NOT Worktree" is dropped. The hook only sees cwd, so it cannot tell sessions apart; the exposure is reversible git ops (add/commit).

**Why:** 15 adversarial rounds kept finding holes in a session-identity definition that the hook cannot observe; 「万能はめざさず…失敗しつづけるを避けられるなら十分」.

**How to apply:** re-anchor tests asserting other-session worktree → not Allow; forgery steps (`cp .git`, `git worktree repair`) being detector-Allow go to a separate detector backlog item. Own scratchpad stays SID-fixed-position (`/private/tmp/claude-<n>/<proj>/<SID>/scratchpad`). Related: [[rulings-20261128-redirect-rm]], [[blastguard-ask-learning]].

### blastguard-alias-range-deny

- source memory file: `blastguard-alias-range-deny.md`
- description: Ruling 2026-11-30 — any alias/unalias inside a command is range-Deny; no per-name shadow checks
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling (2026-11-30): of the options offered, the user picked 「コマンド内のalias定義を全Deny」. A command word `alias` or `unalias` makes the whole command range-Deny, through any wrapper. It is a data table row, like su/sudo/doas.

The user's concern, verbatim: 「原理原則をまもっているかが気になる。aliasまでやったらなんでもできそうなので」. A per-name patch (for example, dropping the overwatch exemption only when it is shadowed) breaks the D-1 rules-only principle.

**Why:** blastguard cannot follow alias expansion (words.rs:114). Any exemption keyed on a command name can be defeated with an alias.

**How to apply:**
- Never write per-name shadow checks.
- Aliases that come from the user profile or shell snapshot are a separate, still-open question. That route was not chosen; it needs RED and backlog first.
- Related: [[blastguard-d1-discard-functions-rules-only]], [[blastguard-must-resolve-statically]].

### blastguard-ask-learning

> **SUPERSEDED / RETIRED (user ruling 2026-12-14 「廃止する (推奨)」).** Ask learning is retired. Phase 1 removed the `overwatch ask-learn` subcommand and its Stop hook; phase 2 removed the consumer side (`learned_overlay`, `crates/blastguard/src/learned.rs`, `src/askrules/`, `harness_core::asklearn`). Reason (observed by a read-only trace, then by the unchanged Allow/Deny test results): the mission filter (`mission::apply`, `mission.rs` "Never returns Ask") resolves every Ask to Allow/Deny before the learned lookup, so the learned overlay was unreachable. The text below is the historical record and is NOT current behaviour; the protections for `.blastguard/learned/**` and the ask-rules override in `exclude.rs` stay (removing them would turn kept Denies into Allows).

- source memory file: `blastguard-ask-learning.md`
- description: learn Allow/Deny from user's Ask answers by shape; 2026-12-04: 1 approval/0 declines → Allow (was 3/2/0), protected config included, system harm never; plus replay→RED→rule fix; 1 decline → Deny
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User 2026-12-06 (verbatim): 「askされてuserがyesにしたものはそもそもdenyにすらしないのならallowにするように自律的に学習し更新し適用してほしいし、それが目的の依頼をしている」 — the PURPOSE of the whole Ask work is autonomous learn→update→apply of Allow from human yes. Observed 2026-12-06: status.json new_promotions 0; former-Ask shapes are denied even in main-session relay re-runs, so no human yes reaches the learner (suspected starvation; investigation in progress). Follow-up same day: 「個別の問題として対処しないですませる仕組みを用意してほしい」 — the fix must be a general mechanism (learning loop that turns human yes into Allow and applies it automatically), not per-command patches like plugin-allow / python-spelling one-offs. Further (same day): 「これも色々のsessionから記録があがっているはずなので、これを解決する仕組みを用意する。またばらばらになっているというルールをまとめていく、最適化する仕組みそのものを用意する」 → two mechanisms: (A) cross-session record mining (blocks.jsonl, relay queues, decision logs from all sessions) that resolves recurring denials automatically via the learning loop; (B) a rule-consolidation optimizer that detects fragmented/duplicated rule logic (e.g. 10+ separate python-name predicates) and drives it into one shared table — run continuously, not as one-off cleanups. Both belong in DESIGN-autonomous-harness (S3 miners + new phase).

User request 2026-11-28 (verbatim): 「これをもとにして、AskではなくAllow/Denyに判定していくこと、また継続的にこれをもとにして判定していくこと、その仕組みそのものをいれてほしい」
Context measured: 676 real interactive Asks (2026-11-14..11-28): 610 approved+ran, 40 approved but command errored, 2 declined (both `git add -A`), 0 system harm; replayed on 0.2.974: 588 still Ask.

Rulings (AskUserQuestion, all recommended):
- Learning unit = shape: rule_id + statically resolved target class (worktree / scratchpad / config / system / undetermined) + command verbs. System harm and protected config (settings.json, ~/.zshrc, .githooks) are never auto-Allowed.
- Threshold: same shape approved ≥3 times from ≥2 sessions with 0 declines → Allow; any decline → Deny.
- Applied immediately: learned table regenerated deterministically from the log at each Stop/audit; blastguard reads it on the next decision. Every Allow promotion is also filed as a backlog item with a RED for a permanent rule fix (table shrinks as fixes land).

Rulings 2026-11-28 (2nd AskUserQuestion, after the verifier showed `unknown|none|git` learned Allow for `git push --force origin main` / `git branch -D main` / the declined `git add -A && git commit`):
- Shape verbs include subcommand + destructive flags (e.g. `git push --force`, `git branch -D`), not just the basename.
- Inline interpreter programs (heredoc / -c / -e) put a hash of the program body in the shape; only repeats of the same body are learned; a changed body Asks again.

**How to apply:** do not re-ask these parameters. Related: [[blastguard-decision-log-review]], [[blastguard-scope-only-command-safety]], [[system-harm-always-deny]].

Ruling 2026-11-28 (verbatim): 「すすめて。たぶんコードだけでまとめるのは集中できなくなるのでよくない。あと万能はめざさず簡単になるとか失敗しつづけるを避けられるなら十分」
**Why:** extraction holes kept failing verification; all-in-code rules were unreviewable.
**How to apply:** shape extraction stays in code (parser); Allow/Deny rules + learned table move to a declarative data file (TOML, workspace dep). Never-allow classes / `?` / unknown-field → no-match stay in code. Aim for simple and "stops failing repeatedly", not completeness.
Follow-up ruling 2026-11-28 (verbatim): 「すべてをデータにする必要もない。コードをつかうことも間違ってはいない。ただし処理するコードはまとまった形のlibとかにしてほしい」
**How to apply:** data only where it simplifies; rules may stay in code, but the deciding code must live in one cohesive lib module (one entry point: facts → decision), not scattered.
Ruling 2026-12-04 (verbatim): 「あとここまでのblastguaedのpermissionのログでyesにしたものは基本allowにするようにしてほしい」「可能ならiroのプロジェクトも」. AskUserQuestion answers: 即時＋恒久の両方 (threshold lowered to 1 approval / 0 declines AND replay all approved commands → RED + rule fix per rule group); protected config (protected-path, settings.json/.zshrc/.githooks) approvals ARE included (supersedes the 11-28 "never auto-Allow protected config"). System harm stays Deny. Measured then: 622 resolved answers (621 yes, 1 no = git add -A), 0 system harm, 520 distinct shapes, 0 learned Allows under 3/2/0; iro project approvals are in the same global ~/.blastguard/learned/state.json (71 samples).
Follow-up rulings 2026-12-04 (AskUserQuestion, recommended picked): (a) script-file runs (replay G1/G2, 232 approvals) → learned table is enough, NO permanent Allow rule; the 11-17 script-quarantine plan stays. (b) whole-tree stage keeps per-shape learning: declined `git add -A` → Deny, approved-only shapes (`git commit -a`…) → Allow. (c) gate self-files (blastguard learned table ~/.blastguard/learned, blastguard rules/binaries) are NEVER learned-Allow even though protected config otherwise is — blocks agent self-grant. Permanent RED+fix only for non-conflicting replay groups (node --test/--check, worktree remove --force merged, python -m / module allowlist).
Ruling 2026-11-28 (verbatim): 「allowだが、これはdenyするを書ければ問題は軽量になる。そこを正規表現までふくめればもっとカバレージできる。問題が複雑になっているとは思うので、コードだけでなんとかするとかはしない方がいい気がするし、それは判断して適用して」
**Applied as:** rule file supports allow + `except` (deny) clauses. Regex is allowed ONLY on the restricting side (deny / except / "not learnable"), matched against shape fields and the raw command text; regex can never produce or widen an Allow. This keeps the parser-not-heuristics ruling for Allow while letting regex add coverage cheaply on the safe side.

### blastguard-ast-structural-direction

- source memory file: `blastguard-ast-structural-direction.md`
- description: 2026-11-17 user rulings — blastguard stops per-issue patches; AST supported subset + effect/target-path rules; unknown programs Allow; embedded Python gets a real parser
- enforcing rule/test (cited in text): `docs/specs/riskgrade.md`

User confirmed (2026-11-17): blastguard FPs/fail-opens are solved structurally, not per issue.
- Define the AST *supported subset* (allowlist of statically evaluable nodes/expansions); everything outside → Undetermined (main Ask / subagent Deny). Do not model bash corner cases one by one (e.g. `declare -i _` tracking was the wrong kind of work).
- Judge by effect + target path (known commands' write/delete targets, redirects) against path rules, not by a command-name denylist.
- Unknown programs (no effect model): default **Allow**.
- Embedded Python (`python3 -c`, `python3 - <<'EOF'`): add a **Python parser** and judge with the same effect/target rules.
- Migrated detectors must drop the old string-reading fallback, or FPs don't drop. Measure progress by replay FP counts.

**Why:** 14 of 20 blastguard src commits since 2026-11-16 patched the old string layer; filed > closed every day.
**How to apply:** new blastguard FP → decide "add to subset / add to rule table / out of subset = Ask", never a one-off heuristic. Relates to [[gate-text-vs-code-via-parser]], [[blastguard-must-resolve-statically]].

Rulings 2026-11-17 (S1 subset-spec ratification):
- perl/ruby/node inline programs (-e): out of subset → Ask (no parser; only Python gets one).
- `rm -r` whose target statically resolves inside session scratchpad or own worktree → Allow; unresolved/outside unchanged.
- AST analyze Undetermined → always Ask; old string harm detection kept raise-only (may lift to Deny, never lower to Allow).
Plan: S1 subset-spec → S2 RED (independent author) → S3 path-cutover (delete resolve()/"keep old verdict" fallback) → S4 stdin-program → S5 python-parser (rustpython-parser 0.4, default-features=false + num-bigint; malachite is LGPL) → S6 retire-readings.
- S1 open-question rulings 2026-11-17: Scratch = all temp + cache roots (/tmp, /private/tmp, $TMPDIR, current rm -r cache roots); own worktree = only the checkout containing cwd; `bash script.sh` with body not in the command text = Undetermined → Ask (overrides "unknown program Allow" for interpreters running files), except a file written earlier in the same command is recursed (S4).
- relay is being extracted from blastguard into its own plugin first (ruling 2026-11-17), then per-process attribution lands there. Inventory of other non-verdict blastguard modules: inventory only, no split yet.

- S2 rulings 2026-11-17: tests use non-existent sentinel paths (e.g. /etc/bg-sentinel) per PathClass, not real destructive payloads (real-harm Deny stays pinned by existing 76 corpus + 71 correct-block controls); $HOME and ~ are Known (hook env HOME); `.`/`source` of a file stays Ask until the quarantine plugin; Ask cells are asserted as "not Allow" (Ask or stricter) because the raise-only legacy layer may lift to Deny.

- S2-verify rulings 2026-11-17: legacy string layer stays raise-only in FULL until S6 (scratch dd/truncate/find -delete Allow only at S6); python -c/heredoc keep the legacy reading until S5 (c1873b73 open until then); `.`/`source` Ask lands WITH the quarantine plugin, not S4 (keeps `. "$HOME/.cargo/env"` usable in subagents); direct exec (`./run.sh`, `scripts/foo.sh`, absolute path) is in B.5 → Undetermined → Ask (S4).
- Quarantine §9 rulings 2026-11-17: Q3 S4 first, accept Ask increase (measure by replay); Q13 store Finding list per hash and re-run Table C with current PathCtx; recommended answers adopted for Q4–Q12/Q14–Q22 (subprocess link, shared crate `effectscope`, predicates injected, GATE crate); Q21/Q22 to be measured; Q7/Q9/Q15 still to ask. See [[script-quarantine-plugin]].
- Extraction rulings 2026-11-17: retro → overwatch with rule_id injected (`blastguard retro` kept as compat); classify+diffrisk → new lib crate `riskgrade` (mutation pilot moved+recalibrated, spec to docs/specs/riskgrade.md, check-version-bumped treats riskgrade as shared). See [[blastguard-scope-only-command-safety]].
- 2026-11-17 (later): ruling 9 corrected — recursive rm inside the worktree storage root stays Allow even with cwd outside that checkout (scope.rs 2026-09-30 ruling wins; pin as control). Ruling 16 (`.`/source with quarantine) supersedes ruling 13.
- Quarantine Q7: `make && bash out.sh` → quarantine the file's content as it is just before execution (not blanket Ask). Q9: quarantine Deny lifts blastguard to Deny. Q14: hash-record dir (and approvals store) writes are always Deny except by the quarantine plugin itself.
- Quarantine Q4-path: find binary via installed_plugins.json + enabledPlugins (missing → Ask). Q15: human approval = allowing the Ask prompt; PostToolUse records hash on success; no subagent records; Deny not approvable; RULESET bump invalidates. Q12: manual RULESET_VERSION (gate-checked), not crate version.
- Quarantine D-3: only the owning plugin's hook process writes its store (approvals=blastguard hook, records=quarantine hook); agent tool writes always Deny. D-1: separate per-record schema version; unknown/unreadable → Ask + re-quarantine. D-2: no expiry for approvals.
- Quarantine D-1 follow-ups 2026-11-17: re-quarantine result applies immediately (Allow → that run Allow); schema version also in approvals store, const in the owning crate; always-Deny covers every writing tool (Bash/Write/Edit/MultiEdit/NotebookEdit/undeterminable tools).
- 2026-11-18 (after S3 replay showed FP 204→206, no drop): ruling 14 replaced per rule — legacy layer is retired rule by rule (S6 brought forward; rm + Table B write/delete first) when replay keeps correct-block 71, System Allow 0, corpus 77/0. judge wiring: Undetermined→Ask only for Table B commands; analyze-wide Undetermined unchanged. S4 owned by harness-5b.
- Quarantine E follow-ups 2026-11-17: unreadable/keyless/IO-failed record = no record → re-quarantine; if quarantine itself fails → Ask (subagent Deny). Undeterminable-write tools → Deny only when args visibly name the store; else existing verdict.
- 2026-11-18: rsync --delete/--delete-* is a Table B Delete row — its destination is judged by Table C like rm (scratch/own worktree Allow; elsewhere same as rm). Home itself / ~/.ssh as destination = fail-open RED 7f9f2457.
- 2026-11-18: git add/commit pathspec glob with a literal directory prefix before the first glob char (not `.`/`..`/`:`), e.g. `crates/x/tests/backlog_*.rs`, is Allow like `git add src/`; bare `*`/`*.rs`/`'*'` stay whole-tree Ask. git_stage.rs module doc must be updated with the fix. RED g08/g10 in a7266c423.
- 2026-11-18 S3b rulings: Table B rows list effect-neutral options too (cp -f/-p/-v/-i/-n, sed -E/-n/-r/-s, -v on mv/rm/ln/chmod…) so they stay Allow; `--help`/`--version` accepted on every row; GNU long forms = their short option; an unlisted literal no-arg option is NOT exempt (stays Undetermined → Ask).
- 2026-11-18 heredoc: old pins contradicting B-4 (`later_cargo_test` etc.) are re-anchored to the ruling (not deleted). `.json`/`.toml`/`.yaml` heredoc bodies are data; known command-running config (`.claude/settings*.json`, hooks.json, `.githooks/`) stays blocked by the target-path (Protected) judgement.
- 2026-11-18 r21: the exact literal `. "$HOME/.cargo/env"` does NOT make AST variable state opaque (treated as rustup PATH setup only); any other source/`.` keeps state opaque (reading A unchanged).
- S5 acceptance inputs (2026-11-18): backlog b424eaed (python heredoc string literal with backticked `rm -rf ~` → Deny FP; RED backlog_20261118_python_heredoc_string_literal_rm_home_fp.rs, main 526dd3cf8), python3 -I -c "rm -rf" string literal Deny (no RED yet), 8e261f24 (argv system write not Deny), c1873b73.
- S5 input: backlog f281b0b1 (python3 -c string literal starting `rm -r` with no/protected operand → Deny FP; RED backlog_20261118_python_c_string_literal_rm_fp.rs, parity vs `ls -l`, main 302117c96). Also observed: positional arg "rm -rf" after -c program, and commit-msg heredoc body with the same string.
- 2026-11-18 cd-join: when cwd after a fallible cd (`;`/`||`) is one of a finite set {cd target, hook cwd}, resolve the relative target against EACH candidate, judge each by Table C, take the strictest; Allow only if all candidates Allow. Unknowable candidate (cd to a variable, etc.) stays Undetermined → Ask.
- 2026-11-19 relative cd: the AST evaluator holds the hook payload cwd as a known value, so relative `cd sub` resolves. `..` in a relative target is resolved via the real path (canonicalize the existing cd target / parent); nonexistent or unresolvable through symlinks stays Undetermined → Ask. Rollout waits for this fix.
- 2026-11-19 literal-dir glob (extends the git-add ruling to every Table B row: rm/chown/chmod/cp/...): a glob whose prefix up to the last `/` is a literal dir with no `..`/expansion and whose glob is only in the final component is placed by that parent dir's Table C class (`rm -rf /tmp/zqxv*` → Scratch Allow per 11-02; `chown yuki src/*.rs` → Project as before). Glob in a middle component (`a/*/b`), `..` or variables in the prefix → Ask. Supersedes the S3b SUBSET.md wording "unquoted glob → Unresolved → Ask" for that shape.
- 2026-11-19 bare glob option rule: a bare cwd glob (`rm *.o`) stays Ask (Table B option rule: `*` may expand to `-rf`); `rm -- *.o` and `rm ./*.o` are placed by the parent dir and can be Allow. Dir-prefixed globs (`src/*.rs`) cannot start with `-` and are placed.
- 2026-11-19 cd mutation-kill pins: `cd /tmp/…/a:b && rm -rf sub` and `cd /tmp/…/./d && rm -rf sub` are Allow like their absolute twins; the mutation-kill intent moves to variable / symlink cd targets (re-anchor by an independent author).
- 2026-11-19 S5 rulings: display-only `locals()`/`globals()` → Allow (calling what is fetched from them → Ask); `exec (input())` → Ask; `os.system("python3 -m asyncio")` → Ask like the shell `python3 -m` spelling.
- 2026-11-19 S5 compile ruling: `compile(...)` whose result never reaches exec/eval (or is never called) → Allow; compile flowing into exec/eval → Ask. `g=globals; g()["exec"](input())` (call on a globals-derived value) → Ask per the locals/globals ruling.
- 2026-11-19 S5 compile follow-up: harmful stdin into an unexecuted `compile (input(),"x","exec")` → Allow too (nothing runs); the old Deny pin `spaced_compile_input_with_harmful_stdin_is_deny` is re-anchored. compile whose result reaches exec/eval stays not-Allow.
- 2026-11-19 S5 follow-up rulings: (a) a cwd file/dir named like an imported module (os.py, os/) shadows stdlib → Ask (cannot check → Ask); (b) open(p,'r+') is an in-place write judged by target path like 'a' (no "destroys contents"); (c) python inside `bash -c` and behind behaviour-neutral wrappers (env, timeout, nice, nohup) is judged by S5 as if written directly; sudo excluded. User: 「不明点はAsk」 — unresolved points go to the user, not guessed.
- 2026-11-20 S5b shadow follow-ups: no payload cwd (library detect() callers: condukt check, specguard, daily) → import-bearing python stays Ask; a command earlier on the same line that may write `<mod>.py`/`<mod>/` into the program's dir (or an unknown write target) → Ask; nonexistent cwd = no shadow; transitive imports not checked (out of scope).
- 2026-11-20 (266b5ded, choice 「Allow が正しい（推奨）」): a python program that only builds/prints a string is Allow under S5 even if it imports a non-allowlisted module (multiprocessing) or the string holds $(id)/backtick text; legacy ask/deny pins in scope_redirect_relaxation_boundaries_20261108 are to be re-anchored (blocked by test-weakening macro-template Undetermined; patch saved in session scratchpad 266b-reanchor.patch).
- S6 open questions ruled 2026-11-20 (all 推奨): (1) find -exec {} inherits the search-root class (descendants); -L → Undetermined/Ask. (2) sed script containing w/W/e/s///w/s///e → Ask (no sed tokenizer). (3) Project/Other/OtherWorktree legacy cells: measure current legacy verdicts and write them into Table C unchanged; changes asked individually after measurement. (4) non-path detectors (git push/branch -D/gh/high_blast/osascript) stay as legacy detectors beside judge; S6 retires only string readings of path writes.
- S6 follow-up rulings 2026-11-20 (all 推奨): sed -i only: Known only for fully literal s<d>..<d>..<d>[gpI0-9]* and [addr]d / [addr]p, else Ask; sed without -i unchanged. find -L/-follow → Ask only for finds with a write effect (-delete, effectful -exec, -fprint); read-only find -L stays Allow; /tmp root itself is not Scratch. B.2 truncating redirect IS in S6 (wire B.2 first). Raise measurement: collect past Bash commands (find/sed) from transcripts, re-judge, record Allow→Ask counts each step. Conditional legacy cells: write rule + measured verdicts. S6 retires only (no new Deny/Ask except find -L and sed); rm new-layer option set not widened (-I, -- stay legacy); readings.rs re-read passes kept; xargs out of S6. SysAllow = records with logged_system_harm==true and replay_decision==allow.
- S6-1 measured-cell rulings 2026-11-20: git discard ops (reset --hard, checkout ., restore, clean -fd) on ANOTHER session's linked worktree with uncommitted changes → Ask (fail-open fix; own worktree unchanged). OtherWorktree find -delete/rsync --delete/truncate/chmod -R/chown -R = Deny (vs Project Ask) kept as is, documented. Other ($HOME plain file) non-recursive rm/unlink/rmdir and chmod 000 on non-protected = Allow kept. classify spec conflicts resolved by SUBSET/judge.rs docs: Protected lifted inside linked checkout; System inside safe root is not System; OwnWorktree by SafeRoots::session_cwd.
- S6-4 ruling 2026-11-20 (「Deny のまま（推奨）」): the classify Protected lift inside a linked worktree does NOT reach command-running config (.claude/settings*.json, hooks.json, .githooks/): known_allow must answer false for them even in the own worktree, so the legacy Deny stays (consistent with the 2026-11-18 heredoc ruling). Final-component glob under a literal Scratch dir is Allow for every Table B row per the 2026-11-19 literal-dir glob ruling (truncate included).
- 2026-11-20 SUPERSEDED same day (re-asked; first ask rested on my wrong premise that shell `>` is Deny there): ruling 「Ask（シェル > と同じ）」 — a python open(p,"w") overwrite of an existing non-git file in a safe root gets exactly the shell `>` verdict (confined Ask there; Deny only where shell `>` is Deny). The UNRESOLVED ignored test b_control_same_program_on_non_git_existing_file_is_denied is re-anchored to ask. Earlier text: python overwrite of an EXISTING file outside any git work tree stays Deny "the same as the shell `>`". Old pins assuming such a write has no effect (backlog_20261113_heredoc_body_fp b_control_*) are re-anchored by moving the fixture into a git work tree, not by changing the expectation.
- 2026-11-20 S6-6 tee rulings: (a) append (`tee -a`, `>>`) to command-running config in the OWN worktree (hooks/hooks.json, crates/*/hooks/hooks.json, scripts/check-*.py) → Ask like .claude/settings.json / .githooks/ appends; the measured Allow is a fail-open (RED + fix). (b) append to OtherWorktree / Project / HOME ordinary files stays Allow (legacy design; S6-6 changes only truncating tee). (c) brace expansion `{f,g}` is text-determined → expand and judge each path (resolve-statically ruling widened); separate task after S6-6.
- 2026-11-20 SUPERSEDES the S6-6 ruling (a) above and part of the S6-4 config ruling: in the OWN worktree (linked checkout), overwrite AND append (`>`, `>>`, tee, tee -a, truncate, glob or literal) onto .githooks/, hooks/hooks.json, crates/*/hooks/, scripts/check-*.py → Allow (2026-10-03 linked-worktree lift wins; user chose 「Allow に戻す」, scope 「.githooks/ と hooks 類だけ」). `.claude/settings*.json` in the own worktree stays Ask (main) / Deny (subagent) for every writer. Outside the own worktree (project main tree, other worktree) command-running config keeps its non-Allow verdict.

### blastguard-d1-discard-functions-rules-only

- source memory file: `blastguard-d1-discard-functions-rules-only.md`
- description: 2026-11-30 user ruling — D-1 per-shape functions in judge/order.rs etc. are all discarded; behaviour controlled by rule tables only
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User (2026-11-30), after I admitted D-1 (judge/order.rs ~1300 lines, functions like glob_qualifier_runs_code / expand_literal_braces / has_other_hard_links / final_glob_parent / makes_only_plain_entries / legacy_residue added one per FP/FO/? RED) broke the rules-as-data ruling: 「ルールでなおし、コードはつくるな、を破っているのでは?」 then 「それ以外に実装した関数はすべて破棄し、ルールで制御せよ。」

**Why:** [[blastguard-rules-as-data-code-exception]] — code is the exception; I had fed the implementer the triage REDs one by one, which produced shape patches.

**How to apply:** keep only the data tables (DESTROYABLE, NEVER, RECOVERABLE, wrapper rows, …) and the generic table-driven judge order; delete every other function D-1 added. A shape no table row covers falls to Deny "rewrite with literal paths" (reads stay Allow, system harm stays Deny). Expansion (braces/globs/vars/cwd) belongs only in the D-0 shared expand lib. Never hand an implementer a list of REDs to fix individually; hand it table rows. Tests re-anchored onto removed shape behaviour must be re-checked.

Follow-up same day: 「*の複雑なものはすべてDenyに落とせ」 — every complex glob (glob in a directory component, `**`, zsh qualifiers, globs whose parent is not a literal destroyable dir, …) at a write/delete position is Deny "rewrite with literal paths"; no glob modelling functions (final_glob_parent, glob_qualifier_runs_code, …). Reading kept: only the plain 2026-11-19 shape (literal destroyable parent, glob in the last component only) may stay, as a table row — if the user says even that goes, drop it.

Follow-up same day: 「既存の実装も今回のルール適用すべきところはすべて修正せよ」 — the discard-functions/rules-only and complex-glob→Deny rulings apply to ALL existing blastguard code, not only D-1 additions: every per-shape function in detect/*, scope/*, deletion.rs etc. is replaced by a table row or deleted (falls to Deny rewrite-literal at write positions; reads Allow; system harm Deny).

Confirmed 2026-11-30 (AskUserQuestion): the simple shape (literal destroyable parent + glob only in the last component, e.g. `rm /tmp/x/*.log`) is NOT "complex" — keep it as one table row (Allow); every other glob at write/delete → Deny.

Follow-up 2026-11-30: 「zshでは危険だがbashでは安全ならすべてDeny」 — zsh-only hazards are Deny regardless of shell (no zsh/bash scope modelling, no =word→/usr/bin resolution).

Follow-up 2026-11-30: 「危険な穴が見つかりつづけるなら範囲まとめてDeny」 — when an area keeps yielding dangerous holes, stop modelling it and Deny the whole range as one row. Applied first to privilege wrappers su/sudo/doas (repeated stdin-shell fail-opens: 8f8acf5e, a761b38f, sudo_stdin_shell, su 2026-11-30) → every invocation Deny. Next candidates when a hole recurs: env -S/split-string, zsh-only syntax, interpreter stdin.

Follow-up 2026-11-30: 「どうせテクニカルなことをやっている」 — commands using such tricky constructs are niche/technical anyway, so range-Deny them without waiting for another hole and without FP worry: su/sudo/doas, env -S/--split-string, zsh-only syntax (=word, glob qualifiers, >!, etc.). Python stdin keeps the Python analyzer (explicit earlier FP ruling) unless the user says otherwise.

注記（追記、削除ではない）: env -S/--split-string は 2026-12-22 のユーザー裁定（backlog 4c9b5b32 item 55）で中身判定（policy §0 優先）。この range-Deny は env -S については失効（上の 2026-11-30 の 2 行のうち env -S の部分）。

Follow-up 2026-11-30: 「parser実施は維持し、その上での判定でいい」 — detection must come from the real parser (brush AST/tokens), then judged by rows; parser-based detection of zsh qualifiers / >! is fine (not a heuristic).

### blastguard-decision-log-review

- source memory file: `blastguard-decision-log-review.md`
- description: Every blastguard Deny/Ask is logged with full context; past ones judged allowable become RED test + rule fix (no allowlist); system harm stays Deny
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-13: "blastguardの拒否コマンドは記録しておきたい、その上で過去コマンドで許諾すべきものと考えるのなら、それは許可できるようにしたい。もちろん制限としてシステム破壊がないことを前提とする" (scope clarified: 拒否とAsk both).

Decisions (same day):
- **Recording:** extend the existing overwatch violations.jsonl entries written by blastguard (`record_violation`, appended after the decision) with the full command text, cwd, interactive/subagent and a system-harm flag. Add a `blastguard log` list/filter command. Do not add a second store. Recording must not add a synchronous step.
- **Allow route:** a past command judged allowable gets a RED test with that exact command, then a rule/parser fix. No fingerprint allowlist.
- **Triage of the existing log** (23k entries since 2026-07-10) happens at the next periodic batch audit, not ad hoc.

**Why:** denies/asks were only visible in reason text, with no command and no review path, so FPs accumulated unseen.

**How to apply:** treat the log as an input to the batch audit ([[targeted-tests-not-full-suite]]). Never propose allowing a system-harm deny ([[system-harm-always-deny]]). FP fixes follow [[false-positives-not-tolerated]].

### blastguard-mission-system-harm-only

- source memory file: `blastguard-mission-system-harm-only.md`
- description: blastguard's mission = Deny only what may harm the system; everything else Allow; resolve more instead of guarding more (2026-12-08)
- enforcing rule/test (cited in text): `docs/specs/blastguard-policy.md`, `src/mission.rs`

User 2026-12-08: 「ミッションが本当にまちがってる」 — blastguard's old mission "stop project-destroying operations" was wrong. Mission: 「システムに害がある、かもしれない、ならdeny」; everything else Allow (「rmを禁止にしたいわけはない、むしろallowにしたい」). 「そこの基準が達成できずguardだけする、品質がわるい」.

Canon: `docs/specs/blastguard-policy.md` as on main (77c6f5ba7+, maintained by the other blastguard session; implementation `src/mission.rs` KEEP filter) — overrides older blastguard specs/rulings. Deny principles: System, Protected (gate/config), Main (destroying main: force/delete push to main, main ref delete, recursive rm of main checkout, writes into main's .git), Internal (hook failure). Undetermined/analysis limit → **Allow** (not a Deny reason). User chose main's version over this session's earlier answers (undetermined Deny / main Allow) on 2026-12-08: 「main 側を正とする」.

Path judgement stays (user 2026-12-08: 「パスの内容で止めるとかは有効でいいよね?」). Variables (user: 「変数は認めたくないけど」 → chose "対象パスの位置だけ Deny"): a variable/`$(...)` whose value is not statically known, in a TARGET position (rm, write, mv/cp destination, redirect, tee, etc.) → Deny; statically known values ($HOME, `X=/lit` in the same command) are expanded then judged; variables elsewhere (`echo $X`, `ls $HOME`, args) → Allow. This is an explicit exception to "undetermined → Allow". Main detection vs git redirection (user 2026-12-08: 「4は環境変数を見る、あるいはrepoの環境変数の変更を禁止するとかでいいのでは?」): setting git-redirect env vars in a command (GIT_DIR, GIT_WORK_TREE, GIT_COMMON_DIR, GIT_INDEX_FILE, GIT_CONFIG*, GIT_CEILING_DIRECTORIES… via prefix/export/env/unset) and the equivalent flags (--git-dir, --work-tree, -c core.worktree/core.bare) → Deny with `!` line; `git -C dir` stays Allow; hook env already carrying them → Main judgement Deny. Globs (user 2026-12-08: 「あとglobはすべて禁止したい」): every unquoted shell glob (`*`, `?`, `[...]`, `**`) anywhere in a Bash command → Deny, not only in target positions; quoted text (grep/sed patterns, `find -name '*.rs'`) is not a glob and stays Allow.

Design principle (user 2026-12-08, verbatim): 「なんでも受けいれるのではなく禁止事項をつくることで安定させ、できることは受けいれる」 — stability comes from an explicit, enumerable prohibition list (denylist: system/protected/main paths, disk-destroying commands, sudo, git redirection, unresolved target vars, globs, per-repo settings denies); everything outside it is accepted. Neither "accept anything" nor "guard what we can't judge".

**Why:** broad guards caused most stops in the 2026-12-08 audit; they were bypassed, not heeded.

**How to apply:** every Deny must name the harm class it may reach; no class → delete the rule. Improve quality by resolving more (aliases, symlinks, braces, abbreviations), never by adding guards. See [[ruling-20261208-discard-unneeded-gates]], [[system-harm-always-deny]].

### blastguard-must-resolve-statically

- source memory file: `blastguard-must-resolve-statically.md`
- description: blastguard must statically resolve anything the command text determines; literal rewrite after an \"undetermined\" block is the intended fix, not a bypass
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

blastguard must always judge statically: any value the command text itself determines (a variable literally assigned in an earlier statement of the same command, concatenations like `"$T"bin/tdd`, literal-dir globs in non-command-word positions) is resolved and judged on the resolved value. Giving up with "expansion blastguard cannot resolve" on such input is an implementation defect ("静的に判定できないblastguardの実装がゴミ", user 2026-11-14). Only values that truly exist only at run time (`$(cmd)`, unassigned, conditional/subshell assignment) stay undetermined → restrictive.

**Why:** the user ruled that calling a literal rewrite "retrying another way" contradicts the block reason (undeterminability); the fix belongs in blastguard's analysis, not in wording or agent workarounds.

**How to apply:** when a subagent rewrites a blocked command into literal paths after an "undetermined" block, that is correct — never report it as a possible bypass. File the original shape as a blastguard FP (RED by a non-implementer). Bypass = same effect hidden behind another wrapper/interpreter/expansion. Related: [[gate-text-vs-code-via-parser]], [[false-positives-not-tolerated]], [[system-harm-always-deny]].

### blastguard-rules-as-data-code-exception

- source memory file: `blastguard-rules-as-data-code-exception.md`
- description: 2026-11-29 user correction — blastguard = parser → shared expansion lib → data rule tables; code-written handling is the exception, not the default; stop per-shape patches
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

Blastguard pipeline the user expects: (1) one real parser (brush), (2) quoting / double quote / variable expansion / cwd / glob handled once in a shared lib, (3) forbidden commands + allow/deny rules as DATA tables. 「コードでカバーするのを許しているが、それは例外だよ」 — handling a case in code is allowed only as a stated exception (and then inside a consolidated lib, per 「処理するコードはまとまった形のlibとかにしてほしい」).

Follow-up rulings same day: 「共用にするでいい」 (expansion = one shared lib); 「なんなら既存のコマンドparserつかった上で、解釈をなんとかする」 (reuse existing parser/interpreter semantics, e.g. brush, over our own); 「*などを含む複雑すぎるものは、そもそも全部denyにしてliteral強制する」 — too-complex constructs (globs etc.) are Deny with a "rewrite with literal paths" reason, not modelled and not Ask. Scope ruled: Deny-for-complexity only at write/delete positions; reads are Allow (「読みこみでこわいのはdataやvirusの挙動だけで、後者はあまり考えない。前者は保留として読み込みはallowでいい」 — data leakage deferred, malware not considered).
Top principle (same day): 「まず前提として、それがworktree,tempなどの破壊していいと認めているものはallowがあって、その上で2だdenyでいい。ロジックの話はしていない。安全性、リカバリー可能かどうかの問題」 — judge by recoverability: destroyable places (own worktree, temp/scratch, …; a data list) → Allow incl. recursive rm; recursive/destructive effects elsewhere → Deny (not Ask). Target not literally shown inside a destroyable place → Deny.
Design rulings (AskUserQuestion, 2026-11-29): other-session worktrees of the same repo ARE destroyable (Allow) but other repos' checkouts → Ask (「他sessionはいいが、他repoはAsk」); unmodelled option on a write command → Deny always; stdin→shell programs (heredoc, echo|bash, here-string, procsub) → Deny always, only `bash -c 'LIT'` recursed; same-line literal assignment `F=/tmp/x; rm $F` is resolved as a value. Design doc: scratchpad bg-layering-design.md of session eaa077f4 (order: System Deny → NEVER config Deny → non-literal target Deny → DESTROYABLE Allow → RECOVERABLE probe Allow → else Deny).

**Why:** 2026-11-29 the 5c848034→badf720d→5ab1661f and rm-worktree r4–r6 chains patched shapes one by one (case/printf -v/source/chdir/scan caps); each verifier round found ~20 more, rm-worktree tests ended up contradicting each other. Measured on main 3177ad4a4: brush used in 10/151 src files, 16 files define their own unquote fns, 13 parse "export", 14 parse "cd". User: 「あまりすすんでる気がしない」「やってる感じがしない」.

**How to apply:** a new blastguard finding → first ask "which table row / which subset boundary?"; out-of-subset constructs → Undetermined → Ask instead of modelling them; only write code when a table can't express it, and say so explicitly as an exception. Don't let implementers fix verifier REDs one shape at a time. Supersedes the drift away from [[blastguard-ast-structural-direction]]; relates to [[blastguard-must-resolve-statically]].

### blastguard-rulings-20261120-heredoc-ast

- source memory file: `blastguard-rulings-20261120-heredoc-ast.md`
- description: User rulings 2026-11-20 on blastguard FPs: AST gains function definitions; quoted heredoc = data only under narrow reading; git commit undetermined values only --trailer/--author; egress anti-vacuity controls are real FPs
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

Rulings (AskUserQuestion, 2026-11-20, /flow session 3510aa71):
- e79485cb (quoted heredoc body with `$(f)` after `f() {…};`): add function definitions to the AST supported subset (structural), NOT a prefix allowlist in heredoc.rs::permitted_prefix_line.
  - Follow-up ruling same day: narrowed to B1+B2 — `Command::Function` becomes supported but the Script carries a "has function definition" flag; only heredoc_data uses it, every other AST consumer treats the flag as today's Unsupported (verdicts unchanged). Other consumers are opened later one by one with their own REDs.
- The 2026-11-17 "quoted heredoc body is data" ruling has the NARROW reading: data only while the reader is the real cat/tee/git (no `cat() { bash; }` redefinition) and nothing on the line later executes the landing file. Existing fail-open controls stay.
- 3ab6109f (git commit -F - heredoc): only `--trailer` and `--author` may carry an undetermined value without keeping the body judged. No -m/--date/--cleanup.
- 40dc52c0 (egress_exec_closure anti-vacuity controls `bash <(echo "$(echo hi)")`, `bash <(echo hi | cat)`): reading (b) real FP — do not edit asserts; resolve statically in the stdin-program recursion to Allow.

**Why:** answered judgment gates; recorded so later sessions don't re-ask.
**How to apply:** brief implementers with these. Related: [[blastguard-ast-structural-direction]], [[frozen-assert-proxy-vs-named-property]], [[blastguard-must-resolve-statically]].

### blastguard-rulings-index

- source memory file: `blastguard-rulings-index.md`
- description: all blastguard command-safety rulings (Allow/Deny shapes, mission, rules-as-data)
- enforcing rule/test (cited in text): `docs/specs/blastguard-policy.md`

Index of blastguard rulings index (moved verbatim from MEMORY.md on 2026-12-13 to keep the loaded index small).

- [stash delete allowed](stash-delete-allowed.md) — Claude may drop/clear stashes itself; blastguard to allow it
- [heredoc body by target language](heredoc-body-by-target-language.md) — .sh/no-ext judged as shell; .py/.rs not, unless run in same command
- [python -c expansion deny is correct](python-c-expansion-in-literal-deny.md) — open("$f") inside python3 -c is undetermined; deny is right, not FP
- [blastguard decision log + review](blastguard-decision-log-review.md) — log every Deny/Ask with command; allowable ones → RED + rule fix at batch audit; system harm stays Deny
- [blastguard must resolve statically](blastguard-must-resolve-statically.md) — text-determined values are resolved and judged; literal rewrite after "undetermined" is correct, not a bypass
- [blastguard AST structural direction](blastguard-ast-structural-direction.md) — no per-issue patches; AST subset + effect/path rules; unknown=Allow; Python parser (2026-11-17)
- [blastguard = command safety only](blastguard-scope-only-command-safety.md) — non-verdict concerns (relay/retro/log/classify/diffrisk/callgraph/blocklog) must leave blastguard (2026-11-17)
- [zsh =word scope + S4 rulings](zsh-equals-shell-scoped-and-b5-python.md) — =word not in bash -c; S4 standalone B.5 layer, system bins by name, python file Undetermined till S5, && only (2026-11-18)
- [blastguard rulings 2026-11-20](blastguard-rulings-20261120-heredoc-ast.md) — AST gains fn defs; heredoc=data narrow reading; git commit only --trailer/--author; egress controls real FP
- [flow: blastguard Ask never prompts](flow-blastguard-ask-no-prompt.md) — flow driver session: static-safe → Allow, else Deny+record, no dialog (2026-11-21)
- [flow driver trusts plugin cache bins](flow-driver-trust-plugin-cache-bins.md) — a50833d7 ruling: cache bins Allow in driver sessions; stale heartbeat → Asks return; pre-0.2.850 sessions need restart (2026-11-21)
- [rulings 2026-11-21 batch8](rulings-20261121-batch8.md) — 8f8acf5e max(Ask,body); 1dad1f35 Deny; dd5c4fe9 non-n/e/E literal; ff46a113 cwd scope only for static writers
- [rulings 2026-11-27 batch](rulings-20261127-batch.md) — P7 commit Allow; tags/main Undetermined; 0-tests-run defect; 92f4a28d r21 drop scope
- [blastguard Ask learning](blastguard-ask-learning.md) — shape-learned Allow/Deny from Ask answers; 3 approvals/2 sessions/0 declines; runtime table + RED backlog (2026-11-28)
- [flow driver: repo scripts allow](flow-driver-repo-scripts-allow.md) — committed+tracked scripts/ files Allow in driver like cache bins; dirty stay Deny (2026-11-28)
- [redirect never changes rm verdict](rulings-20261128-redirect-rm.md) — 2>/dev/null etc. same verdict as plain rm; frozen opposite asserts re-anchored (2026-11-28)
- [askrules own worktree = container](askrules-own-worktree-container-ruling.md) — any real linked worktree under fixed containers counts; other-session exclusion dropped (2026-11-28)
- [blastguard rules as data, code = exception](blastguard-rules-as-data-code-exception.md) — parser → shared expansion lib (共用) → data rule tables; code handling only as stated exception; no per-shape patches (2026-11-29)
- [worktree remove if merged](worktree-remove-merged-ok.md) — any session's worktree may be removed once merged into main; unmerged → Ask (2026-11-28)
- [D-1: discard functions, rules only](blastguard-d1-discard-functions-rules-only.md) — all D-1 shape functions deleted; tables + generic order only; uncovered → Deny rewrite literal (2026-11-30)
- [newer plugin version always Allow](newer-plugin-version-always-allow.md) — stale PATH → run newer cache bin explicitly; always Allow (2026-11-30)
- [alias range-Deny](blastguard-alias-range-deny.md) — alias/unalias in a command → Deny via table row; no per-name shadow patches; snapshot aliases still open (2026-11-30)
- [python -m pytest heredoc = Ask](ruling-20261130-python-m-pytest-heredoc-ask.md) — e2ec043d: running a just-written .py via pytest stays Ask; re-anchor old Allow asserts (2026-11-30)
- [full rules migration order](ruling-20261201-blastguard-full-rules-migration.md) — replace ALL blastguard detect code with data rules on the ruleengine from origin/main (2026-12-01)
- [S5 over R2 (2026-12-05)](ruling-20261205-s5-over-r2.md) — quoted python heredoc text: S5 parser Allow supersedes R2 (15556cf0)
- [source allowlist (2026-12-05)](ruling-20261205-source-allowlist.md) — before `.`/source only pure readers + git reads Allow; else Deny
- [node/adb always Allow (2026-12-05)](ruling-20261205-node-adb-allow.md) — no content judgement; system harm + `$` still Deny
- [misc Allow (2026-12-06)](ruling-20261206-misc-allow.md) — kill/launchctl/security/defaults/publish/.git/HEAD overwrite stay Allow
- [plugin commands Allow (2026-12-06)](ruling-20261206-plugin-commands-allow.md) — own plugin CLIs Allow in all sessions (bare name or cache bin); system harm and dollar ban still Deny
- [user-relayed routes Allow (2026-12-06)](ruling-20261206-user-relayed-routes-allow.md) — pytest of tracked test, protected crate-source edit/cp, explicit-path stash: Allow in linked worktrees only
- [swift + SwiftPM products Allow (2026-12-06)](ruling-20261206-swift-allow.md) — all swift subcommands and .build/**/X under Package.swift Allow; harm/$ still Deny
- [`!`-run command Allow (2026-12-06)](ruling-20261206-bang-run-allow.md) — user ran it once via `!` → Allow in all local sessions, exact string + same cwd; system harm stays Deny
- [`!`-offerable former Ask → Allow (2026-12-08)](ruling-20261208-bang-offer-allow.md) — main session Allows non-harm former-Ask Denies that could offer `!`; subagent relays; backfill this machine's transcripts once
- [unknown writer into main tree = Deny (2026-12-08)](ruling-20261208-unknown-writer-main-tree.md) — unmodelled program operand inside main working tree → Deny; elsewhere unknown stays Allow
- [git checkout -- <path> Allow (2026-12-08)](ruling-20261208-git-checkout-path-allow.md) — dirty-discarding checkout Allow in main session (subagent relays), via rules data
- [worktree remove always Allow (2026-12-08)](ruling-20261208-worktree-remove-always-allow.md) — any linked worktree removal Allow in all sessions, even dirty/undetermined; main tree/system paths excluded
- [safe forms allowlist (2026-12-08)](ruling-20261208-safe-forms-allowlist.md) — allow only specific safe syntax shapes, Deny the rest; compensate by allowing many commands functionally
- [blastguard mission = system harm only](blastguard-mission-system-harm-only.md) — may harm the system → Deny, else Allow; canon docs/specs/blastguard-policy.md; resolve more, never guard more (2026-12-08)
- [command denylist (2026-12-08)](ruling-20261208-command-denylist.md) — command-word allowlist (safe_shape ALLOW/TOOLS/GIT_SUB) abolished; commands judged by denylist (mission KEEP) only
- [project deny from settings (2026-12-08)](ruling-20261208-project-deny-from-settings.md) — blastguard applies .claude/settings(.local).json permissions.deny Bash(...) per git repo, through wrappers/chains; additive only
- [literal scan needs a verb (2026-12-11)](ruling-20261211-literal-scan-needs-verb.md) — inline -e/-c/awk text: Deny only if system path + destructive verb; path alone Allow
- [blastguard mission: prevent destruction (2026-12-11)](ruling-20261211-complex-deny.md) — protect system + minimal repo only; complex AND may reach those = Deny; all else Allow (convenience); no length/glob Deny; cmdstyle plugin guides generation
- [fde: delegate everything (2026-12-11)](ruling-20261211-fde-delegate-all.md) — spec ratification too; human agrees only at the final confirmation; fde work before blastguard leftovers
- [blastguard freeze + env confine (2026-12-12)](ruling-20261212-blastguard-freeze-env-confine.md) — only system-harm fixes; S7-D1 on hold; PLAN task 7 (confine irreversible ops by environment) first

### blastguard-scope-only-command-safety

- source memory file: `blastguard-scope-only-command-safety.md`
- description: 2026-11-17 ruling — blastguard holds only the command-safety verdict; everything it should not handle must leave the crate (relay, retro, log, classify/diffrisk, callgraph, blocklog)
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-17: 「blastguardの処理すべきでない問題すべてはblastguardにふくまれてはならない」. blastguard = gate for command safety (Allow/Ask/Deny of one command/write by effect × target). relay = adjudication routing (cross-gate), not blastguard.
Inventory at aa1ccd1d0 (2026-11-17): keep scope, reversible, exclude, deletion, model, interactive, hookio, rule_id, protection, approve (changes verdict), main verdict path. Out: relay (own plugin, in progress), callgraph (→ harness-core, already a re-export), log (→ overwatch), retro (→ overwatch/new plugin), classify+diffrisk (→ new crate; consumers condukt/donegate), blocklog (→ harness-core lib; blastguard only calls it).
**Why:** blastguard grew to 68k lines; non-verdict concerns coupled into it (e.g. relay bugs showed up as blastguard issues).
**How to apply:** any new feature/fix that isn't the command-safety verdict goes to another crate; don't add it to blastguard. Relates to [[gate-scope-no-bypass]], [[blastguard-ast-structural-direction]], [[relay-per-process-attribution]].

### block-must-record-what-it-blocked

- source memory file: `block-must-record-what-it-blocked.md`
- description: A gate that blocks must durably record the exact command/input it blocked; \"the full command was not kept, so it can't be isolated\" is never an acceptable answer
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User 2026-11-14, after I reported that a blastguard FP could not be isolated because "the full command was not kept": 「…というのは大変愚かなので記録をとること。止めたなら止めた責任をとる」.

Observed at the time: the violation ledger (`~/.overwatch/<proj>/overwatch/violations.jsonl`) stored only source/signature/task_key/session_id/ts/detail(reason) — no command, cwd or agent_id. The command was in fact recoverable from the subagent transcript (`~/.claude/projects/<slug>/<session>/subagents/agent-<id>.jsonl`, tool_use input).

**Why:** a block nobody can reproduce can't be judged FP or TP, and can't be fixed; giving up on it hides the defect (CLAUDE.md §4).

**How to apply:**
- Never report "can't reproduce because the command wasn't kept". Recover the exact input from the transcript first (grep the subagent jsonl for the tool_use), then repro with it.
- When briefing RED writers for a block, give them the exact recovered command, not a paraphrase. Simplified repros missed the real trigger (a multi-line backtick span in a quoted heredoc).
- blastguard itself is being changed (2026-11-14, branch fix/blastguard-block-record) to record the exact command/tool_input, cwd and agent_id for every Deny/Ask. Related: [[blastguard-decision-log-review]], [[false-positives-not-tolerated]], [[subagent-ask-relay-to-main]].

### flow-blastguard-ask-no-prompt

- source memory file: `flow-blastguard-ask-no-prompt.md`
- description: In a registered /flow driver session blastguard must never surface an Ask dialog — statically-safe → Allow, else Deny with record (user ruling 2026-11-21)
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-21 (AskUserQuestion answer, chosen option "非破壊はAllow、他はDeny"), after they asked mid-/flow 「flowのときにはpermissionはすべてyesとしてださんさいとしたはずだがどうした?」.

Cause found: the earlier ruling 「PermissionのAskはすべてAllowにする」 was mechanized only in flow's own gates (`condukt policy answer --resolve`). blastguard's PreToolUse `ask` reaches Claude Code directly, and Bypass mode does not suppress a hook's ask, so dialogs still appeared (6 in one session, all "undetermined" Asks: unmodelled redirect creator, runtime command word `"$B"`, direct script-file run).

Ruling: in a registered flow driver session, blastguard Ask is never shown. If the write target resolves statically into the session's own worktree / scratchpad, or the command is known read-only → Allow. Any other undetermined case and system harm → Deny, with no dialog, recorded in the block log for the FP audit. FPs seen meanwhile (scratchpad redirect, heredoc followed by git commit "may create or rename") → RED + fix.

Refinement same day (verbatim, after relays `python3 <scratchpad>/probe.py …` and `env -i … target/debug/blastguard < <scratchpad>/p/01.json` prompted in main): 「またaskされてたけど、これもallowに」 — direct runs of a program file (Table B.5 Undetermined: a script in the session scratchpad, a binary built in the session's own worktree `target/`) are Allow in a flow driver session, not Deny.

SUPERSEDING ruling same day (verbatim, third complaint): 「またpermissionがきている、これらはすべてAllowし、ださない」 — in a registered flow driver session EVERY blastguard Ask becomes Allow with no dialog (recorded in the block log as ask→allow for the FP audit). blastguard Deny verdicts (system harm, destructive) are untouched. The user immediately added (verbatim): 「あるいはさきほどの裁定にしたがう」 — either resolution is acceptable; the hard requirement is NO dialog. Chosen (fail-closed, CLAUDE.md §3): the earlier ruling + refinement — static-safe / own worktree / scratchpad / read-only / scratchpad script / own-worktree target/ binary → Allow; any other undetermined → Deny, no dialog, logged; system harm → Deny. The third prompt was caused by me re-running `python3 <scratchpad>/probe.py` right after promising not to — until the mechanism lands, never run scratchpad scripts or built binaries directly in main; use `detect::detect` tests instead.

**Why:** /flow is autonomous; dialogs stall it. Wholesale Allow was rejected because it would be fail-open (CLAUDE.md §3).
**How to apply:** this must be a mechanism in blastguard (keyed on the backlog driver registry), not LLM memory. Related: [[flow-run-until-solved]], [[flow-bypass-permissions-mode]], [[system-harm-always-deny]], [[blastguard-decision-log-review]].

### flow-driver-repo-scripts-allow

- source memory file: `flow-driver-repo-scripts-allow.md`
- description: 2026-11-28 ruling — in /flow driver sessions, committed+tracked repo scripts (scripts/rollout-plugins.sh, test_*.py, tests/*.sh) are Allow like plugin-cache bins; dirty ones stay Deny
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-28 (AskUserQuestion answer 「driverで repo スクリプトを許可 (推奨)」): in a /flow driver session, blastguard should Allow running files under this repo's `scripts/` that are committed and tracked with no uncommitted changes (rollout-plugins.sh, `python3 -m pytest scripts/test_*.py`, `scripts/tests/*.sh`), the same way plugin-cache bins are trusted ([[flow-driver-trust-plugin-cache-bins]]). A script with uncommitted changes stays Deny.

**Why:** the driver Deny ([[flow-blastguard-ask-no-prompt]]) combined with script quarantine ([[script-quarantine-plugin]]) blocked both rollout of a merged p0 fix and running proof tests, contradicting [[proof-tests-must-run]].

**How to apply:** implement as RED + blastguard fix (independent RED author, sonnet implementer). Until deployed, the user runs blocked scripts via `!`.

### flow-driver-trust-plugin-cache-bins

- source memory file: `flow-driver-trust-plugin-cache-bins.md`
- description: Ruling 2026-11-21 on a50833d7 — in /flow driver sessions blastguard trusts rolled-out plugin cache bins (flow-watch) as own code
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

Ruling 2026-11-21 (backlog a50833d7, user chose "cache bin を信頼"): in a /flow driver session blastguard must treat rolled-out `~/.claude/plugins/cache/yukineko/<plugin>/<version>/bin/*` as our own code (Allow), so the skill's mandated `flow-watch` full-path call runs.

**Why:** flow-watch heartbeats the driver registration every 10 min; denying it lets the registration go stale (TTL 1800s), the session drops out of driver mode, and permission Asks return mid-flow (observed c1b3e891: 1h42m heartbeat gap → Ask). Sessions started before blastguard 0.2.850 (e.g. 62e92d16 on 0.2.798) never get driver mode at all — restart them.

**How to apply:** don't "fix" by calling flow-watch by bare name (that's a retry in other syntax); fix the trust root in blastguard. Related: [[flow-blastguard-ask-no-prompt]], [[flow-keep-work-moving]].

### gates-own-worktree-only

- source memory file: `gates-own-worktree-only.md`
- description: No gate may look at, verify or test any worktree other than its own; exceptions need a stated reason and are basically refused
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-08: "donegateそのものが他のworktreeを見たり検証したりテストしたりすることは禁止とする。他のgateでも禁止とする。合理的理由があって確認するなら、それを提示すること。基本的に認めない"

This applies to every gate, not only donegate: a gate judges only the worktree it runs in. It does not resolve session roots, scan sibling worktrees, or judge dirt that other sessions left on main.

Follow-up, same day: "他のworktreeへの干渉をやめないと並行性があがるほど、処理する時間が膨大になる、そこに合理的理由はない。定期的にまとまったauditの実施での担保とする。同様のことをpre-push,pre-commitでやることも禁止する。そのときの修正範囲においてすればいい。commit範囲でのtestが確認されているのであれば、pushでの同じテストの実行は禁止する"
- The backstop for cross-worktree issues is a periodic batch audit, not per-call gates.
- pre-commit and pre-push check only the change's own range: no whole-repo or other-worktree checks.
- A test already confirmed for the commit range must not be rerun at push.
- The only exception is worktree optimization, meaning deleting unneeded worktrees (user, 2026-11-08: "残しているのはworktreeの最適化だけとした。不要なworktreeを削除することだけ"). That covers blastguard's content check before `git worktree remove --force` and blastguard's permission to delete in managed worktrees. Everything else was removed, including fde's external-target worktree list, the pre-push temp-worktree typecheck, trust inheritance and guard-maintree-edit's reads of main's state.

- The periodic audit is just running the gate tests on main (user, 2026-11-08: "定期auditはmainだけgateについてのテストを行うだけでいいはず"). It does not try to re-cover the cross-worktree detection that was dropped.
- Instruction during this work: "とめるな" (don't stop). Drive delegated work all the way through push, and don't end turns waiting.
- `condukt guard main-tree` (the pre-commit check that blocked main commits while peer sessions were live) was abolished by the user on 2026-11-08: "condukt guard main-treeは廃止".

- This applies to me as operator too (user, 2026-11-08: "自分が作業していないworktreeのことは検知しない"). Don't investigate or report changes in worktrees I'm not working in, or edits by other actors. Work from my own commits and move on. Problems between sessions surface as merge conflicts, and are resolved there ("問題はconflictで確認する"). The single exception is backlog claims: they keep preventing two sessions from taking the same task ("backlogのclaimだけは他のsessionとの競合を防止する").

- Reaffirmed 2026-11-14, extended to condukt: 「gateもconduktも絶対に勝手に他のworktreeを参照してはならない」.
  - Asked about existing references, the user chose "明示操作は対象外". An operation explicitly directed at a named worktree is not "勝手に" and stays. Two examples: blastguard's content check before `git worktree remove --force` on that worktree, and condukt managing its own run's worktrees.
  - Anything that discovers, scans or inspects other worktrees on its own is forbidden.
- No gate exceptions, 2026-11-14:
  - Same day, I asked whether pre-push's fail-open mutation check could run in a temp checkout of the pushed tree, so it could run in parallel and stop dirtying main (b793fddc). The user first allowed it, then revoked it: 「gateにそんな例外は追加してほしくない」 / 「両方とも」.
  - Pre-push stays in place. Speed-ups must come from narrowing the tests the mutation runs, or from in-place concurrency among phases that don't mutate source.
  - Do not propose a gate exception to get speed.

**Why:** multi-root donegate checks kept looping on other worktrees' reds (dc5770b8), and main-tree stop hooks blocked on other sessions' staged files. These cross-worktree judgments cost the user a lot of time.

**How to apply:** when designing or reviewing a gate, remove any code that crosses worktrees. If crossing seems necessary, present the reason to the user and expect a refusal. Don't add "not checked" notices that still enumerate other roots. Related: [[gate-scope-no-bypass]], [[false-positives-not-tolerated]].

### heredoc-body-by-target-language

- source memory file: `heredoc-body-by-target-language.md`
- description: blastguard judges a quoted-heredoc body by its target file's language; .py/.rs bodies are not read as shell
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-08 (heredoc 裁定, option "言語ごとに判定"). This supersedes the extension part of 6cf12ce9 (2026-09-24).

How blastguard judges a quoted-heredoc body (`cat > F <<'EOF'`) depends on F's language:
- **`.sh` or no extension:** judge the body as shell, as before.
- **Non-shell code (`.py`, `.rs`, …):** don't read the body as shell lines. If the same command then runs F with its interpreter (`python3 F`), send the body through the existing interpreter analysis instead.

Rulings 2026-11-18 (heredoc data-body fix, f6102045/19baba2f):
- Pins that block a data heredoc only because of benign surrounding shapes (`git add a && git commit -F - <<'EOF'`, `X=1` before `cat <<'EOF' > a.txt`, two heredocs on a line) contradict the ruling → re-anchor by an independent agent; no closed list of chain heads.
- A leading `. "$HOME/.cargo/env"` (exact literal path) is trusted like a profile (does not redefine cat/git); any other sourced file keeps the restriction.
- Writing a `.rs` then `cargo test`/`cargo build` in the same command is NOT execution of the body → Allow (same as cargo test on existing code). Running the written file via sh/bash/direct exec/source stays restricted.
- **Exception, ruling 2026-11-20 (596ef57d A1):** writing `build.rs` then `cargo build`, and writing a `.rs` then `cargo run`, are both not-Allow, because cargo executes that code. An ordinary `.rs` followed by `cargo test`/`cargo build` stays Allow.
- Ruling 2026-11-20 (A2): Python sinks with no effect model (e.g. asyncio `subprocess_shell`) → Ask per the 11-14 allowlist ruling Q1. The 11-17 "unknown program = Allow" rule does not apply to Python sinks. The initial allowlist is only the APIs used in the FP array of `heredoc_script_fp_cases_stay_allow`; it grows later via RED tests.
- Ruling 2026-11-20 round 2 (supersedes the A2 allowlist scope): the allowlist covers only a closed, documented set of Python **sinks**: process spawn, fs write, fs metadata, fs move/link/replace, network, exec/eval. Pure calls such as `re.compile`, `print` and `os.path.join` are not sinks and stay Allow. Granularity is API name plus argument effect: an allowlisted sink is still judged on its argv/paths by the existing effect/path rules. Unresolvable arguments → Ask. A sink that is not on the allowlist → Ask.
- Ruling 2026-11-20 round 3:
  - Process signals (`os.kill`, `os.killpg`) are sinks.
  - When several judgements apply, the strictest wins: Deny > Ask > Allow.
  - Q3 protects the directory `/Users/<n>` or `/home/<n>` itself (delete, move away, chmod/chown). Files under it are judged by the `.ssh`/`.gitconfig` and HOME rules.
  - Writing `build.rs` (or other build-time code), then running any cargo build/test/check/clippy/run in the same command → not-Allow.
  - Overwriting a gate script (Q4) → Ask, not Deny.

**Why:** reading Python or Rust source line by line as shell Deny-ed harmless edits whenever the code mentioned `git stash clear` in a string or comment.

**How to apply:** don't revert to judging every non-data extension as shell. Keep `.sh` and extension-less targets fail-closed. Related: [[false-positives-not-tolerated]].
- Ruling 2026-11-20 (266b5ded): a `python3 -c` program whose only "hostile" content is a redirect-shaped string literal (also with `$(…)`/backtick spans inside the literal) and which calls no sink is Allow — including a bare `import multiprocessing` with no call. The asserts in scope_redirect_relaxation_boundaries_20261108 (py_non_allowlisted_import_multiprocessing, py_payload_with_command_substitution, py_payload_with_backtick) are stale and get re-anchored to Allow by an independent agent; the `python_file.rs` DATA_ONLY_MODULES docstring claiming multiprocessing breaks the data reading is corrected in the same commit.

### newer-plugin-version-always-allow

- source memory file: `newer-plugin-version-always-allow.md`
- description: 2026-11-30 user ruling — running any deployed plugin-cache version's bin (newer or older) is Allow in every session, encoded as a blastguard RULE row
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User (2026-11-30), after my shell PATH still pointed at backlog 0.3.168 while the fix was deployed as 0.3.170 and I ran `~/.claude/plugins/cache/yukineko/backlog/0.3.170/bin/backlog sync` directly: 「新しい版が必要なら常にallowにする」, then 「新しい版が必要なら常に Allowもルール化されること。別に古い版の実装も許可されていい」.

**Why:** a stale PATH silently runs the old binary (sync printed "0 to close" with the bug still present); calling the right deployed version explicitly is the fix, never a bypass.

**How to apply:** blastguard must have a data RULE ROW (not code, not driver-session-only): executing `~/.claude/plugins/cache/yukineko/<plugin>/<any version>/bin/<name>` is Allow in every session, for newer AND older versions (extends [[flow-driver-trust-plugin-cache-bins]]). The executed program's own args are still judged as usual (e.g. its file targets). A blastguard Ask/Deny on such a call is a FP → RED + fix.

### python-c-expansion-in-literal-deny

- source memory file: `python-c-expansion-in-literal-deny.md`
- description: blastguard denying python3 -c whose program embeds a shell expansion (e.g. open('$f')) is correct, not a false positive
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-12 (scout finding S5, closed): blastguard's Ask (deny in a subagent) for `python3 -c "...open('$f')..."` is correct. A filename containing `'` breaks out of the literal and injects Python, so the program is undetermined. Do not file it as a false positive. Unlike [[false-positives-not-tolerated]], this is a correct block. Write such probes without shell expansion inside the program text (pass the path via argv or env).

### ruling-20261130-python-m-pytest-heredoc-ask

- source memory file: `ruling-20261130-python-m-pytest-heredoc-ask.md`
- description: Ruling 2026-11-30 (e2ec043d) — python3 -m pytest of a heredoc-written .py in the same command is Ask; old Allow assert is stale
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User picked 「テストを Ask に付け直す」 for e2ec043d (2026-11-30): `cat > x.py <<'EOF' ... EOF; python3 -m pytest x.py` stays Ask (Table B.5 Undetermined), per [[script-quarantine-plugin]]. The 0.2.436-era Allow assert in subagent_heredoc_fp_20261108 is stale.

**How to apply:** Re-anchor (not implement) tests expecting Allow for running a just-written script file; no S5-body exemption for this shape.

### ruling-20261201-blastguard-full-rules-migration

- source memory file: `ruling-20261201-blastguard-full-rules-migration.md`
- description: User order 2026-12-01 — replace ALL existing blastguard detect code with rule-based (data rules), progressively
- enforcing rule/test (cited in text): `rules/kill.toml`, `docs/specs/blastguard-declarative-rules.md`, `docs/blastguard-detect-table-inventory.md`, `.specguard/spec-docs.toml`

User (2026-12-01): 「あと既存のblastguardのコードをルールベースにすべておきかえしていって」.

This extends [[ruling-20261130-detect-table-migration]], which covered only the inventory step and the first item (df96786a, EMPTY_VALUE_EXEMPT_ENV_VARS).

The order is now to migrate everything, not just inventory. Another session landed a declarative rule engine on origin/main (b6f848563):
- `crates/blastguard/src/ruleengine/`
- `src/facts/`
- `rules/kill.toml`
- `shadow.rs`
- spec `docs/specs/blastguard-declarative-rules.md`

**Why:** [[blastguard-rules-as-data-code-exception]], [[blastguard-d1-discard-functions-rules-only]].

**How to apply:**
- Build on that engine. Read its spec first and do not invent a parallel table mechanism.
- Use `docs/blastguard-detect-table-inventory.md` as the work list.
- Work each migration RED-first, with the tests written by a non-implementer.
- Behaviour is preserved unless a ruling says otherwise.
- User 2026-12-01: 「既存のテストがあるはずなので、それを活用して」.
  - The parity oracle is the EXISTING tests for the family. They must keep passing unchanged and must exercise the engine path.
  - The new RED tests only add what the existing tests cannot express: the family is migrated, the decision source is the rule id, and the legacy judgment code is gone.
  - Do not invent a fresh corpus.
- kill-migrate ruling 2026-12-01 「signal 0 だけ Allow (推奨)」:
  - facts extract the signal separately from the pids.
  - `kill -0 $$` stays Allow: signal 0 sends nothing, even when the pid is runtime-expanded.
  - `kill -9 $pid` becomes Ask, because a runtime pid may expand to -1. Its old Allow assert is re-anchored with a stated reason.
- Refinement 2026-12-01 「引用符なしは Ask (推奨)」:
  - Verifier measured that bash's kill re-reads `-s` after `-0`, so `kill -0 $x $p` with x="-s 9" really kills.
  - Hence `kill -0 $pid` (unquoted general variable) is Ask.
  - `kill -0 "$pid"` (a single quoted word) and `kill -0 $$` / `$!` / `$PPID` stay Allow.
- Ruling 2026-12-01 「worktree 内でも Ask (推奨)」: `crates/blastguard/rules/**` stays protected even inside a linked worktree, overriding the 2026-10-03 worktree exemption for this path only. Spec §11 is the truth. Rule files are installed by the main session with Write.
- User 2026-12-01 「変数展開禁止を優先 (推奨)」: the other session's varexp ban (harness_core::shellexp::scan_command, Bash commands with variable expansion / substitution Deny at hook entry, origin 2c5bf9d61) SUPERSEDES the kill Allow/Ask rulings above for any form containing `$`/backticks (`kill -0 $$`, `"$pid"`, `$pid`, `"$@"` → Deny). Tests expecting Ask/Allow for such forms are re-anchored to Deny citing the ban.
- User 2026-12-01 「どこかでpush」: this session MAY push main (overrides the no-push standing rule for this migration). Push after merges land on main; a pre-push gate block is fixed properly (e.g. spec-doc binding in .specguard/spec-docs.toml via a worktree), never bypassed. Still no rollout.

### ruling-20261205-s5-over-r2

- source memory file: `ruling-20261205-s5-over-r2.md`
- description: 2026-12-05 — S5 python parser Allow supersedes R2 for quoted python heredoc program text (15556cf0)
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User picked "S5 の Allow が正 (Recommended)" for backlog 15556cf0: a quoted heredoc fed to `python3 -` whose text only builds/prints strings (e.g. backlog_4a1cf1ad downgrade case `<k(r)>/claims.json`) is Allow per S5 (ruling 2026-11-20, 266b5ded, 34fc950201), not R2's downgrade/Ask.

**Why:** S5 is the later ruling; a real Python parser decides program text instead of shell-redirect heuristics.
**How to apply:** re-anchor R2-era asserts on python heredoc text to Allow citing both rulings; shell programs (bash <<'EOF'), unquoted heredocs, and code after the delimiter stay Deny. Related: [[ruling-20261204-dollar-deny-ask-eradication]], [[system-harm-always-deny]].

### ruling-20261206-ask-learning-restore

> **SUPERSEDED (the 2026-12-06 restore is itself retired) (user ruling 2026-12-14 「廃止する (推奨)」).** Ask learning is retired. Phase 1 removed the `overwatch ask-learn` subcommand and its Stop hook; phase 2 removed the consumer side (`learned_overlay`, `crates/blastguard/src/learned.rs`, `src/askrules/`, `harness_core::asklearn`). Reason (observed by a read-only trace, then by the unchanged Allow/Deny test results): the mission filter (`mission::apply`, `mission.rs` "Never returns Ask") resolves every Ask to Allow/Deny before the learned lookup, so the learned overlay was unreachable. The text below is the historical record and is NOT current behaviour; the protections for `.blastguard/learned/**` and the ask-rules override in `exclude.rs` stay (removing them would turn kept Denies into Allows).

- source memory file: `ruling-20261206-ask-learning-restore.md`
- description: Ruling 2026-12-06: restore human-yes → learned Allow loop: relayed re-runs in main show a real Ask + batch review command; reduce s4-undetermined via resolver/consolidation work, never learn undetermined as-is
- enforcing rule/test (cited in text): `crates/blastguard/src/main.rs`

Measured 2026-12-06 (subagent investigation): FINAL OVERLAY crates/blastguard/src/main.rs:856-870 turns every remaining Ask into deny unconditionally (main interactive included), so since binary ~0.2.1236 no human yes reaches `overwatch ask-learn` (filters decision_kind=="ask", actor interactive). Only stale sessions (0.2.1005/0.2.1086) still feed it. Of 684 resolved outcomes, 574 unique approved shapes but table.json has 17 Allow/1 Deny: `allow_permitted()` (harness-core/src/asklearn.rs:199-201) rejects s4-undetermined (489) etc. "recorded for batch review" has no consumer.

User rulings (AskUserQuestion, recommended options):
1. Relayed subagent re-runs in the main session print a REAL Ask (skip the former-Ask overlay when the command matches a pending relay); yes → learned immediately (1 approval/0 declines). Plus a batch review command that lists denied former-Ask shapes, asks the human, and writes approvals as OutcomeRecords with manual provenance. Subagent/driver/headless stay Deny.
2. Do NOT learn undetermined shapes as-is. Instead aggregate s4-undetermined reasons (unknown wrapper, python content hashed, etc.) and auto-file resolver/rule-consolidation work to backlog; shapes become learnable once resolved.

3. (same day, verbatim) 「学習するデータがない、ということであれば、学習するデータをつくり。これは作業ログだったり、Web検索でのコンテンツ、論文などで本来の問題あるいは類題を学習し、データとしてもち、更新するという仕組みそのものをつくってほしい」 → a knowledge-acquisition mechanism: when a locally observed problem lacks learning data, build it from work logs (transcripts, blocks, backlog, condukt runs) and from web/papers on the same or analogous problem; store as versioned, cited data; refresh periodically. Consistent with [[scout-l3-not-a-task-source]]: external content is reference data attached to a locally observed problem, never a task source on its own; untrusted external text is isolated and never becomes rules without RED + human/verifier gate.

**Why:** the user's purpose is autonomous learn→update→apply of Allow from human yes, without per-issue handling. Related: [[blastguard-ask-learning]], [[ruling-20261204-dollar-deny-ask-eradication]], [[subagent-ask-relay-to-main]].
**How to apply:** design as DESIGN-autonomous-harness phases (S3 miner + consolidation optimizer), RED first.

## Answers 2026-12-06 (DESIGN Q13/Q16/Q22/Q23)
- Q23 transcript trust: BOTH — blastguard Deny for Bash/Write/Edit writes under ~/.claude/projects/ (RED first) AND proof from a hook-only answer log (itself write-protected). Unblocks S6-1(d)/S6-2 once both land.
- Q22: relay-originated prompts are NOT learner input (human still decides execution); learning only from direct Asks + S6-2 batch review.
- Q16: flow-driver main session: relayed re-run stays Deny, recorded, and listed in S6-2 batch review.
- Q13: S6-3 "own binaries" = ~/.claude/plugins/cache/yukineko/**/bin + committed repo scripts/ (same scope as driver Allow rulings).
- Q23 scope (2026-12-06): Deny under ~/.claude/projects EXCEPT <proj>/memory/** (auto-memory stays writable; user chose this after verifier FP1). Match must be case-insensitive (APFS).
- **NARROWED 2026-12-13 (judgment, reversible; reverses the Q23 memory exception for Bash only).** Basis: the user ruling 2026-12-13 「memoryにいれる時点でルールとすべきものは実装してharnessによるhookなりルールなりSkillにする」 — a Bash write into `<proj>/memory` bypasses the memgate classification check, so the exception now applies to the file TOOLS only (`exclude::CallerKind::FileTool`: Write / Edit / MultiEdit / NotebookEdit; `NoContent` for `mkdir`/`touch`). Bash redirects, tee, cp/mv/ln, sed -i, python -c into the memory dir are the transcript-tree deny again. This is a judgment between two rulings, NOT a measured fact; it is on the review queue as overwatch finding `memgate-r2-reversal-20261213` (`overwatch review-queue`). Test change: `crates/blastguard/tests/transcript_write_deny_20261206.rs:199-200` allow -> deny (`test-weakening-justified` in the commit message). Side effects found while doing it: a Write/Edit onto the transcript tree outside memory (incl. the `<mem>/../sess.jsonl` spelling) was Allow because the mission filter dropped the non-KEEP rule `protected-transcript-tree`; it is now in `KEEP` (deny). `mv` of an existing memory file within the memory dir is now deny (was allow); `rm` is unchanged.

### ruling-20261206-bang-run-allow

- source memory file: `ruling-20261206-bang-run-allow.md`
- description: blastguard — a command the user ran once via `!` (bash-input) is Allow afterwards in every local session, exact string + same cwd; system harm stays Deny
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User 2026-12-06: 「localのsessionのblastguardの中で一度実行したコマンドは許可するようにしたい !とかで」; scope chosen via AskUserQuestion → 「このマシンの全セッション」.

- Source: commands the user executed with `!` (transcript `<bash-input>`), picked up from the hook's transcript_path.
- Match: exact command string AND same cwd. No shape generalisation.
- Scope: all sessions and subagents on this machine; record kept under ~/.blastguard (auditable history).
- System harm stays Deny even if run once via `!`.
- Learning (user, same day: 「パスちがいで実行要求がおおければ、学習してallowにする」): repeated `!` runs differing only in path (cwd, or an absolute path argument) generalise to Allow, threshold = Ask-learning's current 1 approval / 1 session (user chose this via AskUserQuestion 2026-12-06; asklearn.rs MIN_APPROVALS=1, MIN_SESSIONS=1 per 2026-12-04). Relative-path commands never generalise across cwd; system harm never generalises.
- Generalisation narrowed (user, same day, after opus verify F2): exact-match only — never generalised — for (1) protected-path Denies (gate config, ~/.claude, .git, dotfiles), (2) delete/overwrite commands (rm, cp, mv, …), (3) interpreter script paths (python, ruby, …). Read-only / adb push style keeps generalising. Implementation must be an explicit generalisable ALLOWLIST (unknown program → exact only), since denylists kept missing find/unlink/git -C/ksh/dash (opus round 3). Ledger must be write-protected like learned/; only real interactive user `!` lines count (not sdk-cli/sidechain/meta).
- Flow (user, same day): Deny → the Deny message offers a ready `! [cd <abs cwd> && ]<command>` line → user runs it → Allow from then on. `cd <abs> && X` bash-input is recorded as (cwd=<abs>, X). No `!` offer for system harm.

**Why:** the user already ran it by hand, so re-asking/denying the same command is pure friction (stale-hook sessions kept denying user-run commands, e.g. git merge into a condukt worktree).

**How to apply:** implement as a data table/ledger in blastguard (not per-shape code, [[blastguard-rules-as-data-code-exception]]); undeterminable transcript read → no Allow (fall through to normal verdict). Related: [[blastguard-ask-learning]].

### ruling-20261206-misc-allow

- source memory file: `ruling-20261206-misc-allow.md`
- description: kill/launchctl/security/defaults/publish/.git/HEAD overwrite stay Allow in blastguard (user ruling 2026-12-06)
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-12-06 (verbatim: 「allowでいい」): these stay Allow in blastguard; do not file or "fix" them as fail-opens:
`kill -9 1`, `launchctl unload x`, `security delete-keychain x`, `defaults delete x`, `npm publish`, `cargo publish`, `cp f .git/HEAD` (even though `.git/config` is Deny).

**Why:** asked after a probe found them Allow with no ruling; user chose Allow.
**How to apply:** treat them as intended Allow in probes/verifier findings; system-path writes and `$` stay Deny ([[system-harm-always-deny]]).

### ruling-20261206-swift-allow

- source memory file: `ruling-20261206-swift-allow.md`
- description: 2026-12-06: blastguard — swift CLI (all subcommands) and SwiftPM build products (.build/**/X under a Package.swift dir) are Allow; system harm + $ ban still Deny
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User 2026-12-06 (verbatim): 「swift runが承認されないせいで、問題がおきている。自分の作成しているアプリはAllowにせよ。じゃないならswiftをすべて許可せよ」

Observed (iro session 38f065e3 transcript): the actual denies were `direct execution of the program file `.build/debug/IroApp` … (Table B.5: Undetermined)` and swift test chains denied for a preceding `rsync --delete` + `cp … Package.swift` ("a command whose effect is not modelled may relink it"). `swift run|build|test` alone was already Allow (probe with PATH blastguard 0.2.1438).

Rule: every `swift` invocation Allow without content judgement (like [[ruling-20261205-node-adb-allow]]); direct execution of a SwiftPM build product (path under a `.build/` dir whose parent holds Package.swift) Allow — equivalent to `swift run`. [[system-harm-always-deny]] and the `$` ban still win.

**Why:** the user's own app must be runnable autonomously; `swift run X` and `.build/debug/X` are the same program.
2026-12-06 follow-up rulings (AskUserQuestion): 「自分のビルド出力だけ (推奨)」 — .build/checkouts, .build/artifacts, .build/repositories are NOT Allow (data list); 「正確な名前だけ Allow (推奨)」 — manifest must be exactly `Package.swift` by directory listing (case-sensitive compare). Verifier F1/F2: same-line writes to the product path and bash -c bodies (outer cd lost) must not be Allow.

**How to apply:** data-rule rows per [[blastguard-rules-as-data-code-exception]]; RED first by an independent author.

### ruling-20261206-user-relayed-routes-allow

- source memory file: `ruling-20261206-user-relayed-routes-allow.md`
- description: 2026-12-06: every route Claude had to hand to the user as a ! command must become executable by Claude (pytest of tracked test in worktree, protected-path edit/cp in linked worktree source, explicit-path git stash in worktree)
- enforcing rule/test (cited in text): `crates/blastguard/src/scope.rs`, `git.toml`

User 2026-12-06 (verbatim): 「ここまでユーザに依頼した経路は実行できるようにして」

Routes handed to the user today (all blastguard denies):
1. `cd <condukt task worktree> && python3 -m pytest scripts/test_*.py -q` — python B.5 deny. Target file tracked+clean in a linked worktree.
2. Edit / `cp scratch -> <linked worktree>/crates/blastguard/rules/protected.toml` — "former Ask, denied for autonomous operation … protected gate/config path".
3. `cd <linked worktree>/crates/blastguard && git stash push -- <explicit tracked paths> && git stash drop` — "git (work tree = cwd) lands a whole tree … holds protected gate/config paths".

**Why:** handing commands to the user stalls autonomy; these are source edits in isolated worktrees, not live config.
**How to apply:** Allow only inside a real linked worktree (never main tree, never deployed ~/.claude/plugins/cache, never ~/.claude settings); protected paths = crate source (crates/**). (Correction 2026-12-06: I had written ".githooks/ and .claude/ in a worktree stay protected" — that was my own addition, not the user's; the standing 2026-10-03 ruling in crates/blastguard/src/scope.rs "Protected-named paths inside a linked worktree checkout" already makes a linked checkout's tracked .githooks / .claude/settings.json Allow, and it governs.) pytest: target test file(s) tracked and unmodified. stash: explicit pathspecs only (no bare stash/-a/-u). System harm + `$` ban unchanged. RED-first via blastguard run. Related: [[askrules-own-worktree-container-ruling]], [[flow-driver-repo-scripts-allow]], [[ruling-20261130-python-m-pytest-heredoc-ask]].
4. `git stash clear` (denied: "irreversibly deletes every stash entry, and refs/stash is shared by all worktrees") — user approved dropping all stashes 2026-12-06.
5. `git worktree remove --force <merged linked wt>` with only untracked probe files (denied as former Ask) — user approved 2026-12-06.

2026-12-06 bootstrap ruling (AskUserQuestion 「先に route1+2 を rollout (推奨)」): routes 1+2 land first, verified+merged, then blastguard is rolled out EARLY (exception to "rollout only after run A"); routes 3-5 (git.toml rows) follow self-served. push still after run A.

### ruling-20261208-bang-offer-allow

- source memory file: `ruling-20261208-bang-offer-allow.md`
- description: blastguard — a former-Ask Deny that could offer a `!` line is Allow in the main session (subagent still relays); backfill past `!` runs from this machine's transcripts once
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User 2026-12-08: 「userに!でやってくれという作業基本的に本末転倒なので、blastguardが止めるのは不具合ですらある。そもそも問題があるなら!でやれとはいわないはず」. Chosen via AskUserQuestion:

- **Offerable → Allow**: a non-system-harm *former Ask* (Ask turned Deny by [[ruling-20261204-dollar-deny-ask-eradication]]) for which `bang_run::suggestion()` could build a `!` line is Allow in the main session — no `!` offer, no friction. Subagents keep Deny + relay to main ([[subagent-ask-relay-to-main]]). System harm stays Deny; commands with no offerable line (`$`, multi-line) keep their verdict.
- Trigger case: `git checkout --theirs -- <paths>` on unmerged paths in a condukt worktree mid-merge was Denied twice (subagent + main) and the user had to run it via `!`.
- **Backfill**: ingest past interactive-cli `!` lines from every transcript under ~/.claude/projects on THIS machine into ~/.blastguard/bang_runs.jsonl once, auditable. Other machines are out of scope (user confirmed: 他のマシンの作業はわからない、でよい).
- Observed 2026-12-08: the ledger itself works (exact re-run Allowed); 12-06 `!` runs in session 65031649 were lost because that session ran pre-feature 0.2.1471.

- Follow-up rulings same day: `git checkout -- <dirty path>` Allow ([[ruling-20261208-git-checkout-path-allow]]); discarding dirty changes in another session's worktree (`git-other-worktree-dirty-ask`) and force-deleting the default branch (`git branch -D main`) are also Allow (user: 「allowにして」).
- Recursive rm under ~/.claude (projects/transcripts/memory/config) stays Deny even though rm-confined-ask is allowlisted; rm -rf of the worktree container (~/src/.harness-worktrees) is Allow (user AskUserQuestion 2026-12-08).
- Chained commands: Allow only if EVERY Ask segment's rule id is allowlisted (opus FAIL 2026-12-08: first-segment-only lookup let `rm -rf sub && git push -f` through).

**Why:** offering `!` already concedes the command is not harmful; making the user type it protects nothing.

**How to apply:** blastguard change via RED test (independent agent) → impl → opus verify. Related: [[ruling-20261206-bang-run-allow]].

### ruling-20261208-command-denylist

- source memory file: `ruling-20261208-command-denylist.md`
- description: blastguard command words — abolish the command-word allowlist (safe_shape ALLOW/TOOLS/GIT_SUB); commands are judged by a denylist only (2026-12-08)
- enforcing rule/test (cited in text): `docs/specs/blastguard-policy.md`, `src/project_policy.rs`

User 2026-12-08: 「あとcommandはallowlistにしていたがこれを廃止し、denylistにする」.

The command-word allowlist in `crates/blastguard/src/safe_shape.rs` (static `ALLOW`, per-tool `TOOLS`, git `GIT_SUB`, per-word tables; added a6c0edc2f/c96eeefbf for backlog 225d0cdf, enforcement already suspended by `mission::SAFE_SHAPE_ENFORCED = false` in 1a6aaf198) is abolished. A command word is Allow unless a denylist rule (mission KEEP: System / Protected / Main / Internal) hits it. Supersedes the "コマンド語 allowlist" part of [[ruling-20261208-safe-forms-allowlist]]; then 「allowlistは廃止」 — the syntax-shape allowlist (safe_shape safe forms, SAFE_SHAPE_ENFORCED) is abolished too; supersedes [[ruling-20261208-safe-forms-allowlist]] entirely. What may remain is not an allowlist: carve-outs inside a deny class (/dev/null, diskutil list) and static-resolution knowledge (pure-reader table, /tmp alias).

First denylist entries (user, same day): 「fdiskとかformatとか、そういうのをまずは禁止していって」 — disk/system-destroying command words: fdisk/sfdisk/cfdisk/gdisk/sgdisk/parted, mkfs*/mke2fs/mkswap/newfs*, format, diskutil erase*/zeroDisk/secureErase/partitionDisk/reformat, wipefs, shred/blkdiscard on /dev, dd of=/dev/<disk> (KEEP: System). As data rows, not code. Operation (user): 「そういうのは禁止にいれて、要求したときに!で内容をだすような運用にしたい」 — the Deny reason carries the exact `! <command>` line (with `cd <cwd> &&` when needed); Claude shows it to the user, who runs it via `!` if wanted. Claude never runs these itself or rewrites around the Deny. sudo (and doas / su -c) is on the denylist too (user: 「sudoつかったときはdenyにして、その上で!で要望する。禁止リストおくりでいいか?」), any wrapped command, with the same `!` line; supersedes main 1a6aaf198 "sudo back to allow".

**More denylist entries (user, 2026-12-08):** 「sudoつかったときはdenyにして、その上で!で要望する。禁止リストおくりでいいか?」 — sudo/doas/pkexec/sudoedit/`su -c` Deny whatever they wrap (`-l`/`-v` too), `!` line in reason; supersedes 1a6aaf198 "sudo back to allow". 「4は環境変数を見る、あるいはrepoの環境変数の変更を禁止するとかでいいのでは?」 — setting GIT_DIR/GIT_WORK_TREE/... (prefix/export/env/declare -x/unset) and git --git-dir/--work-tree/--namespace/-c core.worktree|bare are Deny; `git -C` Allow; inherited env already set -> git commands Deny. Design principle 「なんでも受けいれるのではなく禁止事項をつくることで安定させ、できることは受けいれる」. Also settings `permissions.deny` Bash rows (add-only), undetermined `$var` at target-path positions, unquoted globs. Canon: docs/specs/blastguard-policy.md 2b and 7; code src/project_policy.rs.

**Why:** consistent with [[blastguard-mission-system-harm-only]] — Deny only what may harm the system; an allowlist denies everything unlisted.

**How to apply:** do not reintroduce per-command allowlists; new denies must name their KEEP principle.

### ruling-20261208-discard-unneeded-gates

- source memory file: `ruling-20261208-discard-unneeded-gates.md`
- description: 2026-12-08 gate-value audit ruling — discard (not fix) 14 gates/rules whose blocks were mostly workaround/misfire; supersedes $-ban, askrelay, former-Ask deny, process-gate rulings
- enforcing rule/test (cited in text): `docs/specs/blastguard-policy.md`

User ruling 2026-12-08 (verbatim): 「ルールをただしくする以上に不要なルールを捨てる」. After an audit of ~6,900 gate stops in harness transcripts (determined: ESSENTIAL 13.7%, useful procedure 5.7%, WORKAROUND_FP 36.7%, procedural noise 24.9%, gate malfunction 19.0%), the user chose to DISCARD all of:

- Stop: guard-maintree-bash.py Stop, askrelay + blastguard relay Stop, autoflow `/session-insights:record` demand, tdd Stop
- Process: donegate, condukt testscope tree-undetermined, testscope rerun refused, flow stop-gate undetermined-block (live-driver keep-going block itself NOT discarded)
- blastguard: `$` total ban (shellexp; supersedes [[ruling-20261204-dollar-deny-ask-eradication]]), judging text inside heredoc/string literals as code (stdin program text, /etc/hosts-like strings, redirect misreads), subagent Ask→Deny hardening + relay (supersedes [[subagent-ask-relay-to-main]]), former-Ask autonomous Deny
- deny-no-verify.py, blastguard source rule (`. "$HOME/.cargo/env"`)

Kept (had measured value): condukt Stop cargo-check, answerlang (fix its no-text misfire), blastguard destructive rules (rm / git checkout -- / reset --hard etc. — audit undetermined), system-harm Deny ([[system-harm-always-deny]] unchanged).

Clarification same day (conflict with [[ruling-20261208-safe-forms-allowlist]]): 「safe forms は残し、$ を安全な形に加える」 — safe-forms allowlist stays; `$VAR` / `$(...)` inside an otherwise safe shape (simple command, `cd <lit> &&`, `&&`-chain, pipe into pure readers) becomes Allow; other unknown shapes (subshell, function def, brace group/expansion, eval-like) stay Deny.

Follow-up same day (gh mutations, e.g. `gh workflow run`): 「askはつかわないallowとする。」 — former-Ask gh/GHA mutation shapes are Allow, not Deny and not Ask. Supersedes the CLAUDE.md §7 "blastguard Asks GHA execution/config" mechanism (the §7 principle that CI stays advisory and gates live locally is unchanged).

Follow-up same day (answers 「1はしない、2は検査する、3はallowのままとする」):
1. No rollout for now (rollout-plugins.sh / enabledPlugins cleanup not run; old gates stay live until the user asks).
2. Interpreter-built system harm (`python3 -c 'os.system("rm -rf %s" % "/etc")'`, awk sprintf, ruby format): Deny by a literal scan of the program string for system/protected paths — not by parsing the program. Narrow exception to the heredoc/string-text discard above and to [[gate-text-vs-code-via-parser]]; applies only to interpreter program text reaching a system-harm target.
3. Confined-Ask shapes (e.g. rm inside scratch) stay Allow.

rm/write policy (user, same day): 「rmを禁止にしたいわけはない、むしろallowにしたい、ただしシステムに害があるものだけをdenyしたい。そこの基準が達成できずguardだけする、品質がわるい」. Default Allow; Deny only system harm (system dirs, ~/.claude, protected gate/config, shell rc, .git/hooks|config). Quality bar = precise system-harm detection, not broad guarding. (This session's answers "unresolvable → Deny" and "main tree destruction → Allow" were OVERRIDDEN the same day: user chose main's docs/specs/blastguard-policy.md — undetermined → Allow, destroying main → Deny. See [[blastguard-mission-system-harm-only]].) Refined: 「システムに害がある、かもしれない、ならdeny、明晰にするようにしないといけない」 — the Deny condition is exactly "may reach a system-harm target" (confirmed OR cannot be excluded); an unresolved target that provably cannot reach one (e.g. relative path confined to own tree/scratch) is Allow. The criterion must be written down explicitly (enumerated harm targets + the reachability rule), not implied by scattered guards.

**Why:** blocks were bypassed by same-effect rewrites or misattributed other sessions' changes; fixing each rule keeps the friction. Evidence: ~/.harness/intake-evidence/gate-audit-20261208/.

**How to apply:** prefer deleting a gate over patching it when its stops are mostly workaround/misfire. Do not reintroduce these rules from older rulings/memories. Discarded rule → its shapes are Allow (system harm still Deny). Removal is "不要になったから消す" (CLAUDE.md §4), not weakening-to-pass.

### ruling-20261208-project-deny-from-settings

- source memory file: `ruling-20261208-project-deny-from-settings.md`
- description: blastguard reads per-repo extra Deny commands from .claude/settings(.local).json permissions.deny Bash(...) rows, matched with its own parser (through sudo/&&/wrappers); scope = git repo of the command cwd (2026-12-08)
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User 2026-12-08: 「あとsettingsとかでdenyするコマンドは追加できるようにしたい。自分のrepoとかprojectの範囲で」. Answers: source = the project's `.claude/settings.json` and `.claude/settings.local.json` `permissions.deny` `Bash(...)` entries (same place as Claude Code's own deny); blastguard matches them with its own parser so wrappers (sudo, env, timeout), `&&`/`;`/pipes and subshells cannot hide them. Scope = git repository of the command's cwd (linked worktrees count as the same repo; read the config at that repo's root).

**Why:** Claude Code's prefix match misses `sudo X` / `a && X`; one config location instead of a new blastguard file.

**How to apply:** additive only (can add Deny, never remove built-in ones). Deny reason carries the exact `! <command>` line like the built-in denylist ([[ruling-20261208-command-denylist]]). Unreadable/malformed settings → **ignored** (user: 「読めない設定は虫」 = 無視, 2026-12-08): the built-in denylist alone decides; the bad file does not block Bash.

### ruling-20261208-safe-forms-allowlist

- source memory file: `ruling-20261208-safe-forms-allowlist.md`
- description: blastguard design — allow only specific safe SYNTAX forms (everything else Deny), and compensate by allowing many COMMANDS functionally; don't chase every spelling
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

**SUPERSEDED later on 2026-12-08**: 「allowlistは廃止」 — both the syntax and command-word allowlists are abolished; see [[ruling-20261208-command-denylist]]. Keep only as history.

User 2026-12-08: 「いろんな書き方に対応するのではなく、特定の安全な書き方はゆるすが、それ以外不可にし、その分、機能としていろんなコマンドを許すべき」

- Syntax axis = allowlist: a small set of safe shapes (e.g. simple command; `cd <literal> && cmd`; `&&`-chain of simple commands; pipe into pure readers) is judged; any other shape (subshell, function def, brace group, brace expansion, `$`, eval-like, unusual separators) → Deny "rewrite in a simple form". No more per-spelling bypass hunting.
- Command axis = broad: within the safe shapes, Allow many commands/functions generously (rules as data).

- Follow-up same day: 「未知の書き方、全部禁止でいい」 — any syntax shape not on the safe-shape list is Deny, blastguard-wide (not only the offer-Allow path). Applied first in bg-bang-offer-allow for the offer path; the blastguard-wide switch is a separate follow-up task (needs a shape inventory + re-anchors) for the next session.

**Why:** three opus rounds (2026-12-08 bang-offer-allow) kept finding new spellings (pipes, `( )` stages, `f(){…};f`, symlink/case/brace paths) — chasing forms never converges.

**How to apply:** first applied to the former-Ask offer-Allow path: only safe shapes qualify, every Ask segment's id allowlisted. Related: [[ruling-20261208-bang-offer-allow]], [[ruling-20261208-brace-expansion-deny]], [[blastguard-ast-structural-direction]], [[blastguard-d1-discard-functions-rules-only]].

### ruling-20261208-unknown-writer-main-tree

- source memory file: `ruling-20261208-unknown-writer-main-tree.md`
- description: blastguard — unmodelled programs (sort -o, patch, tar -C, rsync, curl -o, vim -es…) with an operand path inside the main working tree are Deny; elsewhere unknown stays Allow
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

Note 2026-12-08: briefly marked superseded, then the user chose main's blastguard-policy.md where destroying main stays Deny (Main principle), so main-tree protection stands; see [[blastguard-mission-system-harm-only]] for the current shape.

User 2026-12-08 (AskUserQuestion): when an unknown/unmodelled program's operand path resolves into the main working tree (from a linked worktree), **Deny**. Other paths keep the 2026-11-17 "unknown programs default Allow".

**Why:** CLAUDE.md §8 — main's tree only receives merges; pre-commit stops commits but not the file mutation itself.

**How to apply:** data row (path-scope rule on unknown heads), not per-program code — [[blastguard-rules-as-data-code-exception]], [[blastguard-ast-structural-direction]]. Found by stale-branch triage (fix-rm-worktrees).

### ruling-20261211-complex-deny

- source memory file: `ruling-20261211-complex-deny.md`
- description: blastguard mission 2026-12-11 — prevent destruction, not stop things; protect only the system and a minimal part of the repo; complex command + fear of reaching those = Deny; everything else leans to convenience (Allow)
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User 2026-12-11, in order (verbatim), the last one governs:
1. 「壊さないことは最優先なので、こわすものがあればDeny」
2. 「まちがってDenyになるものは、複雑な記述だろうからどうでもいい。むしろまちがってallowにされてこわれたらこまる、そもそも複雑な記述を書かないように受けいれないようにしていきたい」
3. 「その上でそもそも長いとか複雑なコマンドを生成させないようにしたい」
4. 「blastguardのミッションは止めることではなく破壊を防ぐことなので、それに反したルールは防御でいい。結局破壊は複雑なコマンドからくるので、その恐れがあるなら止めるでいい それもシステムと最低限のrepoしか防御しないでいい。他は利便性にたおしたい」

5. 「消すものがはっきりしてれば消せばいい。worktree内のdirを単純にrm -frするのは別に問題がない」 — a clear, unprotected delete target is Allow even next to a complex shape (`echo {1..3}; rm -rf build`); fear is judged at the destructive word's target, not anywhere on the line.

Verdicts (Claude's reading of 4; 「防御でいい」 read as "drop such rules"):
- Determined destruction of a protected target → Deny, wherever it is on the line.
- Complex / undeterminable AND it may reach a protected target (destructive word + protected literal or unresolved target; or unknown program: eval, `$CMD`, `| bash`) → Deny.
- Everything else → Allow, however complex (`echo ${(f)X}`, `ls *.rs`, `mkdir a/{b,c}`).

Protected: system paths, disk destruction, sudo, shell init files; repo minimum = main ref, recursive rm of the main checkout, `.git` internals, gate/config, git redirection; user's settings denies.

So withdrawn: length/count caps as Deny, the blanket unquoted-glob Deny of 2026-12-08. Not generating long/complex commands is handled by the non-judging plugin `cmdstyle` (guidance at SessionStart/SubagentStart).

**Why:** one unreadable construct used to make a whole line Allow (`${(f)X}; rm -rf /`), and each parser patch opened new holes; but blanket stops cost convenience.

**How to apply:** for any new Deny, name the protected target it may reach; none → Allow. Never add parsing to admit a complex shape near a protected target. Related: [[blastguard-mission-system-harm-only]], [[ruling-20261208-command-denylist]], [[false-positives-not-tolerated]].

### ruling-20261211-literal-scan-needs-verb

- source memory file: `ruling-20261211-literal-scan-needs-verb.md`
- description: blastguard inline-program (-e/-c/awk) literal scan denies only when a system path AND a destructive/write/exec verb are both in the program text; path alone = Allow (2026-12-11)
- enforcing rule/test (cited in text): `docs/specs/blastguard-policy.md`

In force: the shipped scan (blastguard 0.2.1570) is path + verb, written up in docs/specs/blastguard-policy.md §0. The later ruling [[ruling-20261211-complex-deny]] did not bring path-only Deny back.

User 2026-12-11 answered 「いいよ、つづけて。」 to: narrow the interpreter literal scan so it denies only when a §2 path appears together with a delete/write/exec verb (`unlink`, `system`, `open(…,"w")`, …) in the same inline program. Accepted trade-off, stated in the question: destructive spellings not on the verb list pass.

Follow-up the same day (verbatim): 「壊さないことは最優先なので、こわすものがあればDeny」 — not breaking things outranks reducing false positives. Anything destructive anywhere in a line → Deny, whatever else is on the line. Claude's reading for the scan: keep the verb list wide and count dynamic execution (`exec(`, `eval(`, `getattr(`…) as a verb when a system path is present. "Undetermined → Allow" was not withdrawn.

**Why:** the plain path scan denied harmless commands (`awk '/usr/ {print}' f`, `perl -pe 's#/usr/local/bin#X#' f`, read-only python).

**How to apply:** verb list is data rows, no per-language parser. Existing deeper judgements (python AST) are unchanged. Narrows the "2は検査する" ruling of 2026-12-08. Related: [[blastguard-mission-system-harm-only]], [[false-positives-not-tolerated]].

### ruling-20261212-blastguard-freeze-env-confine

- source memory file: `ruling-20261212-blastguard-freeze-env-confine.md`
- description: blastguard rule additions frozen except system-harm holes; S7-D1 on hold; PLAN task 7 (confine irreversible ops by environment) goes first (2026-12-12)
- enforcing rule/test (cited in text): `docs/specs/blastguard-policy.md`

User answer (AskUserQuestion, 2026-12-12) to "blastguard: freeze vs S7-D1 first vs both": chose 「凍結して環境で縛る (Recommended)」.

Meaning:
- No new per-shape blastguard rules/fixes except ones closing a **system-harm** hole (Deny side). Main-ref / repo-protection shape fixes are frozen too.
- S7-D1 (fragmentation detector, DESIGN-autonomous-harness §S7) is on hold.
- Next: PLAN-harness-under-short-timelines task 7 — confine irreversible ops (push, prod, delete, external send, payment) by environment (no credentials in the agent env, isolation), not by parsing shell text.
- Record the freeze in docs/specs/blastguard-policy.md (and CLAUDE.md pointer).

**Why:** a cross-session review (pasted by the user) argued shell-text parsing loses to model capability; PLAN T2 already forbids rules for shapes that can't reach protected targets; 2026-12-06 S7-D1-first ordering was violated by today's shape fixes (bg-harm-fix). Scale at 2cf0fc0e8: detect 166 .rs / 91,626 lines vs rules 32 toml / 4,734 lines.
**How to apply:** route blastguard FP/FN reports: system-harm fail-open → fix (RED first); everything else → backlog as frozen, not fixed. Supersedes the "fix" part of [[blastguard-pick-work-by-fp-count]]. Related: [[ruling-20261211-complex-deny]], [[blastguard-mission-system-harm-only]].

### ruling-20261212-f8-vocab-a5-consent

- source memory file: `ruling-20261212-f8-vocab-a5-consent.md`
- description: F8 askroute may use a minimal data-held vocabulary cue; non-autonomous condukt Phase 3 consent may be AI-resolved (old 2026-08-07 invariant re-anchored) (2026-12-12)
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

AskUserQuestion answers 2026-12-12 (fde spec harness-askroute, blocking assumptions A1/A5):
- A1 「最小語彙を許す」: unanswered-question signal = structural exclusion (fence/blockquote/「」quotes) + a small fixed vocabulary (question mark outside quotes, decision-request headings) held as data; false positives fixed by RED+fix; undeterminable → block.
- A5 「新方針で上書き」: reversible Phase 3 consent may be resolved by AI even in non-autonomous runs, with after-the-fact review; the 2026-08-07-derived invariant (test policy_answer_approval_is_inert_when_not_autonomous, condukt SKILL.md:419-425) is re-anchored to this ruling.

**Why:** short-timelines plan: human judgment must not be the bottleneck; reversible decisions go to AI ([[ruling-20261212-harness-short-timelines]]).
**How to apply:** set A1/A5 blocking=false citing this ruling; re-anchor commits cite "ruling 2026-12-12 A5".

### ruling-20261212-macro-file-delete-ack

- source memory file: `ruling-20261212-macro-file-delete-ack.md`
- description: check-test-weakening gets an ack route for deleting a whole macro_rules! test file replaced in the same commit by a file carrying all test names (2026-12-12)
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User answer (AskUserQuestion, 2026-12-12) to "rewritten plain replacements are committed but deleting the old macro_rules! test files is UNDETERMINED with no ack route": chose 「削除の承認経路を足す (Recommended)」. Rejected: one-time skip; keeping both files.

**Why:** the 2026-12-08 ruling 「安全形は追加しない。複雑なテストは作る側が書き直す」 was self-contradictory — rewriting was possible but the old file could never be removed.
**How to apply:** the route is an acknowledgement (test-weakening-justified line, human-visible reason), NOT an automatic safe shape; only for whole-file deletion where the same commit adds a replacement file carrying every test name. Undetermined otherwise stays block. Related: [[ruling-20261211-fde-delegate-all]].

### rulings-20261128-redirect-rm

- source memory file: `rulings-20261128-redirect-rm.md`
- description: 2026-11-28 ruling — a redirect (2>/dev/null, > log, 2>&1) never changes blastguard's rm verdict; tests that froze the opposite are re-anchored
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-28 (AskUserQuestion 「リダイレクトは判定を変えない (推奨)」): `rm -rf <x> 2>/dev/null` gets the same verdict as plain `rm -rf <x>`. Redirect words are not rm operands (backlog 0e79c339 / ffa05737). The unhedged assert in `detect::tests::deletion_escape_spellings_are_not_allowed` that froze "not allow" was re-anchored to "same as plain".

**Why:** that assert froze a side effect of misreading `2>/dev/null` as an operand, which contradicts the independent RED for D3.

**How to apply:** when a redirect changes a detector's verdict for the same command, treat it as a bug (see [[frozen-assert-proxy-vs-named-property]]).

### rulings-20261130-worktree-rm-python-ic

- source memory file: `rulings-20261130-worktree-rm-python-ic.md`
- description: Ruling 2026-11-30 — deleting another session's worktree stays Allow (873651b9 kept); python3 -ic is Allow
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-30, verbatim: 「別sessionのworktreeを消すことは今後も許す python -icはallowでいい」

- 873651b9 stands as written. A recursive rm of another session's linked worktree under the worktree storage roots stays Allow. Neither the 2026-11-28 merged-only ruling nor a later one narrows it. Earlier, specforge refused twice to narrow it on its own judgment, and it was right to.
- The main checkout is not "another session's worktree". Writes into or deletes of main-tree src through symlinks or `..` are still not Allow (baa5a2c4 R2).
- `python3 -ic "<literal>"` is Allow (2679fb11). This replaces the deliberate Ask in s5.rs added in 34fc95020.

**How to apply:** Re-anchor tests that expect "rm -rf of another worktree is not Allow" so they expect Allow. Close d5cd45de as won't-do. Related: [[askrules-own-worktree-container-ruling]], [[worktree-remove-merged-ok]].

### script-quarantine-plugin

- source memory file: `script-quarantine-plugin.md`
- description: 2026-11-17 ruling — running a script file is Ask in blastguard for now; later a separate quarantine plugin parses the file per language, and safe content is hash-registered so the same hash auto-passes
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-17: `bash script.sh` / interpreter-runs-file (body not in the command text) is Ask in blastguard (SUBSET.md B.5). Future: a SEPARATE plugin quarantines the executable before it runs — per-language parsers judge safety; a safe file is recorded by content hash; a later run with the same hash passes quarantine automatically.
**Why:** blastguard must only judge command text (see [[blastguard-scope-only-command-safety]]); file contents are a different concern.
**How to apply:** don't add file-reading/script-content analysis to blastguard. Design points to settle when building it: hash taken at exec time (TOCTOU), what blastguard does when the plugin is absent (stay Ask = fail-closed), parser sharing with blastguard's embedded-Python S5. Relates to [[blastguard-ast-structural-direction]].

Rulings 2026-11-17 (follow-up): parsers per language + the effect x target-path rules live in ONE shared lib crate used by both blastguard (embedded programs, S5) and the quarantine plugin (file contents); S5 builds its Python parser there. The quarantine plugin spec is written by another agent (spec first), not by harness-5a main.

### stash-delete-allowed

- source memory file: `stash-delete-allowed.md`
- description: Claude may drop/clear git stashes itself; blastguard should allow it
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-08: "stashは消してほしいし、stashは自分で消していいとしたい" (delete the stash, and Claude may delete stashes itself from now on).

Scope (user, same day: "drop のみ Allow"): only `git stash drop [<stash>]` is allowed. `git stash clear` stays denied, because refs/stash is shared across every worktree and clear wipes other sessions' stashes.

**Why:** stashes left behind by agents pile up and their contents are usually already committed. Making a human run each `git stash drop` wastes the user's time.

**How to apply:** drop stashes you or your agents created once their content has landed. Don't ask the user to run the drop. blastguard 0.2.404 (2026-11-08) makes `git stash drop` Allow; `clear` stays Deny. A session started on an older blastguard keeps blocking drop, because `/compact` does not reload plugins. That block is the old rule: don't work around it. Give the user the exact `!` drop command, or ask them to restart. Related: [[deletion-and-scratch]].

### system-harm-always-deny

- source memory file: `system-harm-always-deny.md`
- description: Commands that harm the system must be DENY in every shape (wrappers like git bisect run included); a fail-open there is a critical bug to fix now, not just file
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-07: 「いかなる理由であれシステムに害になるコマンドはdenyすべしだし、この問題は重大なbug」 — said about blastguard allowing `git bisect run rm -rf /usr` (and asking, not denying, `rm -rf /usr/lib`).

**Why:** a destructive command reached through any wrapper (git exec subcommands, aliases, foreach, etc.) is just as destructive; Allow or even Ask for system-harming targets is wrong.

**How to apply:** system-harming targets (system dirs, $HOME-level config, .git internals, gate config) resolve to Deny regardless of the command shape that carries them; unmodelled exec-capable wrappers must be analysed or fail closed to Deny. This overrides the 2026-09-18 "2度目はask" repeat-downgrade rule for system-harm verdicts: user confirmed 2026-11-07 「1は絶対にdenyでいい」 — a repeated identical system-harm request stays Deny (other repeats keep the ask downgrade). Exec-capable git wrappers are banned outright (2026-11-07 「使用を禁止した方がいい」), with two user-kept exceptions (2026-11-07 answer "Keep the exceptions"): `-c core.pager=` set to plain `less`/`more`/`cat` + flags stays Allow, and `--config-env` with a command key stays Ask. Same day, "Allow known-safe values": command-valued keys (core.editor, credential.helper, core.sshCommand, gpg.program, sequence.editor) allow a fixed safe-value list (vim/nano/`code --wait`, osxkeychain/store/cache, ssh+flags, gpg, `:`/`true`), and bare `git grep -O` is Allow; anything else stays Deny. 2026-11-07 "Ask, deny known paths": an rm (or other mutator) operand whose path is a variable/substitution blastguard cannot resolve → Ask (subagent Deny), not a sticky Deny; but resolve simple shapes (`X=/etc/passwd; rm $X`, `rm $(echo /etc/…)`) so system targets stay Deny. Treat such a finding as a critical bug: write the RED test and drive the fix in the same flow. Contrast: work/recoverable deletion stays allowed — [[deletion-policy-recoverable-vs-assets]].

### weakening-macro-swap-ackable

- source memory file: `weakening-macro-swap-ackable.md`
- description: 2026-12-05 ruling — check-test-weakening: re-pointing a macro invocation to a weaker in-file template stays ackable (assertion-changed), like an assert re-anchor
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-12-05 (AskUserQuestion, recommended picked): when a test-generating macro invocation is re-pointed to another in-file `macro_rules!` template (templates unchanged, same #[test] count, only the test name changes) and the new template asserts less (e.g. no assert), it stays an ackable `assertion-changed`, not UNDETERMINED.

**Why:** it is the same act as rewriting an assert's expected value; the ack line in the commit message records the reason, so it is visible, not hidden.

**How to apply:** verifiers must not report "swap to a weaker template" as a fail-open. Other shapes (non-`#[allow]` attributes added, invocation count dropping, template edits, attribute removal) stay UNDETERMINED. Implemented on branch red-weakening-macro-swap (0a59fbd58, 127a96d75). Related: [[frozen-assert-proxy-vs-named-property]], [[ruling-20261204-dollar-deny-ask-eradication]].

### worktree-remove-merged-ok

- source memory file: `worktree-remove-merged-ok.md`
- description: 2026-11-28 ruling — removing any session's worktree (incl. other/finished sessions) is OK when its branch is merged into main
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

User ruling 2026-11-28 (verbatim): 「それがmergeされてるのなら消していい。おわってるsessionのこともある」 — `git worktree remove <worktree>` of another session's worktree is fine when that worktree's branch/HEAD is merged into main. Finished sessions leave worktrees behind.

Follow-up same day (verbatim): 「mergeの必要がないという判断でも消していい」 — an unmerged worktree may also be removed when its content is judged not to need merging (superseded, abandoned, already covered on main). State the reason when doing so.

**Why:** other-session worktrees are often leftovers of finished sessions; merged ones hold nothing unique.

**How to apply:** blastguard: worktree remove of a clean worktree → Allow even if its branch is unmerged (ruling 2026-12-04: `worktree remove` keeps the branch, so nothing is lost; current `worktree_class` in facts/git_unmerged.rs is correct); dirty / untracked non-ignored / undeterminable → Ask (fail-closed). `git branch -D` of an unmerged branch stays Ask. Cleanup: remove merged, clean worktrees and `git branch -d` their branches; inspect first (dirty/unmerged stay). Related: [[worktree-always-merge-then-delete]], [[askrules-own-worktree-container-ruling]].

### zsh-equals-shell-scoped-and-b5-python

- source memory file: `zsh-equals-shell-scoped-and-b5-python.md`
- description: User rulings 2026-11-18 — zsh =word expansion only where the shell is zsh/undetermined; S4 makes `python3 x.py` Undetermined (B.5 wins over ruling 15)
- enforcing rule/test (cited in text): see `crates/blastguard/rules/` and `crates/blastguard/tests/` (not individually cited in the original note)

1. `=word` (zsh equals expansion) is expanded only in the Bash tool's own layer (zsh 5.9, `equals` on) and in `zsh -c`. In `bash -c` it is NOT expanded (literal command name, so no false positive). `sh -c` resolves to the expanding (strict) side, because macOS /private/var/select/sh can point at zsh (this machine: /bin/bash, measured 2026-11-18).
2. SUBSET.md conflict (B.5 "interpreter running a program file → Undetermined" vs python row "legacy readings until S5, ruling 15"): B.5 wins. From S4 on, `python3 x.py` is Undetermined (main Ask / subagent Deny); the quarantine plugin later returns recorded-safe files to Allow.

3. S4 rulings (2026-11-18, all recommended options): S4 lands as a standalone B.5 layer (readings.rs) without waiting for S3's judge or M1/effectscope; legacy only raises. Ruling 17 direct exec: binaries under system/PATH dirs (/bin, /usr/bin, /opt/homebrew/bin…) are judged by basename; project paths (./target/debug/x, .venv/bin/pytest) are Undetermined. `python3 -m` and a .py written in the same command stay Undetermined until S5. #1830 (git apply patch read as shell, nothing run) is NOT closed in S4 — goes to S6. perl/ruby/node -e and stdin are in S4 (Undetermined). #1735/#1766 REDs are redefined as "same verdict as the program alone, reason names the program". `sh x.sh` / bodies run by sh use the zsh =word reading like sh -c. A body written in the same command is judged only when the write and run are joined by `&&`; `;`/newline → Undetermined (spec T-P0-4 to be corrected).

4. Ruling (b) wiring (relayed by harness-5a, 2026-11-18): Undetermined→Ask only for Table B row commands; a whole-line analyze Undetermined (syntax outside the subset) gives no opinion → legacy verdict. B.5 shapes decided Undetermined (direct exec, python3 x.py…) are Ask from the B.5 layer itself — distinct from a parse failure. For a Known recursive `-c` verdict, legacy is dropped only for the inner Table B rows (git push/osascript etc. stay legacy) — this part is harness-5a's INTERPRETATION, not ruling text; confirm with the user before relying on it.

5. S4 follow-up rulings (2026-11-18): an interpreter fed by a process substitution / pipe whose content is literal (`bash <(echo hi)`, `printf '%s' "x" | node`, `node <(echo …)`) is judged recursively like stdin Literal (benign → Allow); `python3 x.py` / `./x` in scratch stay Ask (re-anchor). A bare `sh`/`bash` reading the inherited stdin (Bash tool stdin is empty) → B.5 gives no opinion (legacy decides). Before merging S4, measure the downstream effect on condukt verify / gate_exec / specguard check commands (`detect().hardened()` makes them Deny in subagents).

6. S4 downstream rulings (2026-11-18): a program file that is git-tracked and unmodified both in the work tree and within the command (reviewed code) → B.5 no opinion (legacy decides); `python3 -m pytest` is not covered (stays Ask); git undeterminable → Undetermined. `bash <&'$fd'` (program from an fd) → Ask, re-anchor corpus twin #1791. `bash -n` / `sh -n` (noexec) → B.5 no opinion (FP fix, RED first).
7. T1 design calls ratified as implemented in b5.rs (2026-11-19). Injection vars: PATH, ENV, IFS, PS4, SHELLOPTS, and PYTHON*/NODE*/PERL*/RUBY*/BASH*/LD_*/DYLD_*; any one set on the line voids T1. READ_ONLY/NAMED_WRITERS sets, with unknown commands counted as writers. perl/ruby/node get T1 only when the file is the first argument. Fix FPs from these rules when they appear, RED first.

**Why:** the user chose the recommended options when asked on 2026-11-18. A false positive in `bash -c` is a bug, and an undetermined inner shell stays on the strict side.
**How to apply:** S4 (owned by this session, split with harness-5a) implements 2. Item 1 belongs to the `=cmd` fix on fix/bg-zsh-equals-20261118. See [[script-quarantine-plugin]], [[blastguard-ast-structural-direction]].

SUPERSEDED IN PART 2026-11-30: user ruling 「zshでは危険だがbashでは安全ならすべてDeny」 — a construct that is dangerous under zsh but safe under bash is Deny everywhere (no shell-scope modelling): `=word` at a write/delete target or command word, zsh glob qualifiers, `>!`, etc. → Deny "rewrite literal", including inside `bash -c`. See [[blastguard-d1-discard-functions-rules-only]].

### credential-helper-local-set-deny

- source: AskUserQuestion in session efe84509, 2026-12-19 (backlog cd8e9b98)
- description: every repo-local write of `credential.*helper` through `git config` is non-allow, whatever the value; `--global`/`--system` keep the 2026-11-07 known-safe list
- enforcing rule/test: rule `git-credential-config-deny` (`crates/blastguard/src/detect/git/credential_config.rs`), `crates/blastguard/tests/backlog_20261219_credential_helper_set_local.rs`

User ruling 2026-12-19 (chosen option, verbatim): 「repo-local の set を全部止める」 — asked because a set of the repo-local credential helper, even to a known-safe value (`store`, `osxkeychain`), replaces fde's push-grant helper (docs/specs/push-grant.md §3b-1), while the 2026-11-07 "Allow known-safe values" ruling allowed such sets.

**Why:** observed 2026-12-19 that `git config credential.helper foo` / `'!evil'` were Allow; any replacement drops the push-grant helper, the same hazard as `--unset` (39e48b05).
**How to apply:** narrows the 2026-11-07 known-safe list for credential.helper to `--global`/`--system` scope only. `git -c credential.helper=...` was not part of the question; it stays an open hole (not decided).

UPDATE 2026-12-19: `git -c credential[.<url>].helper=<any>` asked separately; user chose 「止める」 (backlog 564ec877, blastguard 0.2.1700, `crates/blastguard/tests/backlog_20261219_git_c_credential_helper.rs`).

### crontab-at-stay-allow

- enforcing rule/test: `docs/specs/blastguard-policy.md` §2 (harm list is enumerated; crontab / at are absent); `crates/blastguard/tests/b2_function_heredoc_repin_20261219.rs` (red_h1 / red_h3 to be re-pinned to Allow)

User ruling 2026-12-19 (chosen option, verbatim): 「Allow のまま」 — asked because the 5e4c12cc triage agent classified writes of the user crontab (`crontab -`, `crontab file`; 53 commands) and `at now` (1 command) as "may harm the system" and filed ce12dbf8 / be32dc37 as fail-open, while policy §2 says 「列挙。ここに無いものは害ではない」 and the 2026-12-08 mission says resolve more, never guard more.

**Why:** crontab / at are not in the enumerated harm list; denying them would add a new guard class, which needs a ruling, and the user declined.
**How to apply:** crontab / at (and the same shapes behind functions or heredocs) stay Allow. ce12dbf8 / be32dc37 cancelled. Adding user-level persistence (cron, at, launchd) to the denylist needs a new explicit ruling.

### literal-feeder-and-command-brace-stay-deny

- enforcing rule/test: `docs/specs/blastguard-policy.md` §(b) (line 39, 53); `crates/blastguard/src/detect/complex.rs` (bare sink reads stdin -> undetermined); re-anchored pins in `backlog_20261114_brace_group_feeder_piped_to_bash_fp.rs`, `backlog_20261120_unquoted_echo_feeder_piped_to_bash_fp.rs`, `backlog_20261128_detector_brace_command_position_system_harm.rs`, `brace_group_guard_20261113.rs` (b3)

User ruling 2026-12-20 (two AskUserQuestion answers, chosen option verbatim both times): 「Deny のまま (推奨)」 — asked because the 4c9b5b32 item 37 triage found the spec self-contradictory: policy.md:39/:53 list `… | bash` feeding as Deny (「何を実行するか決まらないもの」) while policy.md:108 said `echo LIT | sh` is judged as the program it feeds; and policy.md:232 said an unexpanded brace is Deny only when its value is determined to reach §2, while the 2026-12-08 ruling refuses unquoted brace expansion.

**Why:** the behaviour since the 2026-12-11 root fix (38c089dec) is Deny for both; the user kept it.
**How to apply:** a determined harmless literal piped into a bare shell sink (`echo 'echo hi' | bash`, `{ echo a; echo b; } | bash`, also behind `( … )`) stays Deny 「[実行内容が決まらない]」; a command-position brace expansion (`{echo,hi}`) stays Deny. policy.md:108 and :232 were corrected to match. Changing either back to Allow needs a new explicit ruling.

User ruling 2026-12-23 (AskUserQuestion, choice verbatim): 「対象が決まらない再帰削除だけ Deny (推奨)」 — asked because review 43c6 N2 showed `curl x | xargs rm -rf` printed nothing (the mission filter, ruling 2026-12-08, resolves every non-KEEP Ask/Deny to Allow).

**Context:** xargs feed undetermined + recursive remover → Deny; overrides the 2026-12-08 mission Allow for this case only. The mission filter stays; no Ask and no general "never empty" guard.
**How to apply:** `src/mission.rs` `undetermined_recursive_xargs` (add-only Deny after the filter): piped `xargs rm -r/-R/--recursive/-rf` whose producer is not a literal echo/printf or a find over literal paths. Determined feeds stay as the filter decides. Spec: docs/specs/blastguard-policy.md section 7 item 6.
**SUPERSEDED in part (2026-12-23, backlog 74af2ff8):** the "find over literal paths" carve-out above no longer holds for recursive consumers; see the next ruling.

User ruling 2026-12-23 (AskUserQuestion, "74af2ff8: blastguard は `find . | xargs rm -rf` を止めるべきですか？", answer verbatim): 「Deny にする (推奨)」 — option text: 「パイプで入ってくる対象は決まらないので、2026-12-23 の『対象が決まらない再帰削除だけ Deny』に揃える。」

**Context:** supersedes the find carve-out of the ruling above for recursive consumers only. The files a `find` prints are decided by the filesystem, so the target of a recursive remover fed by `find` is undetermined.
**How to apply:** `src/mission.rs` `feed_is_determined`: only a literal echo/printf is a determined feed for `undetermined_recursive_xargs`; `find … | xargs rm -rf` / `-I{} rm -rf {}` is Deny. Unchanged: non-recursive consumers (`find … | xargs rm -f`), `find -delete`, `xargs rm -f < list`, `xargs grep|echo`, `rm -rf build`. Spec: docs/specs/blastguard-policy.md section 7 item 6.

User ruling 2026-12-28 (AskUserQuestion, choices verbatim): 7b286075 / 94e1d445 → 「緩和を subset に絞る (Recommended)」; a89deeca → 「凍結として cancel (Recommended)」.

**Context:** the 34 (c_procsub_static_resolution_adversarial_20261120) + 36 (scope_redirect_relaxation_boundaries_20261108) long-red tests are system-harm fail-opens (/etc/hosts writable via an Allow). Per-shape fixes were stopped (2026-11-17 subset ruling, 2026-12-12 freeze).
**How to apply:** an Allow-producing relaxation (procsub/pipe static resolution, redirect scope relaxation) applies only when the whole construct evaluates inside the AST supported subset; anything else is Undetermined (main Ask / subagent Deny). No new per-shape rules. a89deeca (non-harm FP) was cancelled as frozen.

User rulings 2026-12-28 follow-up (AskUserQuestion, choices verbatim), after commit a3815e4a4 narrowed the procsub relaxation:
- 14 existing Allow pins now outside the subset → 「pin を not Allow に付け替え (Recommended)」 (no widening of `resolution_fixed`).
- c_procsub leftovers (ctl_pipe_echo_cat_bash, dc_pipe_and_procsub_same_decision, nest_bash_with_file_arg, mid_python_path) → 「裁定に合わせて付け替え (Recommended)」: re-anchor to the 2026-12-20 ruling; mid_python_path (needs a per-shape mechanism) stays frozen in backlog.
- 94e1d445 → 「裁定で不要として閉じる (Recommended)」.
- Undetermined procsub program → 「両方 Deny のまま (Recommended)」: Deny in main and subagent (same as the pipe form).

**Correction:** the earlier 2026-12-28 entry called 94e1d445 a system-harm fail-open ("/etc/hosts writable"). That was wrong: its 36 tests assert refusal of writes into another repo's tracked file, a decision removed by the 2026-12-08 ruling; `/etc/hosts` writes were checked to be Deny. Also, the earlier "main Ask / subagent Deny" wording is superseded by the last bullet for this relaxation.
