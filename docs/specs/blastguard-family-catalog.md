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
| 移行済み family | 16 |
| 未移行の候補 family | 12（C1〜C12） |
| 移行済み family 内の残り（中継型・直書き） | 2 群（R1, R2） |
| 未分類 | 5 箇所（U、未計測） |
| **合計（family 単位）** | **28 + 残り 2 群 + 未分類** |

## 移行済み（16）

Kill, Readonly, Gh, Tee, Rm, Git, FindXargs, Fileops, Relink, ScriptFile, Executors, SystemPaths, Condukt, HighBlast, ScratchPlace, Protected（`MIGRATED_FAMILIES`、最終移行 `576b6955a` 2026-12-02 04:31）。

## 未移行の候補 family（12）

| ID | 候補 family | カテゴリ | 主な場所 | 判定 | 生成箇所 |
|---|---|---|---|---|---|
| C1 | PrivilegeAndForgery | 一律禁止の書式（sudo/su/doas、alias、`env -S`、`.git` 偽装、core.worktree、zsh 固有構文、`=WORD`） | `detect/words.rs:381,397,444,469`、`words.rs:255` | Deny | 3 ＋ 表 14 行 |
| C2 | GitEnvRange | git の作業ツリー・リポジトリのすり替え（GIT_WORK_TREE / GIT_DIR 代入、読めない `.` source） | `detect/readings/git_env_range.rs:222,283,320` | Deny | 4 |
| C3 | VarExpansionBan | 変数展開・置換の禁止（shellexp、2026-12-01 裁定） | `main.rs:1171-1185`、`rule_id.rs:40` | Deny | 1 |
| C4 | PipelineOverlay | 最終判定への後付け（payload 不可読 Ask、内部エラー Deny、subagent/flow の Ask→Deny、2 度目の同一要求、ask-rules、承認記憶） | `main.rs:358,505,526,698,808,838,1082,1160`、`learned.rs:80` | 両方（変換） | 10 |
| C5 | Egress | ネットワーク送出（remote fetch→shell、upload、nc、`/dev/tcp`、プロセス置換・here-string の本体） | `detect/sinks.rs:302,308,314,381,819,838,846`、`detect.rs:791` | 両方（Deny 中心） | 8 |
| C6 | StdinProgram | stdin・前段出力から program を受け取る（2026-12-02 裁定で Deny 化中: aa561e6d） | `detect/payload.rs:384,420,454,513,629`、`payload/exec_fds.rs`、`payload/upstream_stage.rs:32`、`payload/function_shadow.rs:128` | Ask（→ Deny） | 19 |
| C7 | Interpreter | python/perl/node 等のコード解析、osascript | `detect/interpreter.rs`（19）、`interpreter/python_semantics.rs`（9）、`python_file.rs`（6）、`shell_calls.rs`（6）ほか | 両方（system harm 7） | 54 |
| C8 | Redirect | `>` / `>>` / heredoc の書き込み先（着地判定の一部は Relink 済み） | `detect.rs:960,1045,1083,1154,1165`、`redirect.rs:260`、`tee.rs:231,416`、`heredoc_data.rs:177` | 両方 | 約 10 |
| C9 | AstTableJudge | AST 表による判定（Table B / B.5 / S5、deny-target 表、cargo floor） | `detect/ast/mod.rs:258-312`、`ast/b5.rs:283`、`ast/s5.rs:153`、`ast/judge/deny_targets.rs:638,692,694`、`ast/cargo_floor.rs:292` | 両方 | 12 ＋ ヘルパ呼び出し 28 |
| C10 | DestructiveDevice | デバイス破壊・fork bomb・shred | `detect.rs:783`、`command_at.rs:257,278,280`、表 `interpreter.rs:574` | Deny（shred は Ask あり） | 4 |
| C11 | SystemHarmMark | system harm マークの後付け | `detect/harm_mark.rs:75`、`budget.rs:238` | Deny（harm） | 2 |
| C12 | AnalysisLimit | 解析不能・予算超過の Ask | `detect.rs:638,1296,1695,1733,1868,1874`、`command_at.rs:125,134`、`readings.rs`（8）、`budget.rs`（4）、`cwd.rs:378,392` ほか | Ask | 約 27 |

## 移行済み family 内の残り（2 群）

| ID | 内容 | 場所 | 規模 |
|---|---|---|---|
| R1 | 中継型: コードが重さを決め、ルールは理由文を中継するだけ（git の `git.probe` → `git-probe-deny/ask` の `{git.probe_reason}`、executors の `note_payload`）。spec §12 の「git stage 2」を含む | `detect/git.rs`（28）、`git/apply.rs`（5）、`git/other_worktree.rs`（3）、`git/rm.rs`（2）、`fileops/write_targets.rs`（4）、`executors.rs`（11） | 53 |
| R2 | FindXargs を通らない直書き Ask（`parallel_feed_decision`） | `detect/find_xargs.rs:634` | 1 |

## 未分類（U）

`deletion.rs:549,619`（`OperandJudgement::Refused` の SYSTEM_HARM_MARK。engine の facts に入るか未追跡）、`echo_script_file.rs:263`、`find_xargs/parallel.rs:985` の `ask()`（9 箇所）、`heredoc.rs` と `python_file.rs` の分担、`readonly.rs:399` の `unknown_verb_protected_ask`。どれも「無い」ではなく「辿れていない」。

## 移行手順に含めること

- **分割は責務単位**（ユーザー指摘 2026-12-02「性質の同じものを単純に分割するというのは話がちがう」）。行数ゲートを通すための機械的な切り分けはしない。解析は `facts/`、判定は `rules/*.toml` へ分ける移行そのものが分割になる（例: `detect/payload.rs` は解析と判定 `stdin_exec_verdict`（約 500 行の 1 関数）が混在 → C6 の移行で分かれる）。
- **テストは production の外**（ユーザー裁定 2026-12-02「testのために関数公開するのがまちがっているとは思わない、なぜならそれはテストされないといけないから、むしろproductionの内部にテストがある方がおかしい」）。family を移行するとき、その family に関わる `src/` 内の `#[cfg(test)]` テスト（`src/detect/tests.rs` 184 本など）を `tests/` へ移し、必要な解析関数は公開する。測定 2026-12-02 `d6b78140a`: `#[cfg(test)]` を含む src ファイルは blastguard 43、全 crate 452（`grep -rl --include=*.rs "#\[cfg(test)\]" crates/<c>/src | wc -l`）。

## 完了条件

全移行（spec §1「判定は全部ルール」）の完了は、未移行 C1〜C12・R1・R2・U がすべて 0 になったときだけ言える。最終切替（NotCovered→Ask）はその後。この数え方を機械検査（engine を通らない Decision 生成が本表のどれかに属すること、新規は失敗）にする作業は別途起票する。
