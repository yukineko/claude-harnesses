# wants-list — やりたいことリスト（要望の常時受付と実行キューへの接続）

- 状態: 設計（コードなし）。2026-12-22 ユーザー目標への応答。
- 前提の裁定（D 記録済み）: **queue 先行・多重化は後**。要望はいつでも受け付け、issue backlog とは別の
  wants/goal リストに積み、単一の fde driver が 1 件ずつ同じ実行キューへ流す。
- 関連: `docs/goals/remote-coordination-20261222.md`

## 1. 問題と目標

ユーザー目標（2026-12-22・逐語）:

- 「問題管理とやりたいことゴールの管理はわけたいし、それも実行タスクにのるようにしたい」
- 「fde動いてるから他の要望は受付しないのはやめたい。だからやりたい事リストのが先かもしれない」
- 「fdeの多重化、やりたいことリスト、MCPでの外部連携の順番にしたい」

観測した制約:

- `backlog add` は failing repro test が無いと何も書かない。
  `crates/backlog/src/main.rs:938`: 「backlog add: REFUSED, nothing written ({why}). A task is filed only when --repro-test FAILS behaviourally at HEAD」。
  この門は欠陥の起票に対しては正しい（検出であり価値。CLAUDE.md §1）。だが「やりたいこと」には
  「現状で失敗するテスト」が起票時点では無い。したがって要望は backlog に入れない。**門を緩めない**。
- driver が走っている間、新しい要望の置き場が無い。`/fde:loop` は backlog の `next --claim` だけを見る
  （`crates/fde/skills/loop/SKILL.md:158-165`）。置き場が無いので、要望は docs/goals の文書にしか書けなかった。

目標: (G1) 要望を issue と別の store に、いつでも・どのセッションからでも積める。
(G2) 積んだ要望が、手作業なしで実行キューに乗り、driver が 1 件ずつ消化する。
(G3) backlog の repro-test 門・fde の RED→GREEN 判定は一切緩めない。

## 2. 置き場 — 結論: 新 store を `backlog` クレート内の `backlog want` として持つ

### 既存 store の検討（観測）

- **compass（不採用）**: ゴールは単一の charter（`.compass/charter.md`、north_star と DoD の 1 枚。
  `crates/compass/src/charter.rs:1-5`）。複数件のリストではない。機会（opportunity）を backlog へ送る
  `compass enqueue` も `--repro-test` 必須（`crates/compass/src/main.rs:90-94`、
  「Exit 0 = filed; 2 = anything else (not reproduced, ...)」）で、同じ門に当たる。
  さらに compass の store 書き込みは主作業ツリー内を拒否する
  （`crates/compass/src/main.rs:353-354` の `guard_write` → `harness_core::primary_tree::refuse_if_primary`）。
  charter は「ゴールは人間のもの」（loop SKILL 3-1b）で、要望の積み先として意味が違う。
- **hypothesis（不採用）**: 仮説の検証ライフサイクル（validate / reject / measure）の store。
  「やりたい」は検証対象の主張ではない。状態機械が合わない。
- **backlog の kind/tag（不採用）**: 同じ `tasks.toml` に載せると (a) add の repro 門を迂回する別経路が要り、
  門の例外が増える（§4 の「通すためだけに緩める」に近づく）、(b) store が checkout ごとの追跡ファイル
  （`crates/backlog/src/config.rs:371` 「a worktree gets its own `.backlog`, which then merges into main」）
  なので、別 worktree や別セッションで書いた要望が、走っている driver の checkout からは merge まで見えない。

### 採用: 新 store、`backlog` クレートに同居（新クレートは作らない）

- ファイル: `~/.backlog/wants/<project-slug>.toml`（checkout の外）。slug は
  `crates/backlog/src/lock.rs:24` の `project_slug` と同じ（linked worktree を main に正規化する project 同一性）。
  先例: claim ledger が同じ理由で checkout の外にある
  （`crates/backlog/src/claim_ledger.rs` 冒頭「Identity, not location ... `~/.backlog/claims/<project-slug>.json`」）。
- **どのセッションからでも書ける**: 追跡ファイルではなく、主作業ツリーにも linked worktree にも属さない。
  CLAUDE.md §8（main の作業ツリーを触らない）に触れない（`refuse_if_primary` は「confirmed no repo」を通す。
  `crates/harness-core/src/primary_tree.rs:206-209`）。fde driver 稼働中でも書ける。
- **並行安全**: `backlog::lock` と同じ link(2) 発行・stale reap の lock（`crates/backlog/src/lock.rs`）を
  want store 用に再利用し、load→mutate→save を 1 つの lock で囲む。lock が取れなければ **書かずに失敗**
  （hypothesis の「取れなければ unlocked で続行」は採らない。`crates/hypothesis/src/lock.rs` 冒頭の fail-soft は
  判定を持つ store には不適。§3）。
- 新クレートにしない理由: plugin 化すると version 3 ファイル lockstep・rollout・skill が増える。lock・slug・
  claim ledger・driver registry・`Probes` はすべて backlog 側にある。型は `Task` と分離した `Want`
  （issue と別の型・別の file）にして「問題管理と要望管理を分ける」を型で保証する。
- 欠点（記録）: 追跡されないので git 履歴・merge による共有が無い。マシンローカル。リモート連携
  （後フェーズ）で同期する。バックアップは `backlog want export`（Markdown/TOML 出力）で足りるか未決（§7 質問 2）。

## 3. ライフサイクル

```
captured --(spec)--> specified --(RED)--> ready --(promote)--> queued(backlog task) --> done
                         \--(untestable, 可逆のみ)--> ready(oracle=D-record)
任意の状態 --> dropped(理由必須) / blocked(理由必須)
```

- **captured**: 一行の要望 + 任意の notes。審査なし。受付を止めない（G1）。判定は持たない。
- **specified**: done criteria（観測可能な完了条件）を下書きした状態。下書きは LLM、**採用はしない**
  （未批准の下書きとして保持）。`goal の細部は AI が決め D 記録に残す`（memory: goals-human-details-ai）に従う。
- **ready**: 受け入れテスト（現状で RED になる 1 本以上のコマンド）が**実装者とは別の agent**によって書かれ、
  HEAD で behavioural FAIL を観測済み。CLAUDE.md §2(a)(b) そのもの。実装者が自分でテストを書かない。
- **promote**: `backlog add --repro-test <その RED コマンド> --tag want:<ID>` を**通常の add と同じ門**で呼び、
  通ったときだけ want を `queued` にして task id を記録する。add が REFUSED なら want は `ready` に戻り、
  理由を `last_error` に残す（沈黙しない）。**門の迂回経路は作らない**（G3）。
  want の RED は `#[ignore]` を持たない（loop SKILL 3-1a）ので、promote 経路の add は id の
  `#[ignore = "backlog RED..."]` への書き戻しを行わない（4f40bb15。通常の `add --repro-test` は従来どおり書き戻しが必須）。
  → 要望は「RED テストが書けた時点で」初めて issue 側の実行キューに乗る。実行・検証・done は既存の
  `/fde:loop`（`fde intake` → RED→fix→GREEN → `fde intake done`）をそのまま使う。
- **done**: backlog task が done になった時点で want を done へ。`fde intake done` が書き戻す
  （`loop/SKILL.md:237` の「閉じた後の書き戻し」に `want:` タグの分岐を足す）。task が `fail` / cancel なら want は
  `blocked` に戻し理由を残す（done にしない）。
- **テストが書けない要望**（文書・設計・調整など）: 可逆なら CLAUDE.md §2 の出口に従い、
  `want specify --untestable <理由>` で根拠を残し、**測れないので判断で決めた**と D 記録 / `overwatch review-queue`
  に載せる。この要望は backlog の repro 門を通らないので `queued` にはせず、driver が直接 spec→実施→D 記録で
  閉じる別経路になる（oracle = 人間の事後レビュー）。不可逆（delete / production / payment / external send /
  customer submission）か可逆性が判定不能なら、`AskUserQuestion` で人間へ。判定不能は制限側。

### driver が issue と want のどちらを取るか（順序）

1 cycle 1 件。順序は固定規則（判断に依存しない）:
`p0/p1 issue → want（ready・captured・specified）→ p2 issue → 補充（charter から wants-list へ）`
（2026-12-23 に改訂）。

1. p0 / p1 の issue。
2. want（want の優先度 p0〜p2、同順位は captured_at 昇順）。`ready` があれば昇格して claim する。無くて
   `captured`/`specified` があれば、`next --claim` は何も claim せず（何も書かず）
   `{"want_to_advance":{"id":..,"status":..}}` を返し、driver がその want の spec 化・RED 作成を進める。
3. p2 の issue。
4. どれも無ければ補充（3-1b）: charter から作業を定めて wants-list に積み、loop は wants-list から実行する。

根拠: 要望が積まれたのに p2 の保守で永久に先送りされると G2 を満たさない。ただし p0 / p1 は割り込ませる。
want に starvation が起きないよう、want の `ready` が N cycle（既定 3）p1/p2 に負け続けないことを
`backlog want list --stale` で可視化する（機械判定、既定値は未測定。§5）。

## 4. CLI と fde 側の変更

### `backlog want`（新サブコマンド群。issue 側 `add/next/claim` とは別名前空間）

| コマンド | 動作 |
|---|---|
| `backlog want add --title T [--notes N] [--priority p0\|p1\|p2] --project P` | captured で追記。repro 不要。lock 失敗は exit 2 |
| `backlog want list [--status S] [--stale] --project P` | 一覧。判定不能（store 読めず）は exit 2（空と読ませない） |
| `backlog want specify ID --criteria FILE \| --untestable REASON` | done criteria 下書きを保存 |
| `backlog want ready ID --repro-test CMD` | CMD を HEAD で走らせ behavioural FAIL のときだけ ready（`evidence::run_repro` を共用） |
| `backlog want promote ID` | ready → `backlog add --tag want:ID` を内部で呼ぶ。通ったら queued |
| `backlog want next --project P` | driver 用。次に処理すべき want（ready）を JSON 1 件。無ければ空と **明示**（`{"want":null}`） |
| `backlog want drop ID --reason R` / `block` | 理由必須 |

セッションが書くのは `want add` だけでよい。残りは driver と、driver が起動する別 agent の仕事。

### fde `/fde:loop`

- Step 3-1 に手動の昇格手順は足さない。`backlog next --claim` 自身が ready の want を昇格して claim する（§8）。
  昇格した task は通常どおり `backlog next --claim` で拾われる。順序は backlog の既存 sort
  （priority → weight desc → created_at。`crates/backlog/src/store.rs:1722-1731`）に `want:` の weight を
  載せて実現する（新 ordering 経路は作らない）。注意: sort は priority が第 1 キー、weight は同 tier 内
  （`store.rs:1720-1732` `queue_order`）。したがって「want を p1/p2 issue より先」は、want の優先度を
  promote 時に task の priority タグへ写し（既定 p1）、同 tier 内で weight を大きくして先頭に出すことで成立する。
  p0 issue には負ける（意図どおり）。tier をまたぐ特別扱いは作らない。
- 3-1b の後に 3-1c「want の spec 化と RED 作成」を足す。RED テストは `condukt-verifier` / 独立 subagent に書かせる。

### stop-gate（`crates/fde/src/p_driver/decide.rs`）

現状は「`backlog next` の pending + 保持 claim」が work の全て（`decide.rs:155-176`
`let work_known = pending.is_some() || !held.is_empty();`）。want が残るのに止まらせるため:

- `Probes`（`decide.rs:88-96`）に `fn wants(&mut self, project) -> Obs<WantsState>` を追加。
  `WantsState` は `None | Remaining(n)`。`Remaining` は `captured/specified/ready/blocked(retry 可)` を数える。
- `work_known` に `|| wants.remaining()` を足す。`wants` が `Obs::Unknown`（store を読めない・lock 不能・
  parse 不能）は既存の `unknown` へ積み **block**（`decide.rs:155-165` の既存扱いと同じ）。空と読まない。
- 「明示停止が無い限り止まらない」（`stop_gate.rs` の `driver_with_stop_context`）はそのまま。
  変更は work の定義の拡張だけで、allow 条件は緩めない。
- 3-5 の継続判定・Step 4 の終了条件に「want 残 0」を足す（SKILL 側の記述変更）。

## 5. fail-closed と測れないこと

fail-closed（判定不能 → 制限側）:

- want store の IO 失敗・lock 取得失敗・TOML parse 不能: `want add` は書かず exit 2。`want list` / `want next` /
  stop-gate probe は「空」にせず Unknown（→ block）。
- `want ready` の RED 実行が異常終了・timeout・runner allowlist 外: ready にしない（`backlog add` の
  `Intake::reproduced` と同じ。`main.rs:938` の門）。exit 0（not reproduced）も ready にしない。
- `promote` 中に backlog add が成功し want の更新が失敗: task は在るが want が queued でない状態になりうる。
  冪等キー（`want:ID` タグ）で再実行時に重複 add せず突き合わせる。突き合わせ不能なら queued にせず exit 2。
- 実装者が自分の RED を書いたことは機械では見えない（`fde` の self-declared と同じ。
  `docs/specs/push-grant.md`）。ready 記録に作者 agent の id を必須で残すが、**別 agent であることは未強制**。

測れない / 判断で置く（D 記録対象）:

- 「done criteria が要望の意図を捉えているか」は測れない。RED テストが GREEN になる＝criteria を満たす、までしか
  言えない。意図との一致は人間の事後レビュー（`overwatch review-queue`）。
- 優先順位 2.（want を p1/p2 より先）と「N cycle で starvation 表示」の既定値は未測定の判断。
  実運用で want の待ち時間を測り直す。
- 要望の粒度（1 want = 1 task か複数か）の既定は決めない。複数なら promote が複数 task を `want:ID` で束ねる。

## 6. 最初の RED テスト一覧（別の test author 用・小さい順）

配置: `crates/backlog/tests/want_*.rs`（統合テスト、`BACKLOG_*` env でストアを tempdir に隔離）と
`crates/fde/src/p_driver/decide.rs` の `#[cfg(test)]`（既存 `combine_tests` と同様）。

1. `want_add_cli.rs::add_writes_captured_without_repro_test` — repro 無しで add でき、`list` に `captured` で出る。
2. `want_add_cli.rs::add_is_independent_of_issue_store` — `tasks.toml` が不変・want store のみ変化。
3. `want_store_location.rs::linked_worktree_and_main_resolve_one_store` — worktree と main の両 cwd から同じ
   `<slug>.toml`（`project_slug` 同一性）。
4. `want_store_location.rs::write_inside_primary_tree_does_not_touch_repo` — 追跡ファイルを作らない。
5. `want_lock.rs::concurrent_adds_both_survive` — 2 プロセス同時 add で両方残る（lost update しない）。
6. `want_lock.rs::lock_unavailable_refuses_write` — lock を握られたら書かず exit 2（unlocked 続行しない）。
7. `want_fail_closed.rs::corrupt_store_list_is_error_not_empty` — parse 不能で `list` / `next` が exit 2。
8. `want_ready.rs::ready_requires_behavioural_fail` — exit 0 の CMD・runner 外 CMD・timeout で ready にならない。
9. `want_ready.rs::ready_records_author` — 作者 id 欠落は拒否。
10. `want_promote.rs::promote_goes_through_add_gate` — RED 無しの want は promote 不可。`backlog add` を迂回する経路が無い。
11. `want_promote.rs::promote_is_idempotent_by_want_tag` — 再実行で task が重複しない。
12. `want_promote.rs::done_task_marks_want_done_and_fail_blocks_it` — task done/fail の書き戻し。
13. `want_order.rs::p0_issue_then_ready_want_then_p1_issue` — §3 の順序。
14. `decide.rs::stop_gate_blocks_when_wants_remain` — issue 空・want 残で Block。
15. `decide.rs::stop_gate_blocks_when_wants_unknown` — wants Unknown で Block（Allow にならない）。
16. `decide.rs::stop_gate_allows_when_issues_and_wants_empty` — 両方空・Known のときだけ従来どおり Allow。

## 7. 範囲外（後フェーズ）

- **fde の多重化**（並列 driver）: 本設計は単一 driver 前提。`want next` は claim ledger に倣った排他を後で足せる形にするが、
  今は実装しない。
- **MCP リモート連携**（`docs/goals/remote-coordination-20261222.md`）: want store のリモート同期、Ask の署名付き回答。
  want store をマシンローカル・追跡外にしたので、同期は後で `export`/`import` か relay 経由で足す。今はやらない。
- want の自動優先度付け・自動分解・外部 tracker（GitHub issue）への mirror。

## 8. 人間の裁定（2026-12-22、AskUserQuestion。§2・§3 の該当箇所より優先する）

1. 順序: 「p0,p1,want-list,p2にしたい」（同日、先の「issue を先」を上書き）。§3 の順序は
   **p0 issue → p1 issue → `ready` の want → p2 issue** に改める。`--stale` の可視化は残す。
   この順序は 2026-12-23 に改訂した。現行は
   `p0/p1 issue → want（ready・captured・specified）→ p2 issue → 補充（charter から wants-list へ）`。
   captured / specified の want しか無いとき、`--id` も `--tag` も無い `next --claim` は p2 を claim せず、何も書かずに
   `{"want_to_advance":{"id":..,"status":..}}` を 1 行で返して exit 0 にする（回答済み ask の task の再開が先）。
   実現方法（2026-12-23 改訂。2026-12-22 の AI 判断「手順書で driver に昇格させる」を置き換える）。
   ユーザー指示（2026-12-23、逐語）: 「これが機械的にfde loopで実施されないのが問題なので、まずそれをなおして。memoryに頼るとこういうことになる」
   - `--id` なしの `backlog next --claim` が機械的に昇格する。判定は claim が実際に渡す候補で行う:
     再検査を通った最初の候補が p0 / p1 ならそれを claim し、先頭の候補がそうでない（p2・優先度タグなし・候補なし）と
     分かったら（2026-12-23 に改訂: その候補の再検査より前）、同じ project の ready の want（`project` が空の want を含む。
     優先度 → captured_at 昇順の先頭）を 1 件昇格して、その task を claim する。ready が無く captured / specified が
     あれば `want_to_advance`。
   - 昇格した task は p1 タグ（tier 内で最大の weight）で積む。promote 後に新しく積まれた p1 は want の後ろに
     回る。これは許容する。
   - 回答済み ask の task を返す呼び出しと `--tag` 付きの claim では昇格しない。
   - wants.toml が読めない・昇格の失敗・lock 取得失敗・primary tree で昇格が必要なときは非 0 で、何も claim しない。
   - 手動の `backlog want promote --next` は CLI として残す。
3. stop-gate の wants Unknown（store が読めない）は、既存の `Outcome::Undetermined`（UNCHECKED として allow）に
   流さず、**明示的に Block** する（§5 と同じ。判定不能は制限側）。
2. 置き場: 「git 管理にする」。§2 の `~/.backlog/wants/<slug>.toml`（追跡外）は採らない。want store は
   **repo 内の追跡ファイル `.backlog/wants.toml`**（`tasks.toml` とは別ファイル・別型 `Want`）とし、worktree で
   書いて main へ merge する（CLAUDE.md §8）。代償として、別 worktree で書いた want は merge されるまで走っている
   driver から見えない（人間がこれを受け入れた）。lock・fail-closed（§5）はそのまま。§6 のテスト 3・4 は
   「linked worktree の `.backlog/wants.toml` に書く／主作業ツリーへの書き込みは拒否する」に読み替える。

## 9. 実装状況と残課題（2026-12-22）

実装済み（push 済み）: backlog 0.3.193〜0.3.197 の `want add/list/next/specify/ready/promote [--next]/done [--decision-record]/drop`、
fde 0.1.328〜0.1.330 の stop-gate wants probe と `/fde:loop` の wants 手順。
backlog 0.3.241（2026-12-23）: `next --claim` が ready の want を自動で昇格する（§8 の実現方法）。
backlog 0.3.243（2026-12-23）: captured / specified の want は `want_to_advance` として p2 より先に示す。

残課題（レビューで CONFIRMED / UNVERIFIED、後回し。CLAUDE.md §0）:
- `want done --decision-record REF` は REF が介入台帳に実在するか検証しない。untestable は自己申告（review c425 F1、p2）。
- `want list/next --project` は受理されるが無視される（review e747 F1、p2）。
- `want add` が壊れた store で exit 2 になることのテストが無い・非 NotFound の IO エラーのテストが無い（e747 F2）。
- promote が repro 実行の間 wants lock を保持する（他の want 書き込みは 8 秒で exit 2）（b2c7 F4）。
- promote の既存 tagged task 再利用経路と `promote --next` の corrupt store exit 2 にテストが無い（b2c7 F5）。
- `parse_wants`（fde probes.rs）に直接テストが無い。`[[wants]]` のような誤ったキーが空として読まれる（4227 F5/F9、UNVERIFIED）。
- circuit probe Unknown かつ wants Known(Remaining) は既存の UNCHECKED allow 経路に落ちる（4227、既存挙動）。
- `cargo clippy -p fde --all-targets` が `crates/fde/src/stop_gate.rs:724` の `clippy::panic` で落ちる（既存）。
