---
name: loop
description: **ユーザーが `/fde:loop` と明示的に起動したときだけ走る**（こちらから自分で提案しない）。backlog のキューから課題を claim し、課題ごとに仕様を起こして `fde intake` で登録し、fde の流れ（委任批准 → RED → fix → GREEN → `fde report` 0）で解決して `fde intake done` で閉じる。キューが空になる・指定課題が解決するまで、止まらずに回したいときに使うこと。
argument-hint: "[任意: 直接の課題文。省略時は backlog のキューが空になるまで回す]"
allowed-tools: Task, AskUserQuestion, Monitor, TaskStop, Bash(backlog:*), Bash(fde:*), Bash(condukt:*), Bash(overwatch:*), Bash(jq:*), Bash(printf:*), Bash(git:*), Read, Write
---

`/fde:loop` は、flow のループ（`crates/flow/skills/flow/SKILL.md`）を fde の流れへ載せ替えたものである。
target ごとの細部（把握・批准・RED・fix・報告・完了後・複数セッション）は
`crates/fde/skills/fde/SKILL.md` に従うこと。ここには**ループに固有の差分だけ**を書く。
設計の根拠は `docs/DESIGN-fde-stage3-flow-integration.md`（D-3 / D-4 / D-5 / D-6 / D-7）。

この skill は**ユーザーが明示的に起動したときだけ**走る。こちらから自分で提案しない。

## 前提と許可（D-4）

- `/fde:loop` を起動したこと自体が、ループ中の各課題を `begin`（登録）してよいという**許可**である。
  課題ごとに「始めてよいか」を尋ねず、確認せず進める。
- 起動には `bypassPermissions` が要る。`fde prompt-submit`（UserPromptSubmit hook）が、
  それ以外の permission_mode の `/fde:loop` を block する。block されたら理由を逐語で報告して止める（迂回しない）。
- fde の状態（`~/.fde` 配下・`target.toml`）は直接書かない。`target.toml` は人間専用で、gate が書き込みを拒否する。
  読むのは可。変更が必要なら人間に返す。

## Step 0 — 引数

- 引数が課題文なら、その 1 課題が解決する（`fde report` 0 かつ `fde intake done` 済み）まで進める。
  ピックは飛ばし、Step 0.5・Step 2・Step 2.5 は必ず行う。
- 引数が無い、または「backlog を消化せよ」のようにキュー消化を指すなら、Step 1 以降の通常ループで
  pending が空になるまで回す。

## Step 0.5 — 自律判定

人間への問い合わせは、flow と同じく自律モードでは `condukt policy answer --resolve` で
auto / deny / reject / cancel のどれかに必ず解決して進む。手順・4 つの結果・`--approval` の使い分けは
flow skill の Step 0.5 と同一であり、ここでは複製しない。

```bash
condukt state autonomy-check   # exit 0 → 自律 / それ以外・コマンド無し → 非自律（全ゲートで AskUserQuestion）
```

ただし次は `--resolve` に通さず、`crates/fde/skills/fde/SKILL.md` のとおり人間に止まる:
`ratify = "human"` の target の批准、仕様判断の Ask、delete / production / payment / external send / customer submission。

## Step 1 — 状態の確認

`backlog sync --apply` を実行し、GitHub issues と照合する（失敗しても続ける）。

## Step 2 — driver 登録

run id は `flow-<SESSION>`（D-5。名前は flow のまま）を使う。登録と解除を飛ばさない。

```bash
backlog driver register --session-id "$CLAUDE_CODE_SESSION_ID" --project "$PWD"
```

## Step 2.5 — flow-watch を Monitor で武装

停滞の検知は機構で持つ。fde 自身の同梱コピーを Monitor で常駐させ、出力の各行を即座に処理する。

武装は Monitor で `${CLAUDE_PLUGIN_ROOT}/bin/flow-watch` を起動する。引数と期限は flow skill の Step 2.5 と同じ。

`EXPIRED re-arm` の行や期限切れ通知が来たら、同じ `--session` のまま再武装する。
flow plugin 側の flow-watch は使わない。

## Step 3 — ピックして実行する

### 3-1. ピック

```bash
backlog next --claim --project "$PWD"
```

- pending のピックは常にこの `backlog next --claim` で行う（`backlog list` でピックしない）。
- 空なら Step 4 へ。

### 3-2. 仕様を起こして登録する（D-3）

1. claim した課題ごとに、`crates/fde/skills/fde/SKILL.md` の (a) に従って仕様を起こす。
   仕様ファイルは **target の外かつ state dir の外**に置く（scratchpad など）。target の中に書かない。
2. 次のコマンドで登録する。素の `fde begin` は使わない（claim と結びつかないため）。

```bash
fde intake --task <ID> --spec <SPEC> [TARGET]
```

`[TARGET]` の決め方は fde skill の「target の決め方」と同じ（ユーザー引数をそのまま渡す）。
exit 0 以外は理由を逐語で記録し、その課題を `backlog fail` に理由付きで流してループは続ける。

### 3-3. fde の流れで解決する（D-7）

**課題の型で振り分けない。** 調査・修正・機能・文書など、claim したすべての課題を同じ fde の流れに通す。

1. 批准: 既定は委任批准（fde skill の (b2)。敵対的検証つき）。`ratify = "human"` の target だけ人間に
   AskUserQuestion で批准を得る（待っている間も gate は止めない。停止の扱いは下の Step 3-5）。
2. RED: テストはテスト作者の Agent が書く。実装した本人は自分の実装を検証するテストを書かない（CLAUDE.md §2(a)）。
3. fix: RED を書いたのとは**別の** implementer Agent に実装させる（別の Agent。利害の分離）。
4. GREEN を観測し、`fde report` が 0 になるまで回す。失敗の分類・再試行は fde skill の `fde run next` / `fde run classify` に従う。
5. 未解決・未測定は逐語で報告する。やっていないことを「やった」と書かない。

### 3-4. 閉じる

`fde report` が 0 のときだけ、次で閉じる。

```bash
fde intake done [TARGET]
```

`backlog done` を直接使うのではなく、必ず `fde intake done` を使う（report が 0 でなければ fde 側が閉じない）。
0 にならない課題は理由を書いて `backlog fail` し、次へ進む。

### 3-5. 継続の判定 — 止め方は `fde stop-gate` が決める

停止は LLM の判断ではなく、Stop hook の `fde stop-gate` が決める。止めてよいのは次の出口だけ:

- `fde report` が 0（仕事が残らない）
- 人間の批准待ち（stop-gate が systemMessage で待機通知を出す。block はしない）
- ユーザーによる明示的な停止の指示
- condukt の circuit の trip

circuit は 1 サイクルごとに判定する。trip なら人にも policy にも聞かず Step 4 へ進む。
compaction は停止理由ではないので `--no-compaction-axis` を必ず付ける。

`condukt circuit check` に run id（`flow-<SESSION>`）と `--session`、`--no-compaction-axis` を渡して判定する。
trip なら nonzero。exit 0 なら 3-1 へ戻る。

## Step 4 — 解除と報告

ここへ来るのは、キューが空・指定課題が解決・circuit trip・ユーザーの明示停止のときだけ。

1. Step 2.5 の Monitor を `TaskStop` で止める（止め忘れると解除後も監視が残る）。
2. driver 登録を解除する。

```bash
backlog driver unregister --session-id "$CLAUDE_CODE_SESSION_ID" --project "$PWD"
```

3. サマリを報告する: 閉じた課題、`backlog fail` にした課題とその理由、未解決・未測定（逐語）、停止した出口。
   完了後の流れ（merge・push・納品・事後レビュー）は fde skill の (f) に従う。
