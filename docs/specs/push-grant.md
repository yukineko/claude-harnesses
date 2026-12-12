# push grant — main と tag の push に人間発行の grant を要求する（env-confine 第1増分）

PLAN task 7（`docs/PLAN-harness-under-short-timelines.md`「不可逆な操作を環境で縛る」）の第1増分。
ユーザー裁定 2026-12-12「凍結して環境で縛る」（`docs/specs/blastguard-policy.md` の「凍結（2026-12-12）」節）。

## 0. 守備範囲（最初に書く限界）

PLAN:74 の一文をそのまま引く:

> 同じマシンの hook は、本気で回避しにいく超人的 AI を止められない。守備範囲は事故（悪意のない誤り）の防止と記録までとする。

本書の仕組みは **事故の防止と記録**であって、悪意ある回避への耐性ではない。「偽造できない」とは主張しない。
主張するのは §3 の条件付き保証と、§4 に列挙した既知の穴だけである。

## 1. 対象

- 共有 remote への `refs/heads/main` と tag の push、およびそれらの削除。fast-forward のみ。
- 複数 ref の push は **one grant per ref**（ref ごとに 1 つの grant）が要る。
- `--follow-tags` は指定していない tag ref も追加で push する。追加された各 tag ref にそれぞれ grant が要る。
- annotated tag の grant に束ねる sha は、pre-push の stdin が渡す **tag object の sha**（commit sha ではない）。
- grant は remote URL（pre-push の第 2 引数。remote 名ではなく、git が渡した URL）・ref・sha に束縛する。
  remote の付け替えや改名は grant を無効にする（名前はモデルが張り替えられるローカル別名のため URL を採った）。

## 2. 発行の流れ（人間が発行する）

1. push が必要なとき、`scripts/push-grant-question.py` が AskUserQuestion の本文（remote URL・ref・sha の要約）を生成する。
2. 人間が AskUserQuestion に答える。`fde ask-record`（AskUserQuestion の PostToolUse）が、この質問の印を認識したときだけ grant を記録する。
   grant が記録されるのは、選ばれた選択肢のラベルが厳密に `批准する` のときだけである（他のラベルでは記録されない。`APPROVE_LABEL`、`crates/fde/src/ask.rs`）。
   発行側は、実際のモデル呼び出しの証跡（real-model-call proof、`ask.rs` の `model_call_proves_answers`、現在 389 行）を持つ payload だけを受け付ける。
3. grant の有効期限は **900 秒（15 minutes）**。発行側定数（`crates/fde/src/ask.rs`）と同じ値を本書に書く。
4. `.githooks/check-push-grant.py`（標準ライブラリのみ）が pre-push で grant を検査し、無ければ block する。
   判定不能（読めない・パース不能・stdin に ref 行が無い）は block に倒す。

人間に見える文面は `scripts/push-grant-question.py` が作るが、モデルがそれを改変せずに貼る保証は無い。発行側が検証するのは印だけである
（残余。文面を発行側が再導出して不一致を拒否する設計は次以降の増分）。

## 3. 実際の保証（限定付き）

grant の置き場は `<pw_dir>/.fde/push-grants`。`pw_dir` は `getpwuid` が返すアカウントのホームであり、`$HOME` 環境変数ではない。

fde の gate の `state_dir_guard`（`gate.rs:1572`）は、この directory をモデルに対して Write/Edit では拒否し、
Bash でもそれを名指しするコマンドは拒否する。**ただしこれは、gate 自身の state dir
（`$HOME`・`FDE_STATE_DIR`・`HARNESS_SANDBOX_HOME` から解決される）が同じ `<pw_dir>/.fde` に解決される間だけ**成立する。
state dir が別の場所に解決されるなら、grant directory は guard の対象外である。
さらにこれは fde plugin の gate が有効で、gate が解決できる範囲に限る。

したがって保証は「gate が有効で state dir が `<pw_dir>/.fde` に一致する限り、モデルは通常の経路では grant を書けない」までであり、
それ以上ではない。

## 4. 既知の穴（観測した事実。ここでは塞がない）

- `git push --no-verify`。blastguard にこれを止める rule は無い（`git_stage.rs:535` は flag 表の項目）。
  user 裁定 2026-12-12「穴として記録し次で塞ぐ」により、次の増分で塞ぐ（§5）。
- `fde ask-record` を別名で起動する、または変数・コマンド置換・glob 経由で起動して gate が解決できない場合（`ask.rs:25-27` が認めている）。
- 実モデル呼び出しの証跡に対する forged transcript（transcript の偽造）。
- Write tool で作ったスクリプトを python で実行し、push-grants に書き込む。gate が見るのはスクリプトのパスで、書き込み先ではない。
- `core.hooksPath` を設定していない clone（hook は opt-in で、無ければ存在しない）。
- `gh api` 経由の push（git の pre-push を通らない）。
- 保存済みの資格情報が残っている。
- main checkout の `.githooks/` の編集（再観測した。下に引用する）。
- 上記以外の environment-variable 経由の経路（モデルが制御する変数が、本書が固定していない経路で git や python に届く場合など）。
  これは列挙するだけで追跡しない。守備範囲が §0 だからである。

### `.githooks` の Ask / Deny（本書執筆時に再観測した）

- Write/Edit: `crates/blastguard/rules/protected.toml` に
  `id = "protected-path"` / `decision = "ask"` / `"protected.classes" = ["protected_path"]` の rule がある。
  `.githooks` は `crates/blastguard/src/exclude.rs` の protected-path 一覧（`.githooks`、`.githooks/**` 等）にあり、
  `detect/protected_call.rs` が `exclude::is_protected_path` で判定して class `protected_path` を立てる。結果は **Ask**。
- Bash の `cp` / `mv`: `crates/blastguard/rules/protected_write.toml` は `main_only_dirs = [".githooks"]`
  （main checkout の `.githooks` だけ。linked worktree の同名 directory は checkout 自身の tracked file として対象外）を持ち、
  `cp` は `kind = "dest"` の writer である。`src/protected_write.rs` の先頭 doc は「protected path への書き込みは Deny」と述べる。結果は **Deny**。
- 食い違い: 本書は rule とコードを読んだ観測であり、blastguard を実行して Ask / Deny を確かめたものではない。
  linked worktree 内の `.githooks` は Bash の Deny 対象外である。

## 5. 次の増分

`--no-verify` を塞ぐ: 有効な grant が無ければ認証を拒否する git の credential helper、続いて資格情報の除去。blastguard に rule は足さない（凍結）。

## 6. F9 の観測: up-to-date な push でも pre-push は空の stdin で走る

git は up-to-date な push でも pre-push を起動し、stdin は空になる。実測の fixture `scripts/fixtures/prepush_uptodate_stdin.txt` の逐語:

```
ARGS: origin <remote-url>
--- STDIN ---
--- END ---
```

引数（remote 名と URL）は渡るが ref 行は 0 行。checker は判定不能として block する
（"no ref lines on stdin: nothing to authorize, or a manual run"）。何も push されない no-op push も block される（既知の nuisance）。

## 7. F6 運用規則（OPERATING RULE。コードは強制しない）

これは operating rule であり、コードが強制するのは hook による grant の検査だけである。

- main または tag の push は、15 minutes 以内の人間の回答を要する。**push with a grant** が規則になる。
  これは `push as you go` の ruling と batch-integration / owner-push の ruling を「grant 付きで push」に変更する。
- 無人の /flow が該当の push に達したら、push をやめる。pending push（ref と sha）を報告に記録し、他の作業を続ける。
  hook を回避して再試行しない（`--no-verify` も別構文も使わない）。flow 側の要件は後で backlog に起票する。
- bootstrap: この変更自体の統合 push にも grant が要る。
