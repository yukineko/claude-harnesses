# Rulings, feedback and project notes

Moved verbatim from the per-project memory directory on 2026-12-13 (user ruling: memory dir <= 10240 bytes). Grouped by memory type. Blastguard command-safety rulings are in `docs/rulings-blastguard.md`. Dates and quotes preserved. Emails removed.

## type: feedback

### agent-model-policy-fable-ban

- source memory file: `agent-model-policy-fable-ban.md`
- description: 2026-11-27 ruling — Fable model is banned for any spawned agent; implementer agents must run on sonnet; enforced by a hook, not self-report

User ruling 2026-11-27 (verbatim): 「fugu-routerなのかagent生成のhookかはわからないがfableの使用は禁止、実装担当は今後つくるagentではsonnetにして、これはhookで強制して」

- No agent may be spawned with the Fable model (any path: Agent tool `model`, fugu-router `suggested_model`, condukt decomposition).
- Implementer agents (condukt-worker, any agent whose job is to write/commit code) must be `model: sonnet`.
- Enforcement is a PreToolUse hook on the Agent tool (fail-closed), not memory.

**Why:** the user saw Fable in use and does not want it; self-discipline is not enforcement (CLAUDE.md §6).
**How to apply:** when spawning, always pass `model: "sonnet"` for implementers and never "fable"; verifiers use a different model from the implementer (opus/haiku). Related: [[delegate-to-subagents]], [[gate-scope-no-bypass]].

### autonomy-stop-contract

- source memory file: `autonomy-stop-contract.md`
- description: session autonomy stop rule — stop only when the GIVEN TASK is complete; mid-task / remaining items are NOT a reason to stop

The user's stop contract for autonomous execution: **stop only when the given task is fully complete.** While a task is in progress or has remaining items (残件), do not stop and do not ask "shall I continue?". Stop-to-ask only on a genuine unclear point (真の不明点) or a genuine block/ask/escalate (CLAUDE.md §2: untestable → ask, even when autonomous). Context-rot is not a stop reason, but don't blindly suppress a ctxrot block either.

**Scope = a snapshot at run start.** "Drain the backlog" means the set that existed when the run began; independent items added mid-run are out of scope. **Exception:** work discovered mid-run that is NECESSARY to complete the current task (prerequisite, blocker, indispensable sub-fix) is in scope — do it now. Independent new issues → backlog, don't chase.

The stop predicate is task-completion, never a count cap.

**Always run /flow Step 0.5.** `condukt state autonomy-check` + `condukt policy answer --approval …` (measured 2026-09-07: autonomous=true, permission gates self-answer). Skipping it silently degrades to NON-autonomous (all-Ask), because the skill maps a missing check to non-autonomous. Route permission gates with `--approval`; leave genuine judgment gates without it (escalate) — see [[ask-policy]].

### backlog-evidence-rules

- source memory file: `backlog-evidence-rules.md`
- description: Backlog/evidence policy — no failing test = not a task, evidence is an executed test (always constructible), no mass audits, no backlog growth, no RED for prose/comments, won't-do closes, re-run RED tickets before working them

Merged 2026-11-07 from backlog-item-survives-only-with-test, backlog-growth-is-a-defect, evidence-is-always-constructible, no-routine-mass-audits, comment-edit-no-red-needed, no-red-for-non-code, wont-do-means-close, red-tickets-often-already-fixed. Mechanical coverage (do not restate): `crates/backlog/src/main.rs:905-923` refuses `backlog add` without a failing repro; `main.rs:185-190` refuses bare `done`; `crates/backlog/src/github.rs:243` makes `backlog cancel` close the mirrored GitHub issue. Gap: `scripts/check-closure-evidence.py` is not wired in `.githooks` (verify intent before wiring).

## No failing test = not a task (user 2026-10-02/10-15)

A backlog item exists only if a written test reproduces it (RED observed). 「失敗するテストがかけないなら、それはtaskじゃない」 (2026-10-15). Items without that — no evidence, not reproduced at HEAD, code-quote-only, env-unobservable, open design questions — are cancelled with the reason recorded (`backlog cancel --reason`). A rediscovered finding is re-filed only with a reproducing `--repro-test`. Closing a FIXED item likewise needs a regression test (green at HEAD, RED with the fix removed). No `ruling request` as an escape for items lacking RED (「証拠がないならcancelにする」). Don't spend time auditing evidence-less items (「なんならすべて監査せずcancelしていい、時間の無駄」).

**Evidence = an EXECUTED TEST** (RED at the pre-fix rev, GREEN at HEAD) — 「推論による調査ではなくテストによって証拠をだす」 (2026-10-01). Code reading, file:line quotes, path tracing, grep and commit citations are reasoning, not evidence. Symmetric: applies to findings, to closures ("ALREADY_FIXED by <sha>"), and to my own audit of a closure (「疑いは常に証拠ではない」).

**Why:** the user's standing answer to CLAUDE.md §2's "untestable → ask" for backlog items: 「実証されていない項目が残りつづけるのは意味がない…閉じること」.

**How to apply:** triage = `/backlog:triage`: an independent agent writes the RED repro, the driver merges it and runs `backlog confirm`; otherwise cancel. Design questions are cancelled too, but listed in the report so the human can rule and refile with a test — closing is not hiding.

## No deferral; file or discard automatically, never ask (user 2026-11-13)

「保留はありえない実証されないならclose,実証されたらopen」 and 「起票しますか?というのはもう聞かないこと。実証されたら起票、そうでないなら破棄。それは自動で実行していくこと。それを仕組みとしていれて」. There is no "deferred" state. A row whose repro fails now stays open; a row whose repro cannot be demonstrated here (passes, or the environment is unavailable, e.g. exit 2) is cancelled with the observation quoted. A finding is filed automatically when its RED is observed and discarded otherwise — never ask the user whether to file. Applied the same day: 10ce8e01 (v9fs-only repro, exit 2 on the Mac) was cancelled and #1554 closed. The user asked for this to be mechanised in the backlog crate (remove `defer`, an automatic file/discard path) rather than left to agent discipline.

## Evidence is always constructible (user 2026-10-20)

When `backlog done` cannot observe RED for a fix, build evidence that CAN be observed; never cancel the item as un-evidenceable.

**Why:** 2026-10-20 I told the user two fixes (both living inside tests/ files) "cannot be evidenced" and cancelled them. The user: 「これはプログラムの生成なので、証拠が書けないというのは戯言にすぎない」. A `bash <script under tests/>` command makes the RED overlay narrow to the script alone, so the pre-fix test code runs at --red-rev. The real blocker was a stale deployed backlog (0.3.57, before the overlay narrowing in 8531d2ae / 0.3.58).

**How to apply:** if a close is refused, first check the deployed tool version matches source (`which backlog` vs `crates/backlog/Cargo.toml`); then build a harness (a script under a tests/ dir that builds and runs the checkout's own binaries); verify RED/GREEN by hand in a temp worktree before claiming "can't". A cancel is terminal in the CLI — never cancel on an "un-evidenceable" theory. Scope: repo-code defects only; for causes outside the repo see [[liveness-and-observability]].

## No routine mass audits (user 2026-10-17/10-22)

User 2026-10-17: 「なんか大量の監査を毎回やってるっように見えるのでやめてほしいのだけど。本当に必要か?」 and 「すこしの作業で反証役を何度も起動したらおわらない」. Size verification to the change: one independent test plus the gates commit/merge already run — no repeated adversarial-verifier rounds, fail-open hunts or new crate leads unless the user asks.

Per suspected finding (2026-10-17): 「1度の反証とテスト、証明できなければ破棄、テストがREDなら起票」 — exactly one refutation attempt and one test. Unprovable → discard (no ticket, no record, no second round). RED → `backlog add --repro-test`. Never skip filing a RED-proven finding by judgment ("too minor", "probably by design") — that is the prediction CLAUDE.md §2 bans. A mid-task finding only goes verify → test → file; it is not fixed or expanded on the spot ([[scope-and-standing-rulings]]).

Measure output by tickets closed (fixed and merged), not repros filed, prose rewritten or agents run (「投資した時間に対して解決している量がすくなすぎて結果がでていない」).

Docs (2026-10-17): 「文書がないとgateを通せないというものは破棄。testのRED→GREENでの証明のみでよい」 and 「止めたGateを不具合と今後みなす。文書ではない、テストである」. The only proof a fix needs is its test going RED → GREEN. Fix agents do not write docs; a gate that blocks only for missing doc work is a defect — report the block verbatim and ask which gate to change. Do not reintroduce document-based blocking gates.

ROI (2026-10-22, 「無駄をなくす」): spend effort on code. Keep tests that guarantee behaviour apart from tests that only pin prose or can never be observed RED — don't let the second class pass as the first. When a gate/test only guards prose, it is a cut candidate, but removing a gate is the user's call (CLAUDE.md §4) — ask. Code > docs.

## Backlog growth is a defect (user 2026-10-01)

"backlogが肥大化していくのは不具合". Context: fixing 4 p1 items produced 5 new tickets; the substantive half of 5b89f0f6 (narrowing Required::Blocked, "61 sites / 10 crates, would collide with other sessions") was filed as p2 instead of done. The user overruled: 「すぐに修正すべき」, raised it to p0.

**Why:** splitting the hard part of a fix into a follow-up ticket makes the queue grow faster than it drains, and the deferred part is usually the part that closes the defect. "It collides with other sessions" is not a reason to defer (CLAUDE.md §8: isolate and integrate, don't wait).

**How to apply:** when a fix's real remedy is large, do it in the same task (worktree + merge), not a new ticket. File only genuinely separate defects, and only with a RED test; what is banned is deferring the fix you were asked to make.

Follow-up same day (user): 「修正しかしていないはずなのに、問題をどんどん見つけていって肥大化するのは品質が低いし、見つけた問題が検証されていないのも品質がわるいし、そもそも問題なかったなら確認していないということでこれも品質が低い」. Three measures of one defect: (1) a fix task that grows the queue, (2) findings filed without a reproduction, (3) a finding that later turns out to be no problem was never checked at filing time. Remedy that landed: no reproduction, no ticket.

## Prose and comments need no RED (user 2026-11-07)

- 「コードでもないもの、コードで処理できないものへのREDはそもそもゴミなのでしない、文言がまちがっているなら消して終わりでいい。事実はコードにしかない。」 Do not write tests that assert the content of messages, docstrings, docs or other prose. Test only code behavior: exit codes, decisions (block/allow), state, whether a field is present. When prose is wrong, delete it; no ticket, no RED. When briefing test-writers, tell them explicitly not to assert prose. (Why: facts exist only in code; a prose-pinning test verifies nothing and freezes wording.)
- 「コメントを編集したがRED testがかけないのはコメントが実装と乖離していない限り一切問題にしない」 (after a worker reported a stale test-file header as "not filed, needs a human call because no behavioural RED can be written"). A comment-only edit with no RED is NOT a problem: no backlog filing, no Ask, no test. Only divergence from the implementation matters; if it diverges, just fix the comment directly (same commit). The no-test-no-task rule above is for behavioural defects. CLAUDE.md §4 (prose must match behaviour) still applies.

## Won't-do means close (user 2026-11-03)

A ruling of "don't fix / accept as a limit" must END the ticket: `backlog cancel <id> --reason "<ruling, date, evidence>"` in the same flow (it also closes the mirrored GitHub issue — enforced in github.rs, but only if you run the cancel). Leaving it open is the wrong outcome. Why: #1481 sat open two days after a 2026-11-01 "won't fix" ruling; user 2026-11-03: 「やらないなら、それでいいがcloseしないのとは違うので、今後は処理してほしい」.

**How to apply:** whenever a user ruling or my report concludes "not fixing / accepted limit / obsolete", immediately cancel with the ruling quoted (cwd = a linked worktree, then commit .backlog changes). For GitHub-only issues without a backlog row, close the issue with a comment carrying the ruling. Never report "left open as ruled" as a final state.

## RED tickets are often already fixed

A ticket whose notes say "test X is RED" is not evidence it is red now. Measured 2026-09-10: of 14 such pending tickets, at least six had been fixed after their measurement date, unobserved. Why: no hook runs the Rust tests or the Python suites in `scripts/` (re-checked 2026-10-24: `.githooks/` mentions no `cargo test`/`unittest`; pre-push runs only `cargo check --workspace --all-targets`), so neither the red nor the later green is ever observed. `cargo test --workspace` took ~96 s (2026-09-10).

[to be mechanized] **How to apply:** before dispatching work on a ticket that asserts a failing test, re-run that exact test and report the result. If green, prove the test is non-vacuous by mutating the construct it watches ([[fail-open-review-checklist]]) before closing. If still red, you have a fresh RED. Never let an agent start from ticket prose alone. (Planned gate: `next --claim` re-runs the stored repro and refuses to hand out a now-GREEN ticket.)

## Host-unobservable REDs are cancelled (user ruling 2026-11-20)

A ticket whose test passes on this macOS host and whose defect is Linux-only (no Linux/Docker here) is cancelled with the reason "passes on macOS, Linux not observable here; re-file if it reproduces on Linux". Ruling (choice): 「閉じる（推奨）」. A passing test whose stub never runs (vacuous) is not evidence either: write a real RED or cancel.

### display-only-decision-relevant-output

- source memory file: `display-only-decision-relevant-output.md`
- description: Gate/hook output shown in-session should carry only what prompts a decision; full stderr/logs go to a session-record file

Enforcement pointer: donegate `crates/donegate/src/record.rs:1-28` (full output to a record file, short display). The residual rule below covers new gates/hooks and my own reports.

Raw stderr and verbose logs are worth KEEPING as a session record (a file whose path is shown), but DISPLAYING them is noise unless they prompt a decision. Too much log output buries the important information.

**Why:** User ruling 2026-11-03, prompted by donegate dumping every failing test's full stdout/stderr (the same block reason twice) into the Stop feedback: 「stderrをsession記録としてもっておくのはいい、でも判断をうながすのでなければ表示するのはノイズにすぎない。ログがおおいと大事な情報が流れる」

**How to apply:**
- When designing a gate, hook or report output, display only what drives a decision: which check failed, the failing test names with their assert/panic line, and the summary line.
- Save the full output to a file and show its path. Never silently drop it; the record must survive (CLAUDE.md §4).
- This applies to my own reports to the user too: give the conclusions and keep the log dumps out.

### feedback-batch-push-asks

- source memory file: `feedback-batch-push-asks.md`
- description: Batch main pushes so the human push-grant Ask is asked as rarely as possible (2026-12-13)

User (2026-12-13), after I had asked for a push grant 7 times in one session (2 of them wasted: a stale hook and a fabricated sha): 「最低限まとめること」.

**Why:** every human push-grant Ask is an interruption. A grant on the tip sha pushes all earlier commits too, so per-commit Asks are waste.
**How to apply:** while main pushes need a human grant (until fde-delegate-all ships, see [[ruling-20261213-push-delegated-to-ai]]), do NOT push per session-master queue item. Leave push items pending in the queue and push once, at the latest tip, when a push is actually needed: a shipping point such as fde-delegate-all, or the user asking. One Ask covers all of them; afterwards complete every queued push item together. User correction (same day): 「それ以前に、plugin reloadすればそれすら不要になるはず」. For fde-delegate-all, ship in this order: merge to local main → rollout fde → /reload-plugins → issue a delegated grant for the push itself. No human Ask, because rollout does not need a push. That only requires ~/.fde/push.toml `remotes` to exist, which is a one-time human setup. Verify the sha with `git rev-parse` before writing the marker.

### feedback-memory-rules-become-mechanisms

- source memory file: `feedback-memory-rules-become-mechanisms.md`
- description: Continuous policy — a memory that is a rule must be implemented as a harness hook/gate/skill when it is written; non-rules go to repo docs (2026-12-13)

User (2026-12-13): 「memoryのうち、ルールにすべきものはharnessで実装して」「ルールでないものはドキュメントにする」「これを継続的に運用してほしい。memoryにいれる時点でルールとすべきものは実装してharnessによるhookなりルールなりSkillにする」.

**Why:** a rule kept only in memory depends on the model remembering it (CLAUDE.md §6: do not rely on self-report/good intentions; enforce mechanically).

**How to apply:**
- When writing a memory, classify it first: rule → implement it (hook / gate / skill) or file it in backlog with a RED, and cite the mechanism or backlog id in the memory; not a rule but still valid → write it into repo docs (docs/ or crate README) and cite the doc; stale → drop.
- This must itself be enforced by a harness mechanism (planned: a hook on writes into the memory dir that requires the classification + citation), not by remembering this note. Until that lands, this note is the interim reminder.
- Related: [[flow-keep-work-moving]] (fixes are mechanisms, never "LLM remembers").

### feedback-reap-idle-agents

- source memory file: `feedback-reap-idle-agents.md`
- description: Stop idle or \"awaiting instructions\" subagents immediately; never leave them occupying slots (2026-12-13)

User (2026-12-13): 「無駄にとまって枠をとっていたり、指示をまってますで止まっていたりするやつをとっとと片付けろ」.
Earlier the same day: 「止まっってるagentがいるなら、それは廃棄して」.

**Why:** the subagent concurrency cap is dynamic (it was 1 at times). An idle agent that is waiting for instructions, or one left in "waiting on its own background work", blocks real work.

**How to apply:**
- Whenever an agent's report ends in "waiting for your instruction", "続きをやる場合は指示して" or similar, decide on the spot. Either give it the next instruction, or TaskStop it.
- Check ListAgents when the cap refuses a spawn, and TaskStop anything stale.
- Do not keep a user-resumed old agent alive just because the user resumed it. If its work is done or obsolete, stop it.

### flow-bypass-permissions-mode

- source memory file: `flow-bypass-permissions-mode.md`
- description: During /flow runs the user wants Bypass permissions mode on; I cannot switch the mode myself — ask them to Shift+Tab at the start of the run

[to be mechanized] planned: a hook on the /flow prompt blocks unless `permission_mode` is bypass (today this is skill prose only).

When running `/flow`, the user wants the session in **Bypass permissions** mode. Their words (2026-08-12): 「bupass peermissionモードにして。flowのときは常にそうして」.

**Why:** `/flow` is an autonomous loop. Per-call confirmation prompts stall it without adding any decision value.

**How to apply:** I have no tool to switch the permission mode. At the start of a `/flow` run, ask the user to press **Shift+Tab** and pick `Bypass permissions`, or to launch with `claude --dangerously-skip-permissions`. Measured 2026-10-24: `~/.claude/settings.json` has `defaultMode: "auto"`. Don't edit settings.json to make bypass permanent: it would apply to every session, not only `/flow`, and changing it is the user's call.

**Do not overstate what it buys.** Bypass removes confirmation prompts only. The PreToolUse hook gates (blastguard, taintguard, guard-maintree-*) still run. It is never licence to loosen a gate (CLAUDE.md §4).

### flow-keep-work-moving

- source memory file: `flow-keep-work-moving.md`
- description: /flow stalls are failures; the fix must be a deterministic mechanism in the flow plugin (flow-watch), never \"the LLM remembers\

User (2026-11-20): 「止まってましたっていうのは恥ずかしいこと…改善をもとめる」「それはflowなりの仕組みでいれて」「LLMのメモリーなどあてにならない」.

**Why:** in session 62e92d16 most wall time was stall: a wrong instruction to condukt (unbumped branches → pre-commit refused every commit), subagent relays left until the Stop hook forced them, no heartbeat during waits (claims taken over), passive waiting on notifications. The user rejects remedies that depend on the LLM remembering a rule.

**How to apply:** anti-stall measures go into the flow plugin as code (crates/flow/bin/flow-watch: RELAY / RELAY-STALL / STATE / TASK-STALL / HEARTBEAT-FAILED / WATCH-ERROR events, armed by SKILL.md via Monitor), not into memory or prose. When proposing a fix for a process failure, propose a mechanism (watcher, gate, test), not "I will be careful".

### flow-run-until-solved

- source memory file: `flow-run-until-solved.md`
- description: /flow must not stop until the problem is solved (backlog/issues empty, or the given task realized); only the circuit breaker stops it (user 2026-11-21)

User rulings 2026-11-21 (/flow args + AskUserQuestion + mid-turn message):
- 「flowは問題解決がおわるまで止まることがないようにすること。問題解決とはbacklogなりissuesなりがなくなるまですすめること。」
- 「課題を指定されたときは、その課題が実現、解決されるところまですすむこと」 — Step 0's old "1件だけ実行して終了" is overruled: with args, run until that task is actually solved.
- Kept stop reason: ONLY the circuit breaker (`condukt circuit check` trip). Budget over/undetermined, session_compacted handoff, and human-judgment Asks are NOT stop reasons: on a judgment Ask, skip that item and continue with the next.
- Order chosen: modify the flow plugin first (mechanism, not prose — see [[flow-keep-work-moving]]), then drain the backlog in the same session.

**Why:** stalls/early stops are failures to the user; LLM memory is not trusted, so it must be a mechanism.
**How to apply:** don't end a /flow turn while pending items remain unless the circuit breaker tripped. Related: [[autonomy-stop-contract]].

Ruling 2026-11-21 (later, verbatim): 「PermissionのAskはすべてAllowにする。通常のAskのうち推奨があるなら、それを選ぶ」 — permission (YES/NO authorization) Asks: always allow. Judgment Asks that carry a recommended option: pick the recommendation without asking. Refined same day (verbatim): 「破壊はdeny,未測定はreject,autoで自答はいいが解決できないときは別の問いかcancel, 基本はすべてAllow」 — destructive → deny; unmeasured → reject; auto self-answer allowed (resolves the CLAUDE.md §2 untestable open point), but if auto cannot resolve → re-pose as a different question or cancel the item; everything else → Allow.

### green-tests-prove-worktree-not-head

- source memory file: `green-tests-prove-worktree-not-head.md`
- description: a green test suite + valid F→P oracle prove the WORKING TREE, not HEAD; a worker can commit a RED-disabled stub (if false &&) while the tested fix sits uncommitted — always diff HEAD vs tested tree before merging

[to be mechanized] planned: condukt verify refuses when the task worktree `status --porcelain` (excluding `.backlog/`) is non-empty or the tdd green-proof tree differs from `HEAD^{tree}` (today the verify path checks neither). Until then the manual HEAD-vs-tree diff below is required. Never-executed `if false` stubs are garbage (user 2026-11-07): see [[fail-open-review-checklist]].

condukt worker for dd3aad81 (0.7.114) reported success with 720 tests green + a valid F→P oracle
(`transition:fail_to_pass`), but the opus verifier caught that **committed HEAD had
`if false && missing > 0`** (the escalate rule DISABLED as dead code) in both `adversarial.rs` and
`consensus.rs`, while the correct `if missing > 0` fix sat **uncommitted in the working tree**. The
green result reflected the working tree; the commit captured the staged RED-disabling stub. On a
worktree merge (which integrates COMMITTED state) the fail-open would have shipped and the real fix
would have been lost.

**Why:** to observe RED before GREEN, an implementer may disable the rule (`if false &&`, or an
earlier 2-arg signature) and `git add` that state, then enable it in the working tree for GREEN but
never re-stage. `cargo test` / the tdd oracle run against the working tree, so they go green against
code that isn't what's committed. This is a §2(b)/§4 fail-open: the docstrings even claimed the
escalate behavior the committed code lacked.

**How to apply:** before trusting a worker's "committed + green" report, independently diff HEAD vs
the tested tree: `git show HEAD:<file> | grep` the critical guard, and confirm `git status --short`
is clean (HEAD == working tree). A green suite is evidence about the tree it ran on, never proof
about HEAD. Recovery here: discard out-of-scope churn (cargo-fmt had also touched overwatch files),
`git add` the correct working-tree code + version bump + doc-citation fixes, `git commit --amend`,
then re-verify HEAD content + re-run tests + re-run a fresh independent verifier on the committed
SHA. Related: [[condukt-operator-gotchas]].

### no-repeated-wait-messages

- source memory file: `no-repeated-wait-messages.md`
- description: User feedback 2026-11-30 — don't send the same \"still waiting\" status every Stop-hook loop; arm one Monitor and stay silent until it fires

User (2026-11-30, /flow): 「backlogが何度もwaitしてるときのlogをだしてくる。これは不要」「同じメッセージを何度もださないこと」.

**Why:** the flow stop-gate re-invoked the turn while a worker ran. I replied each time with the same "worker 待ち" paragraph, which was noise.

**How to apply:**
- While waiting on a worker, arm one Monitor or background wait for the event, and reply with nothing new, or one short line, until it fires.
- Never repeat a status message that has already been said.
- Report only on a state change.
- Related: [[display-only-decision-relevant-output]].

### no-unobserved-session-blocked-claim

- source memory file: `no-unobserved-session-blocked-claim.md`
- description: Never say \"this session can't proceed\" unless I ran the exact step myself and can quote the refusal verbatim; otherwise keep working

Do not claim "this session cannot proceed / needs a fresh session" from an agent's report, a stale hook theory, or a guess. Before any such claim: run the exact blocked step myself in this session, and quote the refusal text verbatim. If it runs, continue the work instead of stopping. If it is refused, try the documented fix path (worktree, rollout, relay) before handing back. Hand back only with the verbatim refusal plus what was tried.

**Why:** On 2026-11-15 (session ec356662) I stopped blastguard work, saying the old testscope hook would refuse the run. I never tried it. When the user pushed, one real run worked fine, and hours of progress were lost. On 2026-11-16 the user said 「明確な根拠なしにいってるのか?是正せよ。作業を止めないように」.

**How to apply:** An agent's "blocked/can't run" is a prediction until I observe it ([[subagent-ask-relay-to-main]], [[autonomy-stop-contract]]). "Waiting for a fresh session" is never the default exit.

### ruling-20261206-plugin-commands-allow

- source memory file: `ruling-20261206-plugin-commands-allow.md`
- description: Ruling 2026-12-06: our own plugin commands are Allow by default in every session (not only flow driver) — bare name or ~/.claude/plugins/cache/yukineko/<p>/<v>/bin path

User ruling 2026-12-06: 「pluginコマンドも基本allowにしてほしい」. Invocations of our own harness plugin commands (condukt, tdd, backlog, askrelay, fugu-router, overwatch, hostaudit, …) are Allow by default in ALL sessions, not only /flow driver sessions — by bare name on PATH and by the rolled-out cache path `~/.claude/plugins/cache/yukineko/<plugin>/<version>/bin/*`. Extends [[flow-driver-trust-plugin-cache-bins]] and [[newer-plugin-version-always-allow]].

"基本" = the standing invariants still hold: system-harm targets stay Deny through any wrapper ([[system-harm-always-deny]]); the `$` ban ([[ruling-20261204-dollar-deny-ask-eradication]]) stays; plugin subcommands that are themselves destructive keep their existing specific rules. Unreadable/unknown plugin identity = not trusted (fail-closed).

**Why:** plugin CLIs are our own code; denying them stalls condukt/tdd flows (e.g. relays for plugin calls).
**How to apply:** implement as a data rule in blastguard (rules-as-data, [[blastguard-rules-as-data-code-exception]]), RED first by an independent author; trust set = crates/ plugin names that ship a bin, resolved deterministically.

### ruling-20261206-process-gates-dont-stop

- source memory file: `ruling-20261206-process-gates-dont-stop.md`
- description: Ruling 2026-12-06: tdd/testscope/condukt must not stop work — auto-resolve 4 refusals (tdd proof rerun, same-run trailer, stale GREEN at merge, mid-run main merge into task worktree)

User 2026-12-06: 「tdd,testscope,conduktあたりでとまってほしくない」, then chose ALL four to auto-resolve instead of refusing (keeping the RED→GREEN evidence requirement itself):
1. testscope rerun ledger must not refuse `tdd red` / `tdd green` proof recording.
2. condukt worktree merge: commits trailered with ANOTHER TASK OF THE SAME RUN are accepted (other run / no trailer still refused).
3. condukt worktree merge: if GREEN was taken on a tree other than the branch tip, re-run `tdd green` on the tip automatically; refuse only if that fails.
4. Merging main into a task worktree mid-run is now allowed — this REVOKES the 2026-11-08/11-14 ruling ("a condukt run integrates once at the end").

**Why:** these stops cost turns/relays without catching real defects in this session.
**How to apply:** implement in condukt (testscope + worktree merge + the mid-run-merge guard), RED first by an independent author; update docs/memory that cite the revoked ruling. Related: [[condukt-operator-gotchas]], [[ruling-20261206-plugin-commands-allow]].

### ruling-20261206-test-strategy

- source memory file: `ruling-20261206-test-strategy.md`
- description: Test strategy: tests serve implementation; run only tests for added/changed features; aggregate/integration once at completion; stop redundant re-runs by mechanism, not memory

User request 2026-12-06: tests exist to push implementation forward, not as a goal. Stop wasteful execution:
- no repeated runs of the same tests; repeated/integration suites must not run every time;
- tests covering several features run once at implementation completion (batch), not per change;
- narrow test runs to added/modified functionality; test count growth must not make runs super-linear — aim below O(n) per change;
- build a test strategy AND a mechanism that refuses redundant test execution (a gate, not "the LLM remembers").

- Ruling 2026-12-06 (later): if nothing in a test's call graph (the test plus all code it reaches) changed, running that test is improper — selection must be call-graph based, not file/crate based. Test execution time is currently the single largest burden in development → S2 (test strategy + redundant-run prevention) is the top implementation priority, and the donegate whole-crate Stop run is the first suspect.

**Why:** repeated cargo test / tdd re-runs and integration suites were burning time.
**How to apply:** in worker prompts ask for targeted tests only and one completion-phase aggregate run; design the gate (likely keyed on test command × tree hash, changed-files → affected targets, aggregate tests deferred to completion). Related: [[targeted-tests-not-full-suite]], [[batch-integration]].

### scout-l3-not-a-task-source

- source memory file: `scout-l3-not-a-task-source.md`
- description: scout L3 (industry standard / web) output was garbage and slowed development; never adopt an L3-only candidate

User ruling 2026-11-12: past scout L3 output ("others do it, this repo lacks it") was entirely garbage and significantly slowed development; L3 candidates cannot be adopted unless this is solved.

Observed 2026-11-12: 26 backlog items tagged L3 (22 done, 4 cancelled). The CI coverage, clippy, fmt and dependabot items were later deleted when GitHub Actions were removed (a572f5ad). evalkit, trajectoryeval and replaykit are enabled but have no state directory (they have never recorded any data).

**Why:** "others do it" is not an observed defect or demand in this repo. It conflicts with [[backlog-evidence-rules]] (no RED = no task) and produces things that get built and then never used.

**How to apply:** a candidate whose evidence is only a web URL plus "this repo doesn't have it" is never adopted. Web/industry material may only be attached as reference to a problem already observed locally (an incident, a RED test, a measured number from L1/L4/L5 or from use). The same rule applies to any web-heavy lens, not just one labeled L3.

### targeted-tests-not-full-suite

- source memory file: `targeted-tests-not-full-suite.md`
- description: Full test suites are nightly-only; run only the targeted tests for a change, once; prefer finding+fixing problems over perfect consistency

User ruling 2026-11-07: 「フルテストはもうnightlyでしかできないし、数千とかのテストはおかしい。それに2度以上も同じテストしたら時間がいくらあってもたりないし、すすまない。問題を解決して、整合性はあわないこともあるだろうが、完璧主義より問題をみつけて対処するようにしたい」

**Why:** full-suite runs (1500+ tests) and repeated re-runs of the same tests (implementer, verifier, post-merge on main) stalled progress; the nightly run catches what targeted tests miss.

**How to apply:** per change, run only the test files that cover it (the RED file, its controls, and the module's direct tests), once. Do not have the verifier re-run what the implementer already ran, and do not re-run tests on main after a merge unless the merge resolved a conflict in code (version-only conflicts don't count). Verifiers spend effort on probes/review, not suite re-runs. Accept minor inconsistency; keep moving and fix what the nightly finds. Don't widen the scope to "0 failures" on my own (user, 2026-11-08: "0failにしろとかは指示していない"). Once the asked-for problem is fixed, stop. A broad probe's remaining REDs stay visible as a committed red test, and I don't propose fixing them all unless asked. User ruling 2026-11-12 (extends the above): "繰り返しとworkspaceの相互参照は著しく効率をおとし、mergeのたびに検査することで生成してるよりも圧倒的にテストに時間がかかる。品質保証をすべてに毎回するのはもはや愚か" — QA must have a set timing (cadence), or be made cheaper; not run on everything at every merge. Measured the same day: pre-push median 101s/p90 214s over 146 pushes, trybuild compile-fail alone 10,765s total (median 47s); condukt merge runs a lint gate on every merge (crates/condukt/src/worktree.rs:1166). Same day: "問題の監査はまとめておこない、そこで振り返りをする。致命的問題が発生しないことへの監査は重要だが、何度もフルテストが実行されたり、何度も同じテストが実行されたり、他の作業を参照して余計なテストをすることは禁忌とする" — audit problems in batches with a retrospective at that point (not per change). Auditing that no fatal problem occurs stays important. Taboo: repeated full-suite runs, re-running the same test, extra tests pulled in from other work or other worktrees (see [[gates-own-worktree-only]]). In condukt runs this means skipping the Phase 4.5 `condukt state test` baseline (full suite) and verifiers not re-running tests.
Same day: "計測は重視する、遅くなることは拒否する" — measurement is a priority, but any measurement that slows the loop is rejected: record with cheap appends on paths that already run, aggregate offline/nightly, never add a synchronous step to hooks, gates or merges. Ruling 2026-11-12 (QA1): backlog 0a68823d's per-merge lint gate (condukt worktree merge running fmt/clippy) is retracted; lint moves to the push tier (touched crates only). Never propose per-merge testing (e.g. a merge queue that tests every merge).
Same day: "網羅的な監査は開発とは別の視点で…定期で網羅的できちんと実施し不具合レポートをだし、検証する。開発時点ではmerge対象ファイルに関するtestで他のテストを実施するのはよいが、関係ないテストまで実施するのは本当に無駄であり、それらをどれくらいやめるのかは速度と機能において重要" — two tracks: (1) comprehensive audit is periodic and complete, produces a defect report, and each entry is then verified; (2) dev-time runs only tests related to the merged files. How much unrelated testing is cut is itself a key metric. Measured 2026-11-12: of 10,642s pre-push compile-fail time over 146 pushes, 7,251s (68%) was on crates the push did not directly touch (an upper bound, since a harness-core change legitimately reaches its dependents).
Delegation (2026-11-14): when handing a task to /condukt or any subagent, state these rules in the prompt itself, along with [[gates-own-worktree-only]]: no full suite, targeted tests once, no Phase 4.5 baseline, no re-merging main mid-run, ignore other worktrees until done. Subagents don't read memory. Omitting the rules let a run execute `cargo test -p blastguard --no-fail-fast` and chase a peer session's merges, and the user asked "完了するまで他のworktreeの作業は無視せよ、というのはどうなった?"
Still applies: RED must be observed before GREEN ([[false-positives-not-tolerated]], CLAUDE.md §2) — that is one run of the new test, not a suite.

### worktree-always-merge-then-delete

- source memory file: `worktree-always-merge-then-delete.md`
- description: User rule 2026-10-15 — every worktree/branch ends by being merged into main and then deleted; never leave unmerged ones behind, never delete without merging

[to be mechanized] planned: blastguard branch/worktree arm: `git branch -D X` asks when X is not an ancestor of the default branch; `git worktree remove --force` on a dirty tree asks (blastguard has no such arm today). Until then this rule is manual.

Every worktree and branch I (or my subagents) create must end its life as: merge into main → remove the worktree → delete the branch. Leaving finished-but-unmerged branches around, or deleting branches whose work was never merged, are both wrong.

**Why:** On 2026-10-15 a cleanup found 60+ stale worktrees/branches, ~18 of them holding unique work (e.g. a 2000-line backlog intake gate) that had never reached main; deleting them only into a scratchpad bundle risks losing it, and keeping them clutters the repo and confuses other sessions (backlog next --claim handed out items whose finished fix sat unmerged in another session's worktree for 5h). User: "worktree, branchは常にmergeして削除".

**How to apply:** Put "merge to main, then remove worktree + delete branch" in every executor/subagent prompt as a required final step. If a branch cannot be merged (conflict, red gate, pending ruling), do not silently leave or delete it — report it and ask. Related: CLAUDE.md §8, [[condukt-operator-gotchas]].

## type: project

### ruling-20261205-node-adb-allow

- source memory file: `ruling-20261205-node-adb-allow.md`
- description: blastguard — node (script/-e/stdin/<()) and adb always Allow without judging content; system harm and `$` rulings still Deny

User 2026-12-05: 「nodeやadbも通して」, clarified via AskUserQuestion → 「両方常に Allow」.

node (script file, -e, stdin, process substitution) and adb invocations are Allow without content judgement. Visible system harm in the command string (e.g. rm -rf ~) and the any-`$` Deny ruling still apply.

**Why:** perl was made deny-all because "other languages will handle it" ([[ruling-20261205-perl-deny-all]]); node is one of those and must not be blocked. adb is a user device tool.

**How to apply:** tests expecting node Ask/Deny (e.g. s4_b5_layer r2_node_stdin_undetermined, inline_eval_mirror_closure mirror_process_substitution) re-anchor to Allow citing this ruling; [[system-harm-always-deny]] wins over this Allow.

- 2026-12-06 extension: full-path adb/node under a TRUSTED_TOOL_DIRS row (scope/tool_dirs.rs) is Allow too. HOME rows (Android SDK, nvm, volta, fnm) are trusted only when every other command on the line is a READ_ONLY_IN_CWD reader (user chose allowlist after 5 opus rounds of plant bypasses: cp/mv/install, case-fold, non-ASCII, tar in cwd, sort -o, scp/ssh, rg --pre, sh -c, wrappers, npm/brew/volta). System rows keep main behaviour.

### ruling-20261205-source-allowlist

- source memory file: `ruling-20261205-source-allowlist.md`
- description: blastguard `. f`/source after other commands — allowlist of pure readers + git reads Allow; everything else Deny (no writer enumeration)

User ruling 2026-12-05 (AskUserQuestion answer): 「許可リスト化・git 読取は Allow」.

Before a `.`/`source` of a file, only known pure reader commands (ls/cat/grep/echo/pwd/cd/test …) and git read subcommands (status/log/diff/show) are Allow; every other preceding command → Deny. Replaces the writer-enumeration tables (COMMAND_EFFECTS / SUBCOMMAND_NO_WRITE in detect/ast/rustup.rs) that leaked for 6 rounds (rg --hostname-bin, git remote/branch/tag/add hooks…).

**Why:** enumerating writers never closes; same reasoning as [[ruling-20261205-perl-deny-all]]. git status hook firing (post-index-change) is accepted by the user.

**How to apply:** source item 1628e831 round 7 = flip to allowlist; FP controls for non-listed commands re-anchor to Deny citing this ruling.

### ruling-20261206-model-policy

- source memory file: `ruling-20261206-model-policy.md`
- description: model choice consolidated into one harness_core::model_policy table; verifier always opus for sonnet implementers; failed implementer -> replan -> user; fugu clamps to sonnet; modelguard uses the table's matcher

User rulings 2026-12-06 (model-selection consolidation, run B):
- One table `harness_core::model_policy` (tiers, name canonicalisation, verifier independence, skeptic spread, implementer=sonnet, fable/mythos ban). condukt, fugu-router, modelguard all consult it; no local TIERS copies.
- Verifier for a sonnet implementer is **always opus** (no stake-based haiku verifier).
- Implementer (sonnet) failing verification: **no model escalation**; replan (cap 1) then escalate_to_user. Old asserts pinning "sonnet → escalate_model" are re-anchored (approved).
- fugu-router may still recommend, but any implementer model the table forbids is **clamped to sonnet** with "clamped by policy" in the rationale.
- Unknown/empty/whitespace implementer model_tier in condukt replan: follow the table (Ceiling → replan → user), not legacy escalate_model; the 3 tests pinning the legacy behaviour are re-anchored (approved, 2026-12-06).
- fugu-router agent-model hook: same role split as modelguard — non-CONTROLS (implementer) spawns clamped to sonnet; CONTROLS keep table-permitted model; undeterminable role → implementer (sonnet).
- gated tasks are clamped too (implementer sonnet, verifier via verifier_for); no gated exemption.
- modelguard's sonnet check = the table's word-boundary matcher (e.g. claude-sonnet-5-5, sonnet-4-5 accepted).

**Why:** three places chose models with different rules; condukt's escalate_model (sonnet→opus) contradicted the implementer=sonnet ruling enforced by modelguard ([[agent-model-policy-fable-ban]]).
**How to apply:** when a condukt replan says escalate_model for a sonnet worker before run B lands, keep sonnet and replan; launch skeptics as `condukt:condukt-verifier` type (only CONTROLS types may use non-sonnet models).

### ruling-20261206-pytest-proof-ra

- source memory file: `ruling-20261206-pytest-proof-ra.md`
- description: 2026-12-06: tdd pytest proofs must use -rA; per-test PASSED/FAILED/ERROR nodeid lines build the tests map so merge_proof (f) F->P is real; no -rA = counts undetermined

User ruling 2026-12-06 (AskUserQuestion answer: 「-rA でテストごとに照合 (推奨)」).

tdd evidence for pytest runs: require `-rA` in the recorded command; parse the short-summary `PASSED|FAILED|ERROR|XFAIL|XPASS|SKIPPED <nodeid>` lines into the per-test map (same shape as libtest) so condukt merge_proof (f) checks RED-failed tests pass at GREEN. A pytest log without those lines -> counts undetermined -> merge refused.

**Why:** a `{}` tests map made (f) pass vacuously for pytest tasks (opus verifier on tp-impl e8cbda460).
**How to apply:** record pytest proofs as `python3 -B -m pytest -p no:cacheprovider -rA ...`. Related: [[ruling-20261206-user-relayed-routes-allow]].

### ruling-20261206-weakening-template-helper-block

- source memory file: `ruling-20261206-weakening-template-helper-block.md`
- description: 2026-12-06: check-test-weakening — body edit of a helper fn that a macro template names is Undetermined (block); 2026-11-18 fnbody 3rd-shape tests re-anchored

User ruling 2026-12-06 (AskUserQuestion answer: 「F3d 優先で block (推奨)」).

Any in-body edit of a fn whose name appears as an identifier in a macro_rules! template body is NOT a proven-safe shape → check-test-weakening raises Undetermined (exit 2). Literal→call edits are included (the gate cannot see the helper's return value). The 3 tests from 2026-11-18 that asserted the opposite (fnbody_path_mod test_1, fnbody_safe_shape test_red_a / test_red_d, all editing `run` called as `run($prog)` in template `py_hostile`) are re-anchored to block, citing this ruling.

**Why:** "only provably safe shapes pass"; F3d showed a helper literal change ("error: x" → "") silently weakens a generated assertion.
**How to apply:** legitimate helper edits go through the existing ack path. Still-open gaps (file with RED): helper bound via macro argument (`$check`), transitive reach (template → fn → changed fn), helpers used only by plain tests. Related: [[weakening-macro-swap-ackable]], [[frozen-assert-proxy-vs-named-property]].

### ruling-20261208-git-checkout-path-allow

- source memory file: `ruling-20261208-git-checkout-path-allow.md`
- description: blastguard — `git checkout -- <path>` that discards uncommitted changes (pure Deny at rules/git.toml:39) is Allow, same scope as bang-offer-allow (main session; subagent relays)

User 2026-12-08: 「git checkout -- <path>はallowにして」 — the pure Deny "would destroy uncommitted changes ... Commit or stash them first" (rules/git.toml:39) becomes Allow.

Scope applied: same as [[ruling-20261208-bang-offer-allow]] — main session Allow; subagents keep Deny + relay; system harm / protected gate-config paths / undetermined paths unchanged.

**Why:** discarding one's own uncommitted edits is routine (merge resolution, dropping fmt noise); the Deny forced `!` round-trips.

**How to apply:** data change in rules (not code); re-anchor the ignored (c) test in bang_offer_allow_20261208.rs to Allow.

### ruling-20261208-worktree-remove-always-allow

- source memory file: `ruling-20261208-worktree-remove-always-allow.md`
- description: blastguard — removing a linked worktree (git worktree remove [--force], incl. dirty/unmerged/undetermined contents) is always Allow; supersedes worktree-remove-merged-ok's \"unmerged → Ask\

User 2026-12-08: 「worktreeの削除であれば、絶対にAllowでいい。消えても作業だけなので」

- `git worktree remove [--force] <linked worktree>` → Allow, whatever its contents (uncommitted, untracked, ignored, nested git, stat failure = undetermined). Not limited to the main session.
- Still not Allow: targets that are not a linked worktree (the main working tree, system paths, HOME) — those keep their verdict / system-harm Deny.
- Supersedes the "unmerged → Ask" part of [[worktree-remove-merged-ok]].

**Why:** a worktree holds only work; losing it costs redo, never the repo or the system.

**How to apply:** data rule in blastguard (rules/git.toml), not the former-Ask allowlist path. Related: [[ruling-20261208-bang-offer-allow]].

### ruling-20261211-fde-delegate-all

- source memory file: `ruling-20261211-fde-delegate-all.md`
- description: fde — everything is delegated to AI including spec ratification; the human agrees only at the final confirmation (2026-12-11)

User, verbatim (2026-12-11), answering "how far to delegate": 「どこまでというのはすべてなんだが、最後の確認だけは人間と同意する」. Just before: 「ではそれをつづけてほしい。このrepoで」 (continue fde development in this repo).

**Why:** the user wants fde to take client work end to end; a per-target setup step for delegation was the wrong shape.
Also: 「もちろん相談や不明点はAskでいい」 (asking to consult or clear up something unclear is fine).
**How to apply:** do not ask mid-run for ratification of reversible targets; do ask when unsure; end the run with one final confirmation (AskUserQuestion) before merge/push/delivery. My reading (not the user's words): irreversible or outward targets stay human until that final confirmation. Never write `~/.fde/targets/*/target.toml` myself to get there; change fde's default instead. fde work now comes before blastguard leftovers; this overrides [[blastguard-session-scope]] for this session. See docs/STRATEGY-fde-autonomy.md, docs/DESIGN-fde-autonomous-run.md.

### ruling-20261213-push-delegated-to-ai

- source memory file: `ruling-20261213-push-delegated-to-ai.md`
- description: push to main is decided by AI (delegated, adversarially verified), not by a human Ask (2026-12-13, /fde)

User instruction (verbatim, 2026-12-13, via /fde): 「pushの判断は人間でなく、AIに移譲する」.

Context: env-confine (fde 0.1.130, pushed 1941eac5b) made every main push need a human AskUserQuestion grant (label 「push を許可する」, 60 min, ref+sha+URL bound, credential helper quit=1 without grant). After it shipped, the user moved the push decision to AI.

Follow-up the same day (verbatim): 「同意するも廃止し、すべて同意する。処理はつづける、結果に対して人間がレビューし、修正いや意見をする方式にする」. The fde final confirmation (同意する) is abolished. Runs never wait: report exit 0 → merge/push/deliver. The human reviews afterwards, and corrections become O-records. This applies at once to in-flight runs as an operating rule, so do not ask 同意する. The push grant mechanism still needs a human grant until the fde-push-delegate run ships.

**Why:** consistent with [[ruling-20261211-fde-delegate-all]] — human judgment must not be the bottleneck; the human confirms only at the end.
**How to apply:** being built as fde run `fde-push-delegate`, which mirrors delegated ratify. A verifier agent (not the author) produces a verdict, and the fde binary issues the grant after deterministic checks; the model never writes grant files. Undeterminable → refuse. The human Ask path stays available. CLAUDE.md §2 ("irreversible/outward → Ask") must be reworded for push. Until that run ships, main pushes still need the human grant. Always put a `git rev-parse`-verified sha in the marker (2026-12-13 a fabricated sha was shown once).

### rulings-20261121-batch8

- source memory file: `rulings-20261121-batch8.md`
- description: User rulings 2026-11-21 on 8f8acf5e sudo -s, 1dad1f35 inert python, dd5c4fe9 echo dash operands, ff46a113 donegate cwd scope

User rulings (AskUserQuestion, 2026-11-21, session 62e92d16):
- **8f8acf5e** (blastguard `sudo -s 'rm -rf /etc'`): (b) take the stricter of today's Ask and the verdict from judging the joined args as a shell body. Harmful → Deny, harmless (`sudo -s 'ls -la'`) stays Ask. Impl 74875ad9b (unmerged, run-20261121-204623-52524-t1) must be changed to this max() rule.
- **1dad1f35** (`python3 <<'EOF'` with body `rm -rf /usr/lib`, a Python syntax error): **Deny** (system harm always deny); the test stays as is.
- **dd5c4fe9** (echo operands starting with `-`): treat as literal if it contains any char other than n/e/E; `-n -e -E -ne - --` stay undetermined.
- **ff46a113** (donegate path-less writer in another worktree): limit scope to the effective cwd ONLY for writers statically bounded to the cwd's cargo workspace (e.g. `cargo fmt`); anything that can write to an absolute path (`python3 -`) keeps the full set.

**Why:** these were the open questions blocking those backlog items; they are deferred until 2026-11-23 and must be re-queued with the ruling in the notes.
**How to apply:** when picking these items, implement exactly the ruled option; no re-ask. Related: [[system-harm-always-deny]], [[gates-own-worktree-only]].

Round 2 (same day):
- **fa5d751c / 1523e3ab** (flow prose tests): re-anchor both to the later rulings: add `discovery_dedup` to `GAP_KEYS` (exact-set kept); replace primary outcomes.json-absent check with "run from primary → non-0 + refusal reason + store bytes unchanged". RED observed at 599a3a68f.
- **1564a3fc** (canary-gate-eval-failclosed): build a fake deployed state in the fixture (stub binary, `.deployed-from.json`, settings.json) like case C; expect completion.
- **2bcfd471** (deny-no-verify.py heredoc FP): use blastguard's brush-parser to separate heredoc bodies (body = data); re-anchor test_DEFECT_a.
- **0aa37c22 / 96cd90bb** (redirect target via `{ X=..; }`/local/declare): judge under both bash and zsh scoping and take the stricter verdict (Deny/Ask) — ruling 2026-11-21. 0aa37c22 done (6f85e2f4b).

Round 3 (2026-11-22):
- **96cd90bb**: variable-routed shapes (`declare`/`{ }`/`P=;` → `/x.log`) are judged the SAME as the literal spelling (literal `echo hi > /x.log` is Allow today) → re-anchor those rows to literal pair-equality; do not change the literal rule.
- **1f705907**: re-anchor the 2 remaining tests from `cd "$PWD"` to a literal cd path (the reported real shape); `$PWD` stays undetermined. Partial fix 639e5e59d on branch condukt/run-20261121-220650-69750/t2.
- **3de4729f** (2026-11-22): assignment-only commands are NEVER treated as data (structural, fail-closed); re-anchor the RED row `S=…; cd $S && … jq …`. Impl 6ae4643d7 (unmerged) must drop its assignment-as-data reading.
- **1f705907 t2 GREEN** (2026-11-22): one re-record allowed after shared-CARGO_TARGET_DIR contamination (filed 2e03e8c3).

### rulings-20261127-batch

- source memory file: `rulings-20261127-batch.md`
- description: 2026-11-27 rulings — session-master P7 commit Allow; tags/main Undetermined; zero-tests-run is a defect; 92f4a28d r21 drop scope (Ask ok, exec any redirect, python only, relink+AST)

User rulings 2026-11-27 (AskUserQuestion, all picked the recommended option):
- session-master P7: member `git commit` on main stays **Allow** (SPEC §5.1 wins); drop the `git commit -m m` line from gate_bypass2 P7.
- bd0bf1f9: condukt testscope `main_ref("tags/main")` → **Undetermined** (fail-closed); re-anchor the assert in ordinary_branches_are_not_main.
- 7fc71b27: a repro run that executed 0 tests ('N filtered out') is a **defect** to auto-close as discard; must not discard.
- 92f4a28d (r21 `. "$HOME/.cargo/env"` exemption):
  - earlier write with undetermined target on the same line → Ask is OK (bare `. "$HOME/.cargo/env"` stays Allow)
  - implementer may add `RED(92f4a28d)` to the 7 ignore strings (no assert edits)
  - any earlier `exec` with a redirection drops the exemption
  - relink effect: python os.symlink/os.link/Path.symlink_to/hardlink_to only; perl/ruby/node → file as RED items
  - drop r21 in both relink/nested.rs and ast/eval.rs; r21 unit tests stay green

**Why:** fail-closed (CLAUDE.md §3) over test-as-spec where the git semantics are ambiguous; SPEC wins over a later RED that contradicts it.
**How to apply:** resume these items with these rulings; do not re-ask. Related: [[session-master-member-orchestration]], [[frozen-assert-proxy-vs-named-property]].

### session-master-member-orchestration

- source memory file: `session-master-member-orchestration.md`
- description: same-repo sessions elect one master; only master pushes/rolls out/adjudicates relays; members request via master queue; no member↔member relay (2026-11-22)

User ruling 2026-11-22 (verbatim): 「orchestrationについてのpluginなりを作成してほしい。まずsessionが独自に実行することでpushやrolloutなどの処理が多重になって重くなるので、それをどこかのleaderなりmasterなりだけが処理するようにするルールをつくる、relayはmasterにのみ通信し、裁定はmasterのみがするなどsessionを越えて干渉したり、直列にしたい問題の制御をとれるようにする」「同じdirで複数のsessionがあがったとき、だれかをmasterにさだめ、他はmemberとする」「memberのrelayはmember同士では実施しない」

Choices (AskUserQuestion, same day):
- group = same git repo (git common dir), across worktrees
- master death (heartbeat TTL) → oldest member auto-promotes; undetermined liveness → no promotion (fail-closed); master-only ops queue meanwhile
- member needing push/rollout/main-merge/relay adjudication → gate Denies, request goes to master's queue; master processes serially and replies; member↔member relay is Denied

**Revised 2026-12-12 (AskUserQuestion answer 「merge は許し、push だけ master」):** members MAY merge into main (local integration; serialized by a main-tree lock). Only push and rollout are master-only, and the master drains them automatically and coalesced (one push covers all queued pushes; no push when origin/main == main). Status 2026-12-12: fixed (auto drain, detached push since real pre-push takes ~225s), pushed 42fa90576, rolled out 0.1.15, ENABLED in ~/.claude/settings.json (effective for sessions started after that). Rollback = remove "session-master@yukineko" from enabledPlugins. Retry backoff added 0.1.17 (pushed 7693851d3): after a failed background push, hook drain skips while main HEAD is unchanged and < SESSION_MASTER_PUSH_RETRY_SECS (default 1800, clamp 60..86400); record = push-backoff.json in group dir; corrupt record blocks hook pushes until a CLI `session-master drain` (CLI ignores backoff).

**Revised 2026-12-13 (AskUserQuestion answer 「gate で止める」), superseding the 2026-12-12 revision above:** members may NOT merge into main. The session-master member gate denies a member's `git merge` whose target tree's HEAD is main (any form: cwd, `git -C`, `cd <main> &&`, `--git-dir/--work-tree`, `--continue`) and queues it to the master as `kind=merge`; an undeterminable target is denied. Merges inside a member's own worktree branch and all master merges stay allowed. Trigger: a member merged into main twice (a5c20c6d5, 7ba4fcc08) while the master was preparing a push of a reviewed sha. Implemented in session-master 0.1.36 (backlog b19b0944).

**Revised 2026-12-15 (AskUserQuestion answer 「member に戻す」), superseding the 2026-12-13 revision above:** members may merge into main again. The one exception is while the master is preparing a push: then a member's main merge is denied and queued as `kind=merge`. Push and rollout stay master-only. Trigger: the master-only merge deadlocked work. On 2026-12-15 the master ran rollouts q88/q90 while the merges they depended on (q86/q87/q89) waited in its queue, so the rollouts shipped main without those changes. The user asked 「mergeするのはmasterである必要はなかったはずなのに、なんでできないの?」 and then settled it: 「pushはmasterのみ、mergeは各sessionでやる、で決定する。これはもう聞くな」. This is final; do not ask again. AI design decision (reversible, for post-review): "preparing a push" means the master queue holds a `kind=push` item with status `in_progress`. An unreadable queue is undetermined, so the merge is denied and, per b770b76d, not enqueued.

**Why:** per-session push/rollout multiplies heavy work and sessions interfere.
**How to apply:** generalizes [[blastguard-integration-owner]] and [[subagent-ask-relay-to-main]]; master-only decisions are gate-enforced, not self-reported.

## type: reference

### ask-policy

- source memory file: `ask-policy.md`
- description: When to Ask vs execute — gate audits action against a clear instruction (unclear→Ask, justified→block+Ask), no internal-implementation menus, every offered option must be processable, give up after two identical gate blocks

Content moved to repo `docs/AGENTIC-CODING-GUIDE.md:267` (merge 7bc714d04, 2026-12-13). Still open (not yet mechanized): see the [未機械化] markers in that doc.

### cg-injector-dedup-env-session

- source memory file: `cg-injector-dedup-env-session.md`
- description: context-governor injector dedup resolves session from CLAUDE_CODE_SESSION_ID env, not input.session_id — tests run in a live session touch the REAL ledger

Content moved to repo `docs/repo-operations.md:533` (merge 7bc714d04, 2026-12-13). Still open (not yet mechanized): see the [未機械化] markers in that doc.

### compass-gotchas

- source memory file: `compass-gotchas.md`
- description: compass evaluate gotchas — C2 staleness is commit-based (clears only when charter is committed); check_dod_refs reads slash/.rs tokens in DoD prose as missing paths

Content moved to repo `docs/repo-operations.md:484` (merge 7bc714d04, 2026-12-13). Still open (not yet mechanized): see the [未機械化] markers in that doc.

### condukt-operator-gotchas

- source memory file: `condukt-operator-gotchas.md`
- description: condukt operator gotchas — F-to-P oracle task id and teardown order, re-dispatching a \"stuck\" worker, schedule force-gate culprit, worker dirty-tree commits, worktree merge targets main

Content moved to repo `docs/repo-operations.md:440` (merge 7bc714d04, 2026-12-13). Still open (not yet mechanized): 6180333a, aaae849b, e9325654.

### deletion-and-scratch

- source memory file: `deletion-and-scratch.md`
- description: Deletion principle (block only config/asset destruction, allow work/recoverable) and where scratch artifacts may live (scratchpad or .harness-worktrees only)

Content moved to repo `docs/repo-operations.md:556` (merge 7bc714d04, 2026-12-13). Still open (not yet mechanized): see the [未機械化] markers in that doc.

### fail-open-review-checklist

- source memory file: `fail-open-review-checklist.md`
- description: Checklist for writing/reviewing gate code and fail-open fixes — callsite erasure, exit-code tiers, forwarding arms, mirror gaps, diff-source match, patch-script placeholders, mutation by deletion (never disable)

Content moved to repo `docs/gate-taxonomy.md:515` (merge 7bc714d04, 2026-12-13). Still open (not yet mechanized): see the [未機械化] markers in that doc.

### liveness-and-observability

- source memory file: `liveness-and-observability.md`
- description: Judging liveness and stalls — first check \"stuck\" is distinguishable from slow/asleep/API-limited; maintree-guard lock pid is always dead (use transcript mtime); killed tasks leave orphan cargo test loops that void measurements

Content moved to repo `docs/repo-operations.md:500` (merge 7bc714d04, 2026-12-13). Still open (not yet mechanized): see the [未機械化] markers in that doc.

### rulings-index

- source memory file: `rulings-index.md`
- description: dated user rulings (fde, flow, tests, autonomy, model policy, push)

Index of other dated rulings index (moved verbatim from MEMORY.md on 2026-12-13 to keep the loaded index small).

- [rulings 2026-11-30 worktree rm + python -ic](rulings-blastguard.md#rulings-20261130-worktree-rm-python-ic) — other-session worktree rm stays Allow (873651b9); main-tree via symlink/.. still not; python3 -ic Allow
- [model policy table (2026-12-06)](#ruling-20261206-model-policy) — one harness_core table; sonnet implementer → opus verifier always; failure → replan → user; fugu clamps to sonnet
- [test strategy (2026-12-06)](#ruling-20261206-test-strategy) — tests serve implementation; changed-only; aggregate once at completion; gate stops redundant runs
- [process gates don't stop (2026-12-06)](#ruling-20261206-process-gates-dont-stop) — tdd proof rerun, same-run trailer, stale GREEN auto re-run, mid-run main merge allowed (revokes 11-08/11-14)
- [Ask learning restore (2026-12-06)](rulings-blastguard.md#ruling-20261206-ask-learning-restore) — final overlay starves learner; relayed re-run = real Ask + batch review; undetermined → resolver work, not learned as-is
- [pytest proofs need -rA (2026-12-06)](#ruling-20261206-pytest-proof-ra) — per-test nodeid map for merge_proof (f); no -rA = undetermined
- [weakening: template-named helper edit blocks (2026-12-06)](#ruling-20261206-weakening-template-helper-block) — F3d wins; 3 old fnbody tests re-anchored to block; real edits via ack
- [discard unneeded gates (2026-12-08)](rulings-blastguard.md#ruling-20261208-discard-unneeded-gates) — audit-driven: delete 14 gates/rules (dollar ban, relay, former-Ask deny, heredoc text, tdd/donegate/testscope/maintree Stop…); keep cargo-check, answerlang, destructive, system harm
- [macro test file delete ack (2026-12-12)](rulings-blastguard.md#ruling-20261212-macro-file-delete-ack) — check-test-weakening: ack route for whole macro file deletion replaced by a file with all test names; not a safe shape
- [F8 vocab + A5 consent (2026-12-12)](rulings-blastguard.md#ruling-20261212-f8-vocab-a5-consent) — askroute: minimal data vocabulary OK; non-autonomous Phase 3 consent AI-resolvable, old invariant re-anchored
- [push + final confirmation delegated to AI (2026-12-13)](#ruling-20261213-push-delegated-to-ai) — no 同意する, no human push Ask; AI decides, human reviews afterwards (O-records); run fde-push-delegate
- [same project = same repository (2026-12-15)](#ruling-20261215-same-project-same-repo) — fde same_project = same git common dir; multi-repo projects later (intake 0a83bec4); settles 15fb8900
- [retire unneeded plugins (2026-12-16)](#ruling-20261216-retire-plugins) — sitecraft/flow/ship/fetchguard deleted; superseded cache dirs pruned when not held
- [spec / gate follow-ups of the retirement (2026-12-16)](#ruling-20261216-retire-followups) — audit-result-cache sitecraft clauses removed; pre-push flow->fde
- [askroute terminal marker (2026-12-16)](#ruling-20261216-askroute-terminal-marker) — A5: [stop:done|handed-off|asking] required while backlog has open items
- [blastguard: confined git clean via python argv Allow (2026-12-16)](#ruling-20261216-git-clean-python-allow) — follows the shell rule (git guards main only)
- [blastguard: approved python read forms need -I (2026-12-16)](#ruling-20261216-python-dash-i) — json.tool / py_compile Allow only with -I
- [fde: no automatic backlog-driver registration (2026-12-16)](#ruling-20261216-no-autodrive) — reverses 12-15 D1; only an explicit /fde:loop registers

### scope-and-standing-rulings

- source memory file: `scope-and-standing-rulings.md`
- description: Scope discipline and standing user rulings — stay on the user prompt, 3d-pipeline is the sitecraft testbed, check ticket rulings before dispatch, stop (don't resume) large orphan runs, pre-push slimming waits for data, GHA nightly info only

Content moved to repo `docs/AGENTIC-CODING-GUIDE.md:300` (merge 7bc714d04, 2026-12-13). Still open (not yet mechanized): see the [未機械化] markers in that doc.

### thread-scope-reraises-panic

- source memory file: `thread-scope-reraises-panic.md`
- description: std::thread::scope RE-RAISES an un-joined scoped thread's panic when the scope closes; wrap scoped workers in catch_unwind

[to be mechanized] planned: pre-commit ratchet failing `thread::scope` spawn bodies in gate crates that lack `catch_unwind` (no ratchet today).

`std::thread::scope` re-raises the panic of any scoped thread it auto-joins (one that wasn't `.join()`ed manually) when the scope block closes. So one worker's panic escapes `scope(...)` even if the code after it was meant to fold a missing/None slot as a failure. Verified 2026-07-02: a panicking worker that held no lock did not poison a sibling `Mutex`, but it still tore down the whole scope. Poison recovery addresses the wrong failure mode.

**How to apply:** in any scoped worker doing fallible or external work, wrap the body in `std::panic::catch_unwind(AssertUnwindSafe(|| …))`. On `Err`, record the failure and let post-scope aggregation fold it as failed. specguard `agent.rs::run_shards` does this now. In a gate, fold the failure toward the restrictive verdict (CLAUDE.md §3). This requires `panic = "unwind"`; under `panic = "abort"`, catch_unwind is a no-op.

## type: user

### answer-language

- source memory file: `answer-language.md`
- description: Final answers/conclusions go out in the user's environment language (prompt language first, then OS); here that is Japanese

User request 2026-11-13: "経過はともかく回答とか結論はOSの環境やterminalやpromptの言語を優先し、その言語に翻訳した形で結果をだすようにしてほしい。これはconfigでon/offしてもよい".

Observed on this machine 2026-11-13: LANG=en_US.UTF-8, macOS AppleLanguages ("ja-JP"), the user's prompts are in Japanese. So answers and conclusions are written in **Japanese**. Intermediate progress, tool calls and subagent prompts may stay in English.

**How to apply:** the language of the user's prompt decides first, then the OS UI language (AppleLanguages); LANG alone does not override them. Apply it to user-facing replies, reports and AskUserQuestion text. Translate subagent reports before relaying them. Keep code, identifiers, commit messages and verbatim quotes (gate block messages, test output) untranslated.

## fde: push.toml is not a gate target; no Ask about push authority (user ruling 2026-12-14)

- User ruling 2026-12-14 (AskUserQuestion answer): 「push.toml を gate の対象から外す」 — the fde gate lets the model write `<account home>/.fde/push.toml`
  (the delegated-push `remotes` list). The user chose this knowing the model can then add remotes.
- User ruling 2026-12-14: 「push の権限を問う Ask は出さない。Ask は何を作るかと作業上の不明点だけ」 — no AskUserQuestion about whether pushing is permitted;
  Ask is for what to build and for working uncertainties only.
- The human-only override moves to `<account home>/.fde/push-human.toml` (`push = "human"`), which the model cannot write (CLAUDE.md §2 keeps the human override as a stop point);
  `push-grants/` and the state dir stay protected. Implemented as fde-t23 (judgment, reversible: the separate protected file was decided by the agent, not specified by the user).

### ruling-20261215-same-project-same-repo

fde: same project = same git repository (user ruling 2026-12-15).


- User ruling 2026-12-15 (verbatim): 「同じprojectは同じrepositoryでいい。複数のrepositoryのときも対応したいが原則は同じrepository.」
- Settles backlog 15fb8900 (NEEDS-RULING): Option A — sessions whose cwd resolves to the same git
  common dir are the same project (fde `same_project` in crates/fde/src/ratify.rs; fde SKILL.md:158). This was
  already implemented when 15fb8900 was closed (push-review-95991c86f F2 flagged the missing ruling record).
- Multi-repository projects are wanted but not designed yet; tracked as a separate backlog row. Until then the
  rule is: one repository = one project, and an undeterminable common dir is a different project (restrictive).


### ruling-20261216-retire-plugins

Retire unneeded plugins (user rulings 2026-12-16, AskUserQuestion).

- Request (verbatim): 「不要になったpluginとか削除して」.
- Selection (AskUserQuestion multiSelect answer): 「sitecraft (推奨), flow (推奨), ship / fetchguard」 — crates deleted,
  marketplace entries removed, scripts/retired-plugins.json entries added, plugins uninstalled from this machine.
- Old cache dirs (answer): 「消す (推奨)」 — superseded version dirs are pruned by rollout when no live session holds them.
- Blocked recursive rm of a linked worktree (answer): 「両方」 — the user ran the deletions with `!` and the
  blastguard false positive is fixed separately (intake 2ba4e908).

### ruling-20261216-retire-followups

- specs/audit-result-cache.toml (answer): 「条項を削除 (推奨)」 — R8 and the sitecraft clauses of R1/R4/R5 removed
  (webqa has no audit cache).
- .githooks/pre-push (verbatim): 「flowはfdeに書きかえて。」 — AUTONOMY_PATTERN names fde instead of flow.

### ruling-20261216-askroute-terminal-marker

askroute A5 (backlog 5bb217f9). Answer: 「終端マーカーを必須にする」 (a wording heuristic stays forbidden).
Details decided by the coordinator (interventions D record): while the project's backlog has a pending/claimed item,
the last non-empty line of the final message must be `[stop:done]`, `[stop:handed-off]` or `[stop:asking]`;
missing/unknown marker, unparseable store, no cwd or cwd outside git block; the marker never relaxes an existing block.

### ruling-20261216-git-clean-python-allow

blastguard 9a517de0. Answer: 「Allow が正しい (推奨)」 — `subprocess.check_output(["git","clean","-fdx"])` via
`python3 -` in a non-main repo is Allow in main session and subagent, the same as the shell `git clean -fdx`
(ruling 2026-12-08: git guards main only). Pinned by r_stdin_effect_follows_the_shell_rule_for_confined_git_clean.

### ruling-20261216-python-dash-i

blastguard c5257821 redo. Answer: 「-I を必須にする (推奨)」 — the approved forms `python3 -m json.tool [REL]` and
`python3 -m py_compile REL...` are Allow only with `-I` (no cwd / PYTHONPATH on sys.path), no env-assignment prefix,
no earlier cd/pushd or file-planting command on the line. `node --check REL` stays Allow; node-node chains
(`node --check x && node y.js`) are Allow because `node y.js` alone is Allow (ruling 2026-12-05) — a coordinator
D decision, not a user ruling.

### ruling-20261216-no-autodrive

fde stop-gate P-driver. User ruling (verbatim): 「無限loopは論外なので、そこはなおす」. Trigger: a session that only ran
`git pull` was auto-registered as a backlog driver by the SessionStart hook (`fde session-start`, AI judgment D1 of
2026-12-15, recorded as reversible / post-review), so the stop-gate blocked every stop while the backlog had a pending task
(5e4c12cc) — an unbounded loop the user never started. D1 is reversed: the SessionStart registration is removed; a session
is a backlog driver only when `/fde:loop` is explicitly invoked (crates/fde/skills/loop/SKILL.md registers it). The
P-branch block (own unmerged committed branch) is unchanged: it applies to every session and is bounded (merge clears it).

Amendment 2026-12-22 (user ruling 「動いている間は通知だけ」, spec fde-stopgate-bg): while the Stop payload's `background_tasks` has >= 1 element, the P-branch (unmerged owned branch) is no longer a block but a `systemMessage` advisory (no `decision`; it names the branch and says a merge is still needed) and a row goes to `stop-advisory.jsonl` when the final output is an advisory. When the background work ends the block returns. Undeterminable ownership still blocks on the first stop; P-driver and P-condukt blocks are unchanged.

User rulings 2026-12-28 (AskUserQuestion, choices verbatim):
- backlog 3dbd3ee7 → 「検査を足す (Recommended)」: `backlog done --test CMD --red-rev REV` refuses when the test file CMD names does not exist at REV (git ls-tree). RED is still not executed (the 2026-11-08 ruling stays).
- fde gate: a quoted mention of the push-grant subcommand inside another program's argument (e.g. `backlog add --untestable "..."`) → 「今のまま deny (Recommended)」. Only echo / printf / grep / git commit stay excused; reword the text instead.
