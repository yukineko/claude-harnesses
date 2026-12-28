---
name: loop
description: **ユーザーが `/fde:loop` と明示的に起動したときだけ走る**（こちらから自分で提案しない）。backlog のキューから課題を claim し、課題ごとに仕様を起こして `fde intake` で登録し、fde の流れ（委任批准 → RED → fix → GREEN → `fde report` 0）で解決して `fde intake done` で閉じる。キューが空になる・指定課題が解決するまで、止まらずに回したいときに使うこと。
argument-hint: "[任意: 直接の課題文。省略時は backlog のキューが空になるまで回す]"
allowed-tools: Task, AskUserQuestion, Monitor, TaskStop, Bash(backlog:*), Bash(hypothesis:*), Bash(compass:*), Bash(budgetguard:*), Bash(fde:*), Bash(condukt:*), Bash(overwatch:*), Bash(jq:*), Bash(printf:*), Bash(git:*), Read, Write
---

`/fde:loop` は、旧 `/flow` のループを fde の流れへ載せ替えた、自己完結したループである。
この skill だけで Step 0.5（自律判定）・Step 2.5（flow-watch）・循環ブレーカーまで完結する。
target ごとの細部（把握・批准・RED・fix・報告・完了後・複数セッション）は
`crates/fde/skills/fde/SKILL.md` に従うこと。ここには**ループに固有の差分だけ**を書く。
設計の根拠は `docs/DESIGN-fde-stage3-flow-integration.md`（D-3 / D-4 / D-5 / D-6 / D-7）。

この skill は**ユーザーが明示的に起動したときだけ**走る。こちらから自分で提案しない。
引数なしの `/fde` も明示的な起動に当たり、引数が無い場合の `/fde:loop` と同じく Step 1 以降の通常ループを行う（`crates/fde/skills/fde/SKILL.md` の「引数なしの `/fde`」）。

## 前提と許可（D-4）

- `/fde:loop` を起動したこと自体が、ループ中の各課題を `begin`（登録）してよいという**許可**である。
  課題ごとに「始めてよいか」を尋ねず、確認せず進める。
- 起動には `bypassPermissions` が要る。`fde prompt-submit`（UserPromptSubmit hook）が、
  それ以外の permission_mode の `/fde:loop` を block する。block されたら理由を逐語で報告して止める（迂回しない）。
- fde の状態（`~/.fde` 配下・`target.toml`）は直接書かない。`target.toml` は人間専用で、gate が書き込みを拒否する。
  読むのは可。変更が必要なら人間に返す。

## Step 0 — 引数

- 引数が課題文なら、その 1 課題が解決して検証を通る（`fde report` 0 かつ `fde intake done` 済み）まで進める。
  ピックは飛ばし、Step 0.5・Step 2・Step 2.5 は必ず行う。
  検証に失敗したら failure_context を添えて再実行し、解決するまで同じ課題を続ける（検証を通るまで別の課題へ移らない）。
  途中で見つけた別の問題は再現テスト（RED）を書いて `backlog add --repro-test "<cmd>"` で起票し、元の課題に戻る。
- 引数が無い、または「backlog を消化せよ」のようにキュー消化を指すなら、Step 1 以降の通常ループで
  pending が空になるまで回す。

## 止まらないこと — 問題解決が終わるまで進める

停止するかどうかは Step 3-5 の出口と `fde stop-gate` が決める。次のものは停止理由ではない（ループは止めない）。

- 予算（budgetguard）は停止理由ではない。バッチ幅を N=1 に絞るだけで続ける（3-1）。
- compaction（context の圧縮）は停止理由ではない。circuit check は `--no-compaction-axis` で呼ぶ。
- 人間の判断待ちは停止理由ではない。自律モードでは Step 0.5 の `--resolve` が auto / deny / reject / cancel のどれかに必ず解決する。

worker の blocked は停止理由ではない。spec-gap の divert、pivot 兆候、merge conflict、測れない決定（未測定）も、どれもループを止めない。
その item は理由付きで `backlog fail` に残し、ループは次へ進む（解決できなければ failure_context を添えて 1 度だけ再投入してよい）。

## Step 0.5 — 自律判定

ループ中に人間へ問い合わせる（`AskUserQuestion`）箇所は、**自律モードでは各ゲート固有の
risk×reversible×confidence を `condukt policy answer --resolve` に渡し、決定論的な 4 つの結果
（auto / deny / reject / cancel）のどれかに従って進む**。自律モードで人間の返事を待ってループを止めてはならない。

ユーザー裁定（逐語）: 「PermissionのAskはすべてAllowにする。通常のAskのうち推奨があるなら、それを選ぶ」
「破壊はdeny,未測定はreject,autoで自答はいいが解決できないときは別の問いかcancel, 基本はすべてAllow」

まず `condukt state autonomy-check` で、そもそも縮退してよいかを確認する。

```bash
condukt state autonomy-check   # exit 0 + {"autonomous":true} → 自律 / exit 1 + {"autonomous":false} → 非自律
```

- **exit 1（非自律・既定）** → 全ゲートで `AskUserQuestion` を出す（`--resolve` は非自律では不活性で、escalate の exit 2 が返る）。
- `autonomy-check` が存在しない版や、exit 0 以外で終わる場合は**非自律とみなす**（安全側フォールバック＝全 Ask）。
- **exit 0（autonomous）** なら各ゲートを次の `condukt policy answer --resolve` に通す。

```bash
# 各 human gate はまずこの shim を通す。exit code で 4 つの結果に分岐する
OUT=$(condukt policy answer --resolve \
        --risk <low|medium|high> --reversible <low|medium|high> --confidence <low|medium|high> \
        --question "<質問文>" --option "<A>" --option "<B>" --recommend <既定 index> 2>/dev/null)
case $? in
  0) CHOSEN=$(printf '%s' "$OUT" | jq -r '.chosen') ;;  # auto: 推奨の CHOSEN を採用して進む
  3) : ;;  # deny: 破壊的な操作。その操作だけ拒否し、記録して item を fail/excluded にし、ループは続ける
  4) : ;;  # reject: 未測定・測れない。item を完了と認めず backlog fail に理由を書き、ループは続ける
  5) : ;;  # cancel: 解決できない。別の答えられる問いとして 1 度だけ問い直し、だめなら item を理由付きで fail して続ける
  2) : ;;  # escalate: 非自律のときだけ返る。AskUserQuestion を出す
  *) : ;;  # 1=不正入力 / 127=condukt 不在 など。判定不能。自律なら reject と同じに扱い、非自律なら AskUserQuestion
esac
```

| 結果 | exit | 意味 | 次の動作 |
|---|---|---|---|
| **auto** | 0 | 基本はすべて Allow。推奨（`--recommend`）を自答した | stdout の `chosen` を採用して進む。Ask しない。自答は `gate-decisions.jsonl` に追記され `condukt policy answers` で監査できる |
| **deny** | 3 | 破壊的（risk=high かつ reversible=low など base policy が block する組） | その操作を実行しない。理由を記録し、その item は `backlog fail`（作業前なら `release-task --outcome excluded`）にして次へ |
| **reject** | 4 | 未測定・測れない（`--untestable` / `--unmeasured`。可逆な `--untestable` に `--judgment-basis` を付けて D 記録が書ければ auto 扱い・exit 0・`"judgment":true`） | item を完了と認めない。`backlog fail <id> --reason "<何が測れないか>"` で理由を残し次へ |
| **cancel** | 5 | 解決できない（`--conflict`、または有効な推奨が無い） | 推奨を付けた別の答えられる問いとして 1 度だけ問い直す。それも auto にならなければ item を理由付きで fail にして次へ |

- escalate（exit 2）は**非自律のときだけ**返る。自律モードでは返らない。`--resolve` を付け忘れると旧来の escalate（人間待ち）が戻るので、すべてのゲートに必ず付ける。
- 不正入力（exit 1）・`condukt` 不在（127）は判定不能であり、自律モードでは auto に丸めない。reject と同じく item を理由付きで fail にして次へ進む。
- 非自律モード（autonomy-check が exit 1）のフォールバックとしてだけ `AskUserQuestion` を使ってよい。

### 権限認可と判断要求を分ける

どちらも `--resolve` に通す。自律走行中の「進めてよいか」という YES/NO の権限認可は事前に許諾済み
（2026-08-07、裁定 2026-11-21 で Allow＝auto に解決）。verdict をこの skill の中で hardcode しない。

| 種別 | 付けるフラグ | 例 |
|---|---|---|
| 権限認可（はい/いいえで答えられ、答えが「はい」だと分かっている） | `--approval` を付ける | 排他ロック競合（推奨＝奪取しない）・resume 選択・GATED な push の承認・condukt Phase 3 の合意 |
| 判断要求（選択・設計判断） | `--approval` を付けない（`--resolve` が推奨を自答する） | worker blocked（推奨＝failure_context を添えて再投入）・merge conflict の pick-a-side（`--conflict` → cancel） |

1. **破壊は絶対に緩まない** — base policy が block する組は `--approval` を付けても deny（exit 3）になる。
2. **非自律モードでは `--resolve` も `--approval` も不活性** — 自律判定はバイナリ側が行う。
3. **`--untestable` / `--unmeasured` は reject、`--conflict` は cancel** — `--approval` と併記しても自答しない。唯一の例外は可逆な測れない決定: `--untestable --reversible high` に `--judgment-basis "<根拠>"` と有効な `--recommend` を付け、`interventions record --kind D` が書けたときだけ推奨を自答する（`"judgment":true`、事後レビュー対象。報告は「測れないので判断で決めた」と書く）。D 記録が書けなければ reject のまま。`--unmeasured` は例外なし。

ただし次は `--resolve` に通さず、`crates/fde/skills/fde/SKILL.md` のとおり人間に止まる:
`ratify = "human"` の target の批准、仕様判断の Ask、delete / production / payment / external send / customer submission。
claim 済みの課題に属するものは、セッションを塞がず 3-1c のとおり park して人間の判断に残す（人間の判断であることは変わらない）。

## Step 1 — 状態の確認

状態の確認は Step 3 の 3-1 で、サイクルごとに `backlog sync --apply` を実行して行う。ここでは何も実行しない。

## Step 2 — driver 登録

run id は `flow-<SESSION>`（D-5。名前は旧ループのまま）を使う。登録と解除を飛ばさない。

```bash
backlog driver register --session-id "$CLAUDE_CODE_SESSION_ID" --project "$PWD"
```

driver の同時登録数は `~/.backlog/config.toml` の `driver_slots`（既定 2）で上限が決まる（docs/specs/fde-multiplex.md §10）。
slot が埋まっていて register が拒否されたら、この session は driver にならない。リトライのループにせず、拒否理由を逐語で報告して終わる（エラーではなく、上限による正常な出口）。

登録は heartbeat が 30 分途絶えると reap されるが、`fde stop-gate` と `fde prompt-submit` が登録中のあいだ heartbeat を自動更新する。register は per-session マーカーも残すので、reap されたのに stop しようとすると stop-gate が lapse として block する（再 register して続行するか、止めるなら Step 4 の unregister。マーカーは unregister だけが消す）。heartbeat の更新に失敗したときは systemMessage / block 理由に出る（黙って通さない）。

register が成功したら、origin との差を確かめる。register が拒否されたときは fetch も merge もしない。
対象は loop を起動した project の repo（`$PWD` の repo）だけで、fde の target（顧客 repo を含む）には fetch も merge もしない。

```bash
git fetch origin
git rev-list --left-right --count main...origin/main   # 左 = main の先行、右 = main の遅れ
```

- 遅れ（右の数）が 1 以上のときだけ、main の作業ツリー（`git worktree list` の先頭）で fast-forward だけを試みる。main の作業ツリーで許されるのは統合だけで（CLAUDE.md §8）、fast-forward なら conflict は起きない:

```bash
git -C <main-tree> merge --ff-only origin/main   # <main-tree> = git worktree list の先頭のパス
```

- 分岐していて fast-forward できないときは merge せず、先行・遅れの数を逐語で報告して loop を続ける。pull（fetch と通常の merge）も rebase も、自動ではしない。
- main の作業ツリーの HEAD が main でないとき、merge が拒否されたとき（未 commit の変更との衝突など）は、stderr を逐語で報告し、迂回も再試行もせず loop を続ける。session-master が merge を master の queue に積んだときは、失敗ではなく queue 済みとして報告する。
- fetch の失敗（ネットワーク・認証）は停止理由ではない。stderr を逐語で報告し、照合なしで loop を続ける。`git rev-list` が失敗したときも merge せずに報告して続ける（遅れを 0 とは読まない）。

worktree の後始末の確認: `git worktree list` で worktree を一覧し、main に merge 済みで変更の無いものを削除候補として報告する。ここでは削除しない（作成直後の他セッションの worktree も merge 済みに見え、持ち主を判定できない）。自分が作ったものの削除は Step 4 で行う。

## Step 2.5 — flow-watch を Monitor で武装

停滞の検知は機構で持つ。fde 自身の同梱コピーを Monitor で常駐させ、出力の各行を即座に処理する。

「止まっていました」と後から報告してはならない。停滞の検知を LLM の記憶に頼らない。
background agent の完了通知を待つことは、これらのイベント処理の代わりにならない。

```
Monitor: command = ${CLAUDE_PLUGIN_ROOT}/bin/flow-watch --session "$CLAUDE_CODE_SESSION_ID" --project "$PWD"
         timeout_ms = 1800000
```

- 監視対象の run は condukt 自身（`condukt state list-tasks`、cwd = `--project`）から取る。武装時点で既に走っていた他 driver の run は baseline として無視され、武装後に現れた run だけが監視対象になる。自分が起こした既存 run を明示的に監視したいときだけ `--run <run_id>` を足す（繰り返し可）。`--condukt-state` は廃止されており渡すと exit 2 になる。
- Monitor は 30 分で切れる。`EXPIRED re-arm` の行、または Monitor の期限切れ通知が来たら、**同じ `--session` のまま**ただちに再武装する。既定の `--watch-state`（`${XDG_STATE_HOME:-$HOME/.local/state}/claude-harnesses/flow-watch/<SESSION>.json`）に監視対象が永続化されるので、再武装しても監視中の run は baseline に落ちない。`--watch-state` を変えたり消したりすると監視対象を失う。
- fde 同梱のコピーだけを使う（別 plugin の flow-watch は使わない）。
- 各イベント（stdout の 1 行 = 1 イベント）には、その場で次のとおり反応する:
  - `RELAY <id> agent=… cwd=…` / `RELAY-STALL <id> age=…s` → relay された command を一字一句そのまま main セッションで今すぐ実行し、結果を `SendMessage` で該当 agent に返す。実行できないなら理由を添えて `askrelay dismiss` する。
  - `TASK-STALL <run_id> <task> status=… idle=…s` → その run / task（state・worktree のログ・担当 driver agent）を調べ、今すぐ unblock する。task 完了通知を待たない。
  - `STATE <run_id> <task>=<status> …` → 完了した項目を書き戻す（閉じるのは `fde intake done`、閉じられない課題は理由付きで `backlog fail`）。
  - `STATE <run_id> finished` → その run は condukt の一覧から消えた。結果を確認して書き戻し、後始末（worktree・branch の merge と削除）を進める。この行は 1 度しか出ない。
  - `WATCH-UNOWNED <run_id> label=<terminal_label>` → 武装後に現れた run だが所有セッション（condukt の `owner_session`）が判定不能。自分の run か調べ、自分のものなら次の再武装で `--run <run_id>` を足して監視する。他セッションの run と確かめられたら触らない。run ごとに 1 度だけ出る。
  - `HEARTBEAT-FAILED <which> rc=…` / `WATCH-ERROR …` → 行を逐語で報告し、原因を直す。黙って流さない。

## Step 3 — ピックして実行する

### 3-0. 計測待ちの仮説を計測する（D-2）

各サイクルの先頭、ピック（3-1）の前に、計測待ちの仮説を計測する。measure は target を変更しないので、fde の target フローの外でここで行う。

```bash
hypothesis list --status awaiting-measurement
hypothesis measure <ID>   # 計測待ちの各 ID について 1 件ずつ
```

- exit 0 は validated または rejected に決着した（`measure` 自身が決める）。exit 1 は unchanged（まだ決められない）。exit 2 は undetermined（測れなかった）。
- exit 1 と exit 2 は計測待ちのまま据え置き、その事実を報告する。undetermined を既定で validate しない。「たぶん検証済み」と丸めない。
- validated / rejected への遷移は `hypothesis measure` だけが決める。ここから直接遷移を呼ばない。
- 計測待ちの件数は継続の条件に数えない。計測待ちが残っていても、キューが空なら Step 4 へ進む。残った計測待ちは Step 4 で「計測待ち」として報告する。

### 3-1. ピック

各サイクルの先頭で、まず `backlog sync --apply` で GitHub issues と照合し、その後にピックする。

```bash
backlog sync --apply   # 失敗しても続ける（報告して照合なしで進む）
backlog next --claim --project "$PWD"
```

- pending のピックは常にこの `backlog next --claim` で行う（`backlog list` でピックしない）。
- wants list（docs/specs/wants-list.md §3 / §8）: `backlog next --claim` 自身が、取り出し順は p0 → p1 → wants-list → p2 である（wants-list は ready・captured・specified の want）。ready の want は自動で昇格して claim する（手動の昇格は不要）。昇格した want は `want:<ID>` タグ付きの task になる。昇格できる ready の want が無く captured / specified の want があるときは、p2 を claim せず `{"want_to_advance": {"id": ..., "status": ...}}` を返す。これを受けたら「空」と読まず、3-1a でその want を進める。昇格は tasks.toml / wants.toml を書くので linked worktree で行い、変わった store は commit する。`--tag` 付きと `--id` 指定の claim では昇格しない。
- wants.toml が読めない・昇格が失敗した・wants の lock が取れない・primary tree で昇格が必要、のときは `backlog next --claim` が非 0 で終了し、何も claim しない。そのサイクルを止めて stderr を報告し、盲目的に claim し直したり `--id` で迂回したりしない。
- `backlog next --claim` は、人間が回答済みの課題（park した ask に回答が付いたもの）を**先に**返す。answered の課題を claim したら、新規の課題として intake し直さず、ask record（`~/.backlog/asks/<slug>/<id>`）から回答（選択された label）を読み、その回答を前提に中断した箇所から続ける（3-1c）。
- 素の `backlog next` と stop-gate は park 中の課題を無視する。
- mirror が無効な project では sync は何もしない。失敗は停止理由ではない。
- 空なら Step 4 へ。`backlog next` の予期しないエラーは「空」と読まない。報告して次のサイクルで取り直す。

予算（budgetguard）は情報であって停止理由ではない。ピックの前に `budgetguard check` を見る。
exit 0 は予算内、exit 1 は予算超過、exit 2 は判定不能で、予算逼迫・予算超過・判定不能・`budgetguard` 不在・起動失敗のときは予算内とは読まない。
バッチ幅を N=1 に絞るだけでループは続ける。予算の状態は最終報告に逐語で書く。

```bash
budgetguard check   # stdout は JSON 1 行。exit 0 = 予算内 / exit 1 = 予算超過 / exit 2 = 判定不能
```

### 3-1a. wants の消化

3-1 の `backlog next --claim` が `want_to_advance` を返したら、示された want を次の順で進める（1 サイクル 1 件）。内容は `backlog want list --project "$PWD"` で読む。

1. done criteria を下書きして `backlog want specify <ID> --criteria FILE`。
2. **別の** agent（実装者ではない）に RED テストを書かせ、HEAD で FAIL することを観測してから `backlog want ready <ID> --repro-test CMD`。次のサイクルの `backlog next --claim` が昇格して task にする。
3. テストが書けない要望: 可逆なら `backlog want specify <ID> --untestable <理由>` で根拠を残し、実施し、`interventions record --kind D` で「測れないので判断で決めた」と記録する。不可逆（delete / production / payment / external send / customer submission）または可逆性が判定不能なら、下の 4. で pending に積む。
   - 閉じ方: D 記録を書いたあと `backlog want done <ID> --decision-record <D 記録の参照>` で閉じる（specified かつ `--untestable` の want だけが通る。oracle は人間の事後レビュー）。D 記録が書けなかったら閉じずに報告する。
4. 人間の判断が要る want（不可逆・可逆性が判定不能・仕様判断）は、pending に積んでから want を閉じる。人間待ちの want を残さない（残る間は `fde stop-gate` が停止を block する）。

```bash
fde pending add --question "<want の id と title、判断してほしい内容>" --need "<人間に必要な回答>"
backlog want drop <ID> --reason "pending <pending id> に移した"
```

   - `fde pending add` が失敗したら drop せず、stderr を逐語で報告する。
   - 回答が来たら `fde pending resolve <id> --answer <回答>` で記録し、そのあと回答を `--notes` に入れて `backlog want add` で積み直す。

### 3-1c. 課題固有の人間判断は park する（docs/specs/fde-multiplex.md §4 / §6）

claim 済みの 1 課題について人間の判断が要る（不可逆・可逆性が判定不能・仕様判断の Ask）とき、`AskUserQuestion` でセッションを塞がない。次のとおり park して次の課題へ進む。

1. 質問文と選択肢（label ごとの説明）をファイルに書く（Write）。
2. park する。ask が open で書かれ、claim は解放される。

```bash
backlog ask park --task <ID> --question-file <F>
```

project は cwd で決まる（`--project` フラグは無い）。claim を持ったまま、課題の project の作業ツリーから実行する。

3. 出力の ask id を報告に残し、`backlog next --claim` で次の課題へ進む。この課題を待たない。

人間は**どのセッションでも**答えられる。保存された質問文に `[mux-ask <id> <fp>]` が含まれる `AskUserQuestion` を出し、選択肢の label を保存された選択肢と同じにすると、fde の hook が選ばれた label を逐語で記録する。
`<id>` は ask record のファイル名（`~/.backlog/asks/<slug>/` 配下の stem）、`<fp>` は保存された質問文の sha256 の先頭 12 文字（小文字 hex）:

```bash
shasum -a 256 <F> | cut -c1-12
```

`<F>` は park に渡した `--question-file` のファイルそのもの（park 後に編集しないこと。編集すると fp がずれ、答えは記録されない）。

答えが記録されると、その課題は `backlog next --claim` が最初に返す。答えを読んで続きから再開する（3-1）。

即時の `AskUserQuestion` を残すのは、1 つの claim 済み課題に属さない問いだけ（session 全体に関する質問など）。

### 3-1b. compass から wants-list への補充（D-4 / D-5）

追跡前に実装済みで fde が未消化と数える要件は、`fde spec close <SPEC_DIR> --req <ID> --test <CMD> --red-rev <REV>` で `合格(履歴RED)` として閉じられる（RED は記録された主張で、`fde spec pending` は met と数える）。

3-1 で空だったときだけ、1 サイクルに 1 回行う。再ピック（`backlog next --claim` をもう 1 度）しても backlog がまだ空のときに行う。charter が clear かどうかは下の `--record` が `compass evaluate` で判定して記録する。

先に `fde spec refill --record` を呼ぶ（提案の出力は読み取り専用。`--record` は fde 自身が、この session の補充記録 `<state dir>/charter-refill/<session>.json` を書く。モデルが state dir に書いてはならない。stop-gate はキューが空のとき、この記録が無い・読めない・`needs_recarve` の driver の停止を block する）。wants-list が空なら、未消化の spec 要件から want を起こし、それも無ければ charter の DoD のうち spec が無いものから spec を起こす。1 行 1 JSON の `action` ごとに:

```bash
fde spec refill --root "$PWD" --record
```

- `{"action":"want","spec":S,"req":R,"title":T}`: `backlog want add --title "T" --notes "spec S の要件 R（DoD: D）" --project "$PWD"` で積む。title の先頭の `S/R` は重複抑止の目印なので消さない（queued の want と、`want:<ID>` タグの生きている task の title・notes に `S/R` があれば、次回以降は提案されない）。
- `{"action":"spec","dod":D,"text":X}`: charter の DoD D に対する spec が無い。3-2 の手順で D を満たす spec を起こす（spec.toml の先頭行に `dod = "D"` を書く。書くと次回以降 D は提案されない）。
- `{"action":"none"}`（`reason`: `wants_nonempty` / `already_proposed` / `nothing_to_refill` / `no_goal_toml`）: 下の `compass gap` の既存手順へ進む。ただし `wants_nonempty` なら補充せず 3-1 へ戻る。
- exit 2（判定不能）: 補充を推測しない。理由を逐語で報告し、`compass gap` の手順へ進む。

`none` のとき（`wants_nonempty` 以外）は従来どおり:

```bash
compass evaluate
compass gap
backlog want add --title "<charter から起こした作業>" --notes "<根拠（gap の機会）>" --project "$PWD"
```

- `compass gap` の結果と charter から作業を起こし、`backlog want add` で wants-list に積む。issue は直接積まない。積んだ want は次のサイクルの `backlog next --claim` が `want_to_advance` として示す。
- want は captured の時点では審査しないので、追加に RED テストは要らない。RED（`--repro-test`）は ready にするとき 3-1a で要求する。テストが書けず測れない要望の扱い（`--untestable`）も 3-1a に従う。
- `backlog want add` は wants.toml を書くので linked worktree で行い、変わった store は commit する。
- charter が clear でない（`--record` が `needs_recarve` を記録した = `compass evaluate` が not-clear）ときは、ループ自身が charter を彫り直す（ユーザー裁定 2026-12-28: 聞かない）。linked worktree で `compass` の carve（`compass evaluate` → 質問への答えは charter と証拠から決める → `compass apply` → `compass charter --write`）を行って commit し、選んだ内容と根拠を `fde decide` で記録して、worktree を merge する。その後 `fde spec refill --record` をもう 1 度呼んで補充し、出た行を上の手順で積む。
- 判定不能（`--record` が `undetermined` を記録した・`compass` を読めない）ときは補充を推測しない。理由を逐語で報告し、直して `fde spec refill --record` をやり直す。記録が `undetermined` のままなら stop-gate は停止を block する。
- charter が clear（`nothing_to_refill`）で補充が 0 件なら、ループは終わる（Step 4 へ）。

### 3-2. 仕様を起こして登録する（D-3）

1. claim した課題ごとに、`crates/fde/skills/fde/SKILL.md` の (a) に従って仕様を起こす。
   仕様ファイルは **target の外かつ state dir の外**に置く（scratchpad など）。target の中に書かない。
   spec には課題の種類を宣言する `[[assumption]]` を**ちょうど 1 つ**入れる。statement は
   `type: existing` / `type: new` / `type: legacy` / `type: web` / `type: harness` のどれか。`legacy` は `blocking = true` にする。
   無い・未知の種類・2 つ以上は `fde intake` が claim の前に exit 1 で拒否する（stage 4 piece 8）。
   アプリを作る課題(`type: existing|new|legacy|web`)は、起動して確かめる要件を spec に 1 つ以上置く: `kind = "smoke"`(任意で `timeout_secs`、整数 1〜3600、既定 120)を書き、CMD は 1 本のシェルコマンドでサーバを裏で起動し、待ってから `curl` で確かめる。後片付けと上限時間は fde が持つ。smoke の GREEN が無いと `fde report` は 0 にならない(`type: harness` と type 無しは要求しない。外せるのは人間だけで、target.toml の `[smoke] required = false` を人間が書く。モデルは target.toml を書かない)。GREEN は CMD が 0 で終わったことだけを示す。macOS では `setsid` で抜けたプロセス、docker など外のデーモンは止まらない。
2. 次のコマンドで登録する。素の `fde begin` は使わない（claim と結びつかないため）。

```bash
fde intake --task <ID> --spec <SPEC> [TARGET]
```

`[TARGET]` の決め方は fde skill の「target の決め方」と同じ（ユーザー引数をそのまま渡す）。
`backlog` が上位の id を示して claim を拒否した場合は、その上位の課題から進める。ユーザーがこの課題を先にやると指定したときだけ、`fde intake --task <ID> --spec <SPEC> --out-of-order "<ユーザーの指定>" [TARGET]` を使う（理由と飛び越えた id は `~/.backlog/claims` に記録される）。拒否を避けるために自分で付けない。この拒否では課題を `backlog fail` に流さない。
exit 0 以外は理由を逐語で記録し、その課題を `backlog fail` に理由付きで流してループは続ける。

### 3-3. fde の流れで解決する（D-7）

**課題の型で振り分けない。** 調査・修正・機能・文書など、claim したすべての課題を同じ fde の流れに通す。

1. 批准: 既定は委任批准（fde skill の (b2)。敵対的検証つき）。`ratify = "human"` の target だけ人間に
   AskUserQuestion で批准を得る（待っている間も gate は止めない。停止の扱いは下の Step 3-5）。
2. RED: テストはテスト作者の Agent が書く。実装した本人は自分の実装を検証するテストを書かない（CLAUDE.md §2(a)）。
3. fix: RED を書いたのとは**別の** implementer Agent に実装させる（別の Agent。利害の分離）。
4. GREEN を観測し、`fde report` が 0 になるまで回す。失敗の分類・再試行は fde skill の `fde run next` / `fde run classify` に従う。
5. 未解決・未測定は逐語で報告する。やっていないことを「やった」と書かない。

各課題の区切りで `fde run stall` を見る（0 = 停滞なし、1 = 停滞あり、2 = 判定不能。判定不能を停滞なしと読まない）。
停滞（idle または repeated_failure）なら、同じ手を繰り返さない。CLAUDE.md §0 の W-G の順に、まず問題を小さくする（要件・CMD を小さく割る）、
それでも進まなければやり方を変える、最後に harness を変える。`fde report` の `停滞:` の行も同じ情報を示す。

### 3-4. 閉じる

`fde report` が 0 のときだけ、次で閉じる。

```bash
fde intake done [TARGET]
```

`backlog done` を直接使うのではなく、必ず `fde intake done` を使う（report が 0 でなければ fde 側が閉じない）。
0 にならない課題は理由を書いて `backlog fail` し、次へ進む。

閉じた後の書き戻しも `fde intake done` が受け持つ（自分で呼ばない）:

- 課題の tag が `hyp:<ID>` なら、`hypothesis await-measurement <ID> --run <spec id>` が呼ばれ、その仮説は「出荷済み・未計測」になる。計測は後で `hypothesis measure <ID>` が行う。
- tag が `compass` なら、`compass suggest-verdict` の提案を使って `compass outcome` が記録される。
- tag が `want:<ID>` なら、閉じた直後に `backlog want done <ID>` を実行する（wants list の done は queued からのみ。docs/specs/wants-list.md §3）。`backlog fail` にした課題の want は done にせず、そのまま残して理由を最終報告に記録する。
- 書き込み先を判定できないとき（tags が読めない・`hyp:` の ID が空・実行ファイルや charter が見つからない）は、閉じる前に `fde intake done` が exit 2 で止まる。
- 閉じた後で書き戻しだけが失敗したときも `fde intake done` が exit 2 になる。課題は既に done 済みなので、`backlog fail` や再 claim をせず、stderr に出た手動コマンドをそのまま実行して補う。

### 3-5. 継続の判定 — 止め方は `fde stop-gate` が決める

停止は LLM の判断ではなく、Stop hook の `fde stop-gate` が決める。止めてよいのは次の出口だけ:

- `fde report` が 0（仕事が残らない）
- 人間の批准待ち（stop-gate が systemMessage で待機通知を出す。block はしない）
- ユーザーによる明示的な停止の指示
- condukt の circuit の trip
- 残りがすべて人間の回答待ち（park 済みの open ask）で、stop-gate が open ask を列挙して Allow したとき（docs/specs/fde-multiplex.md §10「終了する」）。ループを終え、Step 4 でその open ask（id と質問）を逐語で報告する。待ち続けず、回答を促さず、再登録もしない

P-wants: cwd の repo（linked worktree ならその root）の `.backlog/wants.toml` に captured / specified / ready の want がある間は、`fde stop-gate` が全セッションの停止を block し、上の出口（`fde report` 0・批准待ち・open ask のみ）では止まれない。抜けるのは、want を done / dropped にする（`backlog want done` / `backlog want drop`。人間の判断が要るものは 3-1a のとおり `fde pending add` してから drop）、ユーザーの明示的な停止の指示、circuit の trip のうち reason が `failure_streak` / `budget_over_cap` / `stall` のもの、だけである。判定不能（wants.toml が読めないなど）は初回 block、再入は可視の allow になる。

止まる理由ではない（2026-12-15）: session-master の queue に pending があること。この session が所有するブランチに main へ未 merge の commit がある間は stop-gate が block し(backlog driver 登録は上の手順で `/fde:loop` が明示的に行う。SessionStart の自動登録は 2026-12-16 に撤去した)、queue 待ちは block の理由にも解除の理由にもならない(なお background 作業が走っている間は、所有ブランチの未 merge も 2026-12-22 以降は block ではなく advisory の systemMessage 通知になる。作業が終われば block に戻る)。merge を積んだら backlog の次の作業へ進む

出口ではない補足: background 作業（Stop payload の `background_tasks` が 1 件以上）が走っている間の stop は、未完了 target があっても stop-gate は block せず systemMessage の advisory を出す（`<state dir>/stop-advisory.jsonl` に記録され、`fde report` が件数と最終時刻を出す）。advisory は完了ではなく出口にしない: background 作業が終わったら `fde report` が 0 になるまで続ける。

circuit は 1 サイクルごとに判定する。trip なら人にも policy にも聞かず Step 4 へ進む。
compaction は停止理由ではないので `--no-compaction-axis` を必ず付ける。

```bash
condukt circuit check --run "flow-$CLAUDE_CODE_SESSION_ID" --session "$CLAUDE_CODE_SESSION_ID" --no-compaction-axis   # trip なら nonzero、continue なら exit 0
```

trip（nonzero）なら Step 4 へ。exit 0 なら 3-1 へ戻る。

## Step 4 — 解除と報告

ここへ来るのは、キューが空・指定課題が解決・circuit trip・ユーザーの明示停止のときだけ。

1. Step 2.5 の Monitor を `TaskStop` で止める（止め忘れると解除後も監視が残る）。
2. driver 登録を解除する。

```bash
backlog driver unregister --session-id "$CLAUDE_CODE_SESSION_ID" --project "$PWD"
```

3. ゴールのずれを確かめる。

```bash
compass pivot-check
```

   pivot と判定されたら、pivot するかどうかはゴールの話なので自答しない。結果を逐語で報告し、人間に返す。

4. サマリを報告する: 計測待ち（`awaiting-measurement` の仮説と据え置いた理由）、閉じた課題、`backlog fail` にした課題とその理由、park 中の open ask（id と質問・選択肢。逐語）、未解決・未測定（逐語）、停止した出口。
   完了後の流れ（merge・push・納品・事後レビュー）は fde skill の (f) に従う。
5. worktree を片づけて確かめる（順序は fde skill の「deliver → forget → worktree の削除」）。
   消してよいのは、この loop が `fde intake` で登録した target の root（target 用に作った linked worktree）のうち、`fde forget` が exit 0 で済んだものだけ。
   それぞれ強制オプションなしの `git worktree remove <root>` で消し、最後に `git worktree list` で消えたことを確かめる。
   - セッション自身の cwd の worktree（SessionStart の session-worktree-init.py が作るもの）は、target の root と同じでも消さず、「残した（セッションの cwd）」と報告する。
   - forget が済んでいない target（批准前・deliver 前・park 中・circuit trip や停止で途中のもの）の worktree は消さず、「残した（理由）」として一覧で報告する。
   - 削除に失敗したら stderr を逐語で報告し、強制オプション・ファイルの直接削除・再試行で迂回しない。`git worktree list` に既に無い（post-merge フックが merge 時に消した等）ときは、消えたと確かめた扱いにする。ブランチは消さない。
