# blastguard 判定 family カタログ（全体の総数と移行状態）

宣言ルール化（[blastguard-declarative-rules.md](blastguard-declarative-rules.md)）の**完了判定の母集団**。
`src/ruleengine/mod.rs` の `enum Family` は移行のたびに 1 つずつ足された「移行済みの一覧」であって全体ではない。
そのため `MIGRATED_FAMILIES == Family 全種` は常に真になり、移行が途中で止まっても「全部移行済み」に見えていた
（2026-12-02 にユーザーの指摘で判明）。本書が全体を数える。

- 測定点: main `2a1a72d8c`、2026-12-02。
- 測定方法: 判定の生成箇所を `grep -rc --include=*.rs --exclude=*tests* "Decision::\(deny\|ask\|deny_system_harm\)(\|Decision::\(Deny\|Ask\)(format" <対象>` で数え、engine の結果を Decision へ戻すだけの glue（`tee.rs:61` `executors.rs:56` `git_call.rs` `shadow.rs` 等）と、facts の class を作るためだけの Decision を除外した。`Decision::Deny(r) =>` のような照合パターンは数えない。ファイル内 `#[cfg(test)]` は除外できていない。
- 棚卸しは read-only agent、抜き取り検証は main セッション（words.rs 4 / git_env_range.rs 4 / sinks.rs 7 / payload.rs 13 / interpreter.rs 19 を同コマンドで再測定し一致）。
- family の切り方はユーザーから委任された（2026-12-02「そもそもFamilyと定義したのはわたしではないし、そこはまかせる」）。基準: 判定の根拠が同じものを 1 family、1 family は 1 ルールファイル・1 移行 run で収まる大きさ、境界が曖昧なものは細かい側。

## 総数

| 区分 | 数 |
|---|---|
| 移行済み family | 23 |
| 未移行の候補 family | 0（C4・C7・C8・C9・C12 は 2026-12-04 に移行済み） |
| 移行済み family 内の残り（中継型・直書き） | 1 群（R1。R2 は 2026-12-04 に 0） |
| 未分類 | 5 箇所（U、未計測） |
| **合計（family 単位）** | **28 + 残り 2 群 + 未分類** |

## 移行済み（23）

Kill, Readonly, Gh, Tee, Rm, Git, FindXargs, Fileops, Relink, ScriptFile, Executors, SystemPaths, Condukt, HighBlast, ScratchPlace, Protected, Privilege, GitEnvRange, DestructiveDevice, SystemHarmMark, Egress, StdinProgram, VarExpansionBan（`MIGRATED_FAMILIES`、最終移行 2026-12-03: mig-c3-var-expansion-ban。VarExpansionBan は C3 で `rules/var_expansion_ban.toml`（1 ルール `varexp-forbidden`、deny。観測は main.rs の `varexp_overlay`、呼び出し側は `src/var_expansion_ban_call.rs`）。Privilege は C1 で `rules/privilege.toml`、GitEnvRange は C2 で `rules/git_env_range.toml`、DestructiveDevice は C10 で `rules/destructive_device.toml`、SystemHarmMark は C11 で `rules/system_harm_mark.toml`、Egress は C5 で `rules/egress.toml`、StdinProgram は C6 で `rules/stdin_program.toml`（19 ルール、deny 2 / ask 17。2026-12-03 裁定で stdin-program-fd-unfollowed-shape を relayed と分割。payload.rs ほか 20 箇所。`payload.rs` の `reanalysis_text`（旧 1607）は unknown-wrapper の再解析で C6 の判定ではないため U へ。stdin で program を渡す形の中核の Deny（`interpreter.rs` の stdin Deny、`ast/b5.rs` の Table B.5 Deny、`find_xargs.rs` の `parallel_feed_decision`）は同じ裁定 aa561e6d に基づくが、置き場所の family（C7 / C9 / R2）で移行する）。C11 の残り 1 箇所 `budget.rs:238` は C12 へ移した）。

## 未移行の候補 family（5）

| ID | 候補 family | カテゴリ | 主な場所 | 判定 | 生成箇所 |
|---|---|---|---|---|---|
| C4 | PipelineOverlay | 最終判定への後付け（payload 不可読 Ask、内部エラー Deny、subagent/flow の Ask→Deny、2 度目の同一要求、ask-rules、承認記憶） | `main.rs:358,505,526,698,808,838,1082,1160`、`learned.rs:80` | 両方（変換）。移行済み 2026-12-04（mig-c4-pipeline-overlay）: `rules/pipeline_overlay.toml`（6 ルール、deny 4 / ask 2: `overlay-payload-unreadable`・`overlay-internal-error`・`overlay-subagent-ask-to-deny`・`overlay-flow-driver-ask-to-deny`・`overlay-repeat-deny-to-ask`・`overlay-repeat-system-harm-stays-deny`）が判定し、`src/facts/pipeline_overlay.rs` が facts（`overlay.site` / `overlay.system_harm` と `{overlay.reason}`＝変換元の理由文）を持ち、`src/main.rs` の `run` / `emit` / `harden_for_subagent` / `downgrade_on_repeat` / `analyse_with_diff` は `ruleengine::judge_pipeline_overlay` を呼ぶだけ（Decision を組まない）。どのルールにも一致しない site は Deny。残すコード（データで表せない: IO と状態）: `learned_overlay` / `learned.rs`（学習テーブル）、`consult_memory`（承認記憶）、`askrules`（別スキーマの既存データ）、`varexp_overlay`（C3 で移行済み）、および「いつ上書きを適用するか」の判断（`is_ask()` の分岐、`harness_core::repeat::must_yield` の台帳照会、system harm の早期 return）。 | 10 |
| C7 | Interpreter | python/perl/node 等のコード解析、osascript 移行済み 2026-12-04（78ad4190b/090e8d15f/2349d3421）: `rules/interpreter.toml`（51 ルール、deny 8 / ask 43）が判定し、`src/facts/interpreter.rs` が facts を作る。RED は `tests/interpreter_a_rules_migrated_red_20261204.rs`、`interpreter_b_rules_migrated_red_20261204.rs`、`interpreter_rest_rules_migrated_red_20261204.rs`。0.2.1231（part A）→ 0.2.1235（rest: `python_semantics` の under_verdict/escaped） | 両方（system harm 7） | 0 |
| C8 | Redirect | `>` / `>>` / heredoc の書き込み先（着地判定の一部は Relink 済み） | 移行済み 2026-12-04（c3de47195）: `rules/redirect.toml`（11 ルール、deny 2 / ask 9）が判定し、`src/facts/redirect.rs` が facts（`redirect.op`、`redirect.classes`、`{redirect.detail}`）、呼び出し側は `detect/redirect_call.rs`。RED は `tests/redirect_rules_migrated_red_20261204.rs`。残すコード: `ast::redirect_glob_deny_target`（C9 の deny-target 表）と relink の recoverability probe | 両方 | 0 |
| C9 | AstTableJudge | AST 表による判定（Table B / B.5 / S5、deny-target 表、cargo floor） | 移行済み 2026-12-04（part A 4025b8b8f、part B 8ea26051c/46a4daa11）: `rules/ast_table.toml`（12 ルール）が判定し、`src/facts/ast_table.rs` が facts、呼び出し側は `detect/ast/table_judge.rs`（B.5 / S5 の投機的な層は記録しない `judge_unrecorded`）。RED は `tests/ast_table_a_rules_migrated_red_20261204.rs`。main との判定差分は part A 415 件・part B 1859 件でともに 0 | 両方 | 0 |
| C12 | AnalysisLimit | 解析不能・予算超過の Ask（予算尽きの Deny `budget.rs:238` を含む。C11 から移した: visit カウンタを feed する API が要るため） | `detect.rs:638,1296,1695,1733,1868,1874`、`command_at.rs:125,134`、`readings.rs`（8）、`budget.rs`（5）、`cwd.rs:378,392` ほか | Ask（`budget.rs:238` は Deny）。移行済み 2026-12-04（mig-c12-analysis-limit）: `rules/analysis_limit.toml`（19 ルール、deny 1 / ask 18）が判定し、`src/facts/analysis_limit.rs` が facts（`analysis.classes`、`{analysis.*}`）、呼び出し側は `detect/analysis_call.rs`。RED は `tests/analysis_limit_rules_migrated_red_20261204.rs` | 0 |

## 移行済み family 内の残り（2 群）

| ID | 内容 | 場所 | 規模 |
|---|---|---|---|
| R1 | 中継型: コードが重さを決め、ルールは理由文を中継するだけ（git の `git.probe` → `git-probe-deny/ask` の `{git.probe_reason}`、executors の `note_payload`）。spec §12 の「git stage 2」を含む。**part A（git 側）は 2026-12-04 に移行済み**（blastguard 0.2.1254: `git.seen` + `git.op/dir/what/why` の事実、固定 id の 36 ルール、`git-probe-deny/ask` と `{git.probe_reason}` は撤去） | ~~`detect/git.rs`（28）、`git/apply.rs`（5）、`git/other_worktree.rs`（3）、`git/rm.rs`（2）~~ part A 移行済み。**part B は移行済み 2026-12-04（blastguard 0.2.1258, ブランチ mig-r1b-relay）**: `fileops/write_targets.rs` の F1〜F4 は facts（`facts/fileops.rs` の `class::GIT_WRITE_*` と `{fileops.action}` / `{fileops.path}` / `{fileops.why}`）だけを作り、`rules/fileops.toml` の `fileops-git-write-no-value` / `-runtime-path` / `-unplaced-relative` / `-guess-protected` が重さと理由文を持つ。`executors.rs` の X1〜X12 は facts（`exec.classes` の分類語と `{exec.name}` / `{exec.arg}`）だけを作り、既存 5 ルール（`awk-computed-command` / `env-exported-unassigned` / `env-config-key-unresolved` / `env-config-value-orphan` / `env-split-unresolvable`）が自分で理由文を持ち、新規 7 ルール（`executors-git-config-env-ask` / `-include-ask` / `executors-exec-env-unresolved-ask` / `executors-load-env-ask` / `executors-git-config-key-env-ask` / `executors-watched-assign-ask` / `executors-git-config-parameters-ask`）が加わった。`{exec.detail}` は廃止。RED は `tests/r1b_relay_rules_migrated_red_20261204.rs`。**残す（コーディネータ裁定）**: 内側の解析結果を合成する `executors-payload-deny` / `executors-payload-ask`（`{exec.reason}`。別の解析の verdict であり、このモジュールが書く文ではない）、`env_exec_ban_reason` を使う Deny 2 箇所（part A の文）、`judge()` の NotCovered / Undetermined 退避 Ask 2 箇所 | 0（上記「残す」と裁定した分を除く） |
| R2 | FindXargs を通らない直書き（`parallel_feed_decision`。2026-12-02 の aa561e6d で Deny が加わった） | 移行済み 2026-12-04（fac62a262）: `rules/find_xargs.toml` の `parallel-feed-programs-deny` / `parallel-feed-code-ask` が判定し、`parallel_feed_decision` は facts（`parallel.feed_classes`、`{parallel.detail}`）だけを作る。RED は `tests/parallel_feed_rules_migrated_red_20261204.rs`。`:783` の `deny_system_harm` は `placed_paths_feed`（xargs rm の feed）にあり、既存ルール `xargs-feed-system` の帰属 | 0 |

## 未分類（U）

U2 で辿り終えたもの（mig-u2-trace, 2026-12-04, blastguard 0.2.1256）:
`deletion.rs:549,619` は移行済み（`deletion.rs` は `Decision` を作らず `RmJudgement::Deny(String)` を返し、`detect/rm.rs` が `rules/rm.toml` の `rm-deletion-deny` / `rm-system-dir-refusal` で判定する）。`heredoc.rs` は `Decision` を作らず、`python_file.rs` は `interpreter-python-untokenisable` / `interpreter-python-file-relayed` で判定する（移行済み）。手書きだった 2 箇所は規則へ移した: `detect/payload.rs` の `reanalysis_text`（C12 AnalysisLimit、`analysis-limit-unknown-wrapper-tail-line-breaks-lost`）と `detect/heredoc_data.rs` の `judged_with_python_body_replaced`（C5/C7 interpreter、`interpreter-python-stdin-body-no-stand-in`）。

U1（直書き Ask。移行済み 2026-12-04, blastguard 0.2.1255）: `find_xargs/parallel.rs` の `ask()`（実測 `reduce` 内 17 呼び出し + `--plus` の直接 1 箇所 = 18 理由。旧記載の「9 箇所」とは一致を確認していない）は facts（`parallel.ask` の理由語。`facts::find_xargs::parallel_ask`）だけを作り、`rules/find_xargs.toml` の `parallel-*-ask` 18 ルール（`tool = "parallel"`）が判定と理由文を持つ。`echo_script_file.rs` の `Reader::Shell` 腕の `Decision::ask(format!("{shape}: {r}"))` は facts（`payload_shell_ask` + `{script.shape}`）にし、`rules/script_file.toml` の `script-file-echo-shell-payload-ask` が判定する。`readonly.rs` の `unknown_verb_protected_ask(_after)` は既に移行済み（`gather` + `judge_readonly` のみ。RED 作成者が実測）で、旧記載は stale だった。RED は `tests/u1_direct_ask_rules_migrated_red_20261204.rs`。`parallel-unsplittable-ask` / `parallel-perl-option-value-ask` / `parallel-remove-file-listed-ask` は detect レベルで到達するコマンドを作れておらず、ルールの定義のみ検証（挙動行なし）。

## 移行手順に含めること

- **分割は責務単位**（ユーザー指摘 2026-12-02「性質の同じものを単純に分割するというのは話がちがう」）。行数ゲートを通すための機械的な切り分けはしない。解析は `facts/`、判定は `rules/*.toml` へ分ける移行そのものが分割になる（例: `detect/payload.rs` の `stdin_exec_verdict`（約 500 行の 1 関数）は C6 の移行で判定が `rules/stdin_program.toml` へ出たが、関数自体は解析と facts 呼び出しとして残っており、分割はしていない）。
- **テストは production の外**（ユーザー裁定 2026-12-02「testのために関数公開するのがまちがっているとは思わない、なぜならそれはテストされないといけないから、むしろproductionの内部にテストがある方がおかしい」）。family を移行するとき、その family に関わる `src/` 内の `#[cfg(test)]` テスト（`src/detect/tests.rs` 184 本など）を `tests/` へ移し、必要な解析関数は公開する。測定 2026-12-02 `d6b78140a`: `#[cfg(test)]` を含む src ファイルは blastguard 43、全 crate 452（`grep -rl --include=*.rs "#\[cfg(test)\]" crates/<c>/src | wc -l`）。

## 完了条件

全移行（spec §1「判定は全部ルール」）の完了は、未移行 C4・C9・R1・U がすべて 0 になったときだけ言える（C4 は 2026-12-04 に 0）。最終切替（NotCovered→Ask）はその後。この数え方を機械検査（engine を通らない Decision 生成が本表のどれかに属すること、新規は失敗）にする作業は別途起票する。
