# DESIGN — 再編 段 4: 供給源を整理する（compass・scout・hypothesis・backlog を fde の入力に）

作成: 2026-12-14。上位: `docs/PLAN-fde-consolidation.md`（順序 4・「方向: 切り分けて振り分ける入口」）。前段: `docs/DESIGN-fde-stage3-flow-integration.md`。
ゴールは人間が決めた（PLAN:15 — backlog は要件キューの実体、compass・scout は任意の供給源、hypothesis は効果測定に限定）。
以下の詳細は AI の判断（D-n）であり、事後確認の対象。段 3 の D-7（型による振り分けは後回し）をこの段で扱う。

## この段の問い
段 3 で `/flow` は `/fde:loop` の shim になった（piece 14）。そのとき旧ループの供給源のうち **backlog だけ**が `/fde:loop` に移り、
compass・hypothesis・specforge・measure は移っていない。つまり今は「供給源が backlog 1 本に縮んだ」のではなく、
**ほかの供給源の出口が消えた**状態である。この段は、各供給源を fde の入力として配線し直し、消えた振る舞いのうち残すものだけを戻す。

## 現状の棚卸し
### A. 旧 `/flow` ループが各供給源に対して行っていたこと
場所は `git show d4dbf973d:crates/flow/skills/flow/SKILL.md`（以下 `old:N`）。

| # | 供給源 | 旧ループの振る舞い | 場所 | `/fde:loop` での現状 |
|---|---|---|---|---|
| O1 | backlog | 各サイクル先頭で `backlog sync --apply`、`budgetguard check` でバッチ幅、`backlog next --claim` で 1 件ずつ予約 | old:227-290 | **移植済み**（`crates/fde/skills/loop/SKILL.md:144-163`。バッチ並列は無く 1 件ずつ → `fde intake`） |
| O2 | backlog | 完了で `backlog done --test --red-rev`、失敗で `backlog fail` | old:473-480 | **移植済み**（`fde intake done`、`crates/fde/src/intake.rs:217`。`loop/SKILL.md:189-198`） |
| O3 | backlog | ループが見つけた別問題を `backlog add --repro-test` で起票 | old:68, 280-285, 638-646 | **移植済み**（`loop/SKILL.md:30`） |
| O4 | hypothesis | **measure step**: 新規 build より先に `hypothesis list --status awaiting-measurement`。観測可能なら condukt を起こさず `hypothesis validate/reject --evidence` で閉じる。観測不能は残して報告 | old:248-257, 495-500 | **無い**（`loop/SKILL.md` に hypothesis の語が 0 件。`grep -n hypothesis crates/fde/skills/loop/SKILL.md` 2026-12-14 on fde-s4-doc） |
| O5 | hypothesis | open 仮説は自動で引かない。ユーザーが明示したときだけ `hypothesis list --status open` → `hypothesis rat` で最小 de-risk 実験に絞る | old:310-328 | **無い**（引かない側は一致。明示指示で回す手順が無い） |
| O6 | hypothesis | build 完了で仮説を `awaiting-measurement` へ（出荷≠検証）。この遷移は condukt skill が gate PASS 後に実行 | old:491-494 / `crates/condukt/skills/condukt/SKILL.md:1273` | **無い**。fde 経路は condukt の gate を通らないので、**fde で build した仮説は永久に open のまま**（fde 側に `hypothesis` 参照 0 件: `grep -rn hypothesis crates/fde/src crates/fde/skills`） |
| O7 | compass | backlog が空かつ measure 対象も無いときだけ `compass gap` を引く（自動 carve）。charter が鮮明なら一手を選ぶ。陳腐・抽象なら `compass` skill の Step 1-5 でその場で彫り直し、未解決の問いは `condukt policy answer --resolve` で**推奨を自答** | old:291-309 | **無い**（`/fde:loop` は backlog が空なら Step 4 へ。`loop/SKILL.md:155`） |
| O8 | compass | compass opportunity の weight を `backlog add --weight` へ供給し、キュー順を opportunity の影響度に連動させる | old:280-287 | **無い**（`backlog add` 側に `--weight` は残る: `crates/backlog/src/main.rs:73-81`） |
| O9 | compass | 完了した一手を `compass outcome --verdict forward\|unchanged\|backward --evidence` で記録 | old:484-490 | **無い** |
| O10 | compass | ループ終端で `compass pivot-check`。pivot なら `policy answer` が**推奨（継続）を自答** | old:573-593 | **無い**（`loop/SKILL.md:42` は「pivot 兆候はループを止めない」とだけ書く） |
| O11 | compass | 選択を `compass discovery record/select`（他セッションとの重複回避） | old:359-360 | **無い** |
| O12 | specforge | 正典が無い課題は condukt の実装フェーズへ進めず specforge へ divert（trigger 1-3） | old:373-443 | **無い**（fde は仮定付き spec と批准がこれを置き換える。`fde/SKILL.md:129-131`） |
| O13 | 共通 | `overwatch begin` anchor、`condukt state claim-task --stateless` | old:344-356, 55 | **無い**（`loop/SKILL.md` に claim-task / begin の呼び出し 0 件。claim は `fde intake` の backlog lease のみ。**これが stop-gate の P-condukt と整合するかは未確認** — §判断 D-9 の扱い） |

### B. 供給源 crate 側の現状（出口が旧 `/flow` を向いたまま）
| # | 事実 | 場所 |
|---|---|---|
| S1 | scout は `backlog add --tag scout --repro-test` で積み、`/flow` を提案（autonomy なら自動起動）して退く | `crates/scout/skills/scout/SKILL.md:10,20,34,275-288` |
| S2 | scout は compass の発見ストア（`compass discovery list/record`）で他セッションとの重複起票を避ける。どちらかが判定不能なら起票を止める | `crates/scout/skills/scout/SKILL.md:225-255` |
| S3 | `backlog add` は `--repro-test` が**行動として失敗**したときだけ起票する。無い・exit 0・判定不能は何も書かず exit 2 | `crates/backlog/src/main.rs:88-96, 868-935` |
| S4 | backlog skill は「全件消化は `/flow`」と案内している | `crates/backlog/skills/backlog/SKILL.md:8,76` |
| S5 | compass の skill は Step 6 課題化 → condukt 分解、Step 7 route、Step 8 outcome。`/flow` 経由なら sink が outcome を呼ぶと書く | `crates/compass/skills/compass/SKILL.md:84-111` |
| S6 | compass バイナリは `evaluate / apply / gap / route / charter / outcome / opportunity / discovery / pivot-check / suggest-verdict / score` を持つ | `crates/compass/src/main.rs:49-103` |
| S7 | hypothesis は `add（--success / --kill で事前登録の基準）/ await-measurement / validate（--evidence か --measurement が必須）/ reject（--reason 必須）/ rat / tested / list` を持つ。基準は `Criterion`（`metric >= 0.12` 形式）で保存され、`validate` は基準を満たす測定値を要求する | `crates/hypothesis/src/main.rs:69-160`, `crates/hypothesis/src/hypothesis.rs:206-252,381-386` |
| S8 | hypothesis の SessionStart hook は open / awaiting-measurement を注入する（観測のみ。判定を持たない） | `crates/hypothesis/README.ja.md` 「SessionStart」節 |
| S9 | `fde intake` は backlog タスクを claim し、target を `fde begin --spec` と同様に登録し、`intake.json`（task id・hashkey・session id）を残す。`intake done` は report 0 のときだけ `backlog done` | `crates/fde/src/intake.rs:1-20, 94, 217` |
| S10 | spec の `[[assumption]]`（`statement/basis/reversible/blocking`）に blocking が残ると委任批准は拒否される | `crates/fde/skills/fde/SKILL.md:64, 129-131` |
| S11 | 注意: backlog の `intake`（`backlog report / intake`）は harness 不具合報告の受け口で、`fde intake` とは**別物**（名前が衝突しているだけ） | `crates/backlog/src/main.rs:332-338` |

### C. この棚卸しから言えること（事実のみ）
1. **backlog の入口は「再現した RED が必須」**（S3）。fde も全要件に RED→GREEN を要求する（`fde/SKILL.md:72-74`）。
   よって「RED を書けないもの」は、どの供給源から来ても今のままでは実行に入れない。
2. **hypothesis と compass の一手は backlog の前提（RED）を満たさないことがある**（仮説は賭けであって欠陥ではない）。
3. fde は build の完了を判定できるが、**仮説の validate は fde の証跡モデルの外**（RED→GREEN は「変更して直った」の証跡であり、
   「出荷して測った」の証跡ではない。PASS のみは fde では未完了扱い: `fde/SKILL.md:72-74`）。

## 統合後の配置
```
              ┌ 人が決める（ゴール）: compass の charter (north_star / DoD)
              │
 compass ──(opportunity → RED を書いて backlog add --weight)─┐
 scout   ──(施策 → RED を書いて backlog add --tag scout)────┼─▶ backlog（単一キュー）
 ループ中の発見 ──(backlog add --repro-test)────────────────┘        │ next --claim
                                                                      ▼
 ユーザーの課題文 ──────────────(Step 0)──────────────────▶ fde intake ─▶ 仮定付き spec（型の仮定を含む）
                                                                      ▼
                                              批准 → RED → fix → GREEN → fde report 0
                                                                      ▼
                                      fde intake done ─▶ 供給源別 sink（compass outcome / hypothesis await-measurement）

 hypothesis（awaiting-measurement）──▶ /fde:loop 3-0 measure（fde の target フローの外）──▶ hypothesis validate/reject
```
- **キューは 1 本**: task の形をした供給源（compass・scout・ループ中の発見）はすべて `backlog add --repro-test` を通って backlog に入り、
  `/fde:loop` は `backlog next --claim` だけで引く。`fde intake` を直接呼ぶのは、ユーザーが課題文を渡した Step 0 だけ。
- **hypothesis はキューに入れない**: 仮説は task ではなく状態台帳であり、measure は「変更」でないため fde の target フローに載せない（D-2）。
- **ゴールは人間のもの**: compass の charter（north_star・DoD）を彫ること自体は自答しない（D-4）。

## piece（merge 順）
各 piece は RED テスト（テスト担当 agent）→ 実装（別 agent）→ merge。**テストを書くのは実装しない agent**（CLAUDE.md §2(a)）。
「証明しないこと」は、そのテストが通っても分からないこと（§2 の問い）。plugin に触れた piece は version を micro 上げる（CLAUDE.md の lockstep 3 ファイル）。

| # | 内容 | 依存 | 規模 | 状態 | RED テスト（先に落とす） | 証明しないこと |
|---|---|---|---|---|---|---|
| 1 | hypothesis: `add --measure-cmd CMD` で測定コマンドを保存（旧レコードは読める） | — | S | 未 | 旧形式 toml が従来どおり load / `--measure-cmd` を保存して `list --json` に出る / 空文字は拒否 | コマンドが実際に測れること |
| 2 | hypothesis: `measure <id>`。保存コマンドを実行し、**終了ステータスを先に判定**、最終 stdout 行 `metric=value` を事前登録の基準と照合して validate / reject / 据え置きを機械的に決める | 1 | M | 済 | exit≠0・シグナル死・出力が `metric=value` でない・基準未登録・metric 名の不一致 → exit 2 かつ状態不変 / success 基準を満たす → validated / kill 基準に当たる → rejected / どちらでもない → awaiting のまま exit 1 | LLM が選んだ測定コマンドが妥当か（事前登録の妥当性は仮説の作者の責任） |
| 3 | `fde intake` が backlog タスクの tags を `intake.json` に記録（`compass` / `scout` / `hyp:<id>`） | — | S | 未 | fake `backlog` を PATH に置き、tags 付き claim 出力 → `intake.json` に出る / tags 欠落・型違いは `[]` ではなく undetermined として記録（空集合を「供給源なし」と読ませない） | backlog の tags が正しく付けられていること |
| 4 | `fde intake done`: `hyp:<id>` タグなら `hypothesis await-measurement <id> --run <run>`（**validate は呼ばない**） | 3 | S | 済 | report 0 + `hyp:` タグ → await-measurement が 1 回呼ばれ validate/reject は 0 回 / report≠0 → 呼ばれない / hypothesis 不在・exit≠0 → `intake done` は exit 2 で理由を逐語（backlog done 済みの事実も併記）/ タグ無し → 呼ばない | 仮説が実際に出荷されたこと（出荷の事実は fde の evidence 側） |
| 5 | `fde intake done`: `compass` タグなら `compass suggest-verdict`（観測事実: GREEN 要件数・regressions 0）の結果で `compass outcome --verdict … --evidence <evidence の要約>` を記録 | 3 | M | 済 | report 0 + `compass` タグ → outcome が呼ばれ evidence に fde の要件 id と GREEN の cmd が入る / compass 不在・非 0 → exit 2（黙って成功にしない）/ タグ無し → 呼ばない | verdict が「ゴールに近づいた」を意味すること（機械の既定値。LLM の上書きは skill 側） |
| 6 | compass: `enqueue --opportunity <id> --repro-test CMD`（`backlog add --weight <opportunity weight> --tag compass --notes <DoD>` を呼び、`discovery record` する） | — | M | 未 | fake backlog: exit 0 → 0 + 発見ストアに記録 / backlog exit 2（再現せず）→ exit 2・発見ストア不変（記録しない）/ backlog 不在・signal → exit 2 / weight が渡る / 存在しない opportunity id → exit 2 | RED テストが欠陥を本当に表していること（テスト作者の責任。レビュー対象） |
| 7 | `/fde:loop` skill: Step 3-0（measure）・3-1b（compass 補充）・Step 4（pivot-check）の追加。補充は「backlog が空のとき 1 サイクルにつき 1 回」、charter が鮮明でなければ彫らずに報告して Step 4 | 2, 6 | M | 未 | skill 文面の lint テスト（`crates/fde/tests/stage4_*.rs`）: `hypothesis measure` を呼び `hypothesis validate` を直接呼ばない / awaiting 件数を継続判定に数えない / 補充を 1 回に制限 / charter 非鮮明時に `compass apply`・`charter --write` を自答で呼ばない | **文面の存在だけ**。実際にループが従うかは測れない（skill は LLM が読む）。挙動の観測は piece 12 の実走で補う |
| 8 | spec の型の仮定: `[[assumption]]` のうち `statement` が `type: <existing\|new\|legacy\|web\|harness>` で始まるものを `fde intake` が検査。無い・未知の値は**制限側**（exit 1、何も claim しない）。`legacy` は `blocking = true` を要求 | — | M | 未 | 型仮定なし → exit 1・claim 0 / 未知の型 → exit 1 / `legacy` で blocking=false → exit 1 / 正常 spec → 従来どおり登録（既存の intake テストが全部通る）/ 検査は claim の**前** | 型の判定が正しいこと（それは批准の敵対的検証が見る） |
| 9 | 付け替え: scout / compass / backlog / hypothesis の skill・README の `/flow` を `/fde:loop` へ。scout の autonomy 自動起動は bypassPermissions のときだけ、それ以外は提案に落とす | — | S | 未 | repo 内 skill / README に `/flow` が残らない（`crates/flow` の shim 自身と docs の履歴参照を除く allowlist を明示）/ scout skill に bypass 条件の分岐が文面として存在 | scout が実際に `/fde:loop` を起動できること（prompt-submit の block は fde 側の既存テスト） |
| 10 | open 仮説を**明示指示で**回す手順を `/fde:loop` に追記（`hypothesis rat` → 最小 de-risk 実験の RED を書く → `backlog add --repro-test --tag hyp:<id>`）。自動では引かない | 4, 7 | S | 未 | skill 文面の lint: 「自動で open を引かない」「RAT が非空なら実験は RAT の前提だけ」 | 同上（文面のみ） |
| 11 | scout: 起票時に `--tag hyp:` は付けない・`--tag scout` は維持、の回帰テスト（既存挙動の固定） | — | S | 未 | scout skill の `backlog add` 行に `--tag scout` と `--repro-test` が残る | scout の施策の質 |
| 12 | 実走（自己適用）: 小さな compass 由来 1 件・hypothesis 1 件を fde 自身で通す。結果を `docs/` に事実として記録 | 1-11 | M | 未 | 観測（テストではなく実行記録）: `fde report` 0、`compass outcome` と `hypothesis await-measurement` が記録され、`hypothesis measure` が validate または据え置きを返す | 1 回の実走が一般に成り立つこと |
| 13 | `/flow` shim を外す（`crates/flow/skills/flow` の削除。flow バイナリと `stop-gate` サブコマンドは別判断で残す） | 9, 12、fde rollout 済み | S | 未 | `crates/flow/skills/flow/SKILL.md` が存在しない / marketplace・scripts に `/flow` skill への参照が無い / flow の version が上がっている | 外部の人が `/flow` と打ったときの体験（案内が消える。D-11） |

merge 順は表の番号順（依存の無い 1・3・6・8・9・11 は並行 worktree で同時に進めてよい。統合で決着させる — CLAUDE.md §8）。

## 判断（D-n） — すべて AI の判断。事後確認の対象

- **D-1 供給は backlog 1 本、`fde intake` の直呼びは課題文引数のときだけ。** 理由: claim・lease・stop-gate の P-driver・`intake done` がすべて
  backlog の task id を軸に作られている（S9）。供給源ごとに入口を作ると停止判定と完了書き戻しが供給源の数だけ分岐する。
  代償: 「RED を書けないもの」は backlog に入れない（S3）— D-5 で扱う。元に戻せる判断（配線の変更で戻せる）。
- **D-2 hypothesis の measure は fde の target フローの外、`/fde:loop` の Step 3-0 で行う。** 理由: measure は target を変更しない。
  fde の証跡（RED→GREEN）は「変更して直った」を表し、測っただけの観測は PASS のみ＝未完了扱い（`fde/SKILL.md:72-74`）になるため、載せると完了しない。
  判定は LLM の自己申告にせず、事前登録の基準（S7）を `hypothesis measure` が機械的に照合する（piece 2）。**観測不能・基準未登録は据え置き**で、validate にも reject にも丸めない（判定不能は制限側）。
- **D-3 build ≠ validate は「fde は build の完了までしか言わない」で守る。** `fde intake done`（report 0）の sink は `await-measurement` まで（piece 4）。
  validate / reject は measure のみが行う。awaiting-measurement 件数は `fde report` の exit にも stop-gate にも**数えない**（数えると観測待ちで永久に止まれない）。
  代わりに最終報告に「計測待ち N 件」と観測不能の理由を逐語で出す（未計測を隠さない）。旧ループ（old:330-334）と同じ扱い。
- **D-4 compass の補充（旧 O7）は `/fde:loop` 内に戻す。ただし charter の彫り直しは自答しない。** 戻す理由: 旧ループが「backlog が空→compass」で
  回っており、これを外すと「次が無い」で止まる（compass の存在理由）。戻さない部分: 旧ループは charter の未解決の問いを
  `policy answer --resolve` で**推奨に自答**していた（old:296-303）が、north_star・DoD は**ゴール**であり人間が決める
  （CLAUDE.md §2「仕様判断の Ask」。`docs/STRATEGY-fde-autonomy.md`「委任のモデル」）。charter が鮮明（`compass evaluate` の決定的 floor と LLM の C3-C5 が clear）
  なときだけ一手を引き、そうでなければ彫らずに「charter 要彫り直し」を残課題として報告し Step 4 へ。補充は 1 サイクル 1 回で、補充が 0 件ならループを終える。
  `compass charter --write` は現ツリーへ書くので worktree から実行する（CLAUDE.md §8）。**この「自答しない」は旧挙動からの変更**であり、事後確認してほしい。
- **D-5 compass の一手は RED を書いて backlog に入れる。書けなければ実行しない。** `compass enqueue`（piece 6）が `backlog add --repro-test` を呼び、
  再現しなければ何も書かない（S3）。RED が書けない一手（文書・方針など）は、元に戻せる判断として `condukt policy answer` の `--untestable` 経路で D レコードを残し、
  最終報告に「測れないので実行しなかった」と書く（黙って落とさない。CLAUDE.md §2 の出口）。**テストで確かめた事実ではなく、測れないので判断で決めた**。
  旧ループは compass の一手を RED 無しで condukt へ流せたので、これも旧挙動からの変更。
- **D-6 scout は backlog 経由のみ。実行の引き渡し先を `/fde:loop` に変える。** scout の起票は既に RED 実証済み（S1・S3）で、`fde intake` と直接つなぐ理由が無い。
  autonomy の自動起動は、`/fde:loop` が bypassPermissions を要求する（stage 3 D-4）ため、bypass でなければ提案に落とす（piece 9）。
  発見ストア（S2）は scout↔scout の重複回避として残す（O11 の compass discovery は、`fde intake` の backlog lease と競合しない範囲で scout 専用に縮める）。
- **D-7 型による振り分けは最小から始める: 型は仮定として spec に書き、批准に含める。** PLAN の「判定は仮定として記録し、批准機能に含める。判定できない場合は制限側に倒し、
  把握の工程から入る」に従う。実装は既存の `[[assumption]]` 機構（S10）を使い、新しい判定機構は作らない（piece 8）。`legacy`（把握が要る）は `blocking = true` を強制し、
  委任批准が自動では通らないようにする。**型ごとの振る舞い（web の GREEN を webqa で判定、harness の自己適用規則、new のスタック選定）はこの段では実装しない**
  — 型を記録するところまで。見つけた論点は backlog に記録して後回しにする（CLAUDE.md §0）。型の一覧は固定しない（PLAN:30）。
- **D-8 供給源の識別は backlog の tags（`compass` / `scout` / `hyp:<id>`）で行い、`intake.json` に写す。** 理由: backlog は既に tags を持ち（`crates/backlog/src/task.rs`）、
  新しい列を足さずに済む。tags が読めない・型が違うときは「供給源なし」とせず undetermined として記録する（空集合を合格と読ませない）。
- **D-9 旧ループの未移植項目の処遇（表 A の `無い` 列）。** O4・O6・O7・O8・O9 は戻す（piece 1-7）。O5 は明示指示のときだけ（piece 10）。
  O10（pivot-check）は戻すが、pivot の判定は**ゴールの話なので自答せず**、pivot なら報告して人間に返す（旧は推奨＝継続を自答）。O11 の compass discovery は scout 専用に縮小。
  O12（specforge divert）は fde の仮定付き spec と批准が置き換えるので戻さない。
  **O13（overwatch anchor・condukt claim-task）は段 3 の領分で、段 5（overwatch 接続）で扱う。** `loop` が `claim-task` を呼ばないまま stop-gate の P-condukt と整合するかは
  **未確認**（UNVERIFIED）— この段では判断せず backlog に残す。
- **D-10 open 仮説は自動で引かない（旧 O5 を維持）。** 賭けを build するのは人が選んだときだけ。選ばれたら RAT → 最小 de-risk 実験の RED → backlog → 通常の fde（piece 10）。
- **D-11 `/flow` shim は piece 13 で外す。** 段 3 D-10「shim は段 4 の終わりまで」に従う。外す条件は piece 9（参照の付け替え）と piece 12（実走）が済み、
  fde が rollout 済みであること。外すと `/flow` 入力の案内が消えるが、`/flow` を打つ習慣の残存は観測していない（測れていない）ので、事後に `interventions` で見る。
- **D-12 各 piece の version と rollout。** plugin に触れる piece は micro bump + lockstep 3 ファイル。rollout は `scripts/rollout-plugins.sh` で別途行い、この設計書は rollout を実行しない。
  hypothesis・compass・scout・backlog・flow・fde の 6 plugin が対象になる。

## 未確認・測れていないこと（隠さない）
- `compass evaluate` の C1/C2 floor が「陳腐・矛盾した charter」を実際に not-clear と返すことを突いた既存テストがあるか、未確認（piece 7 の着手時にまず調べ、無ければ RED を足す）。
- `crates/backlog/src/task.rs` の tags が `next --claim` の stdout JSON に含まれるかは未確認（piece 3 の最初のテストで確かめる。含まれなければ `backlog list --json` 併用か backlog 側の変更が要る）。
- 旧ループ全文の行番号（`old:N`）は `d4dbf973d` のそのコミットの値。以後の編集では動く。
- この設計は読み取りのみで作った。コードは変更していない。実装・テストは各 piece で別 agent が行う。
