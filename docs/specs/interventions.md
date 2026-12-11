# interventions — 介入台帳（第一段階）

上位: `docs/STRATEGY-fde-autonomy.md` の W-A。裁定 S2（2026-12-11）により最優先。
目的: 人間（ユーザー）の介入を種類別に記録し、件数を出す。自律性を L0 から上げる判断（S1・§2）の唯一の実測入力になる。

## 位置づけ（CLAUDE.md §1 の分類）

この plugin の hook は**判定を持たない**（ターンを止めない。常に exit 0・stdout 無し）。
ただし `interventions report` の出力は「介入が何件あったか」の**判定の入力**として消費される。そのため次を守る:
**記録の失敗や解釈できない payload を、0 件として表示してはならない。** 件数が不明な箇所は `unknown` と明示する（§3）。

下流の消費者: `interventions report` を読む人間、および将来の昇格判断（STRATEGY §2）。

## 種類

| kind | 意味 | 第一段階での捕捉方法 |
|---|---|---|
| `H1` | 方向の裁定 | 手動（`interventions record`） |
| `H2` | 仕様の批准 | 手動 |
| `H3` | ゲートの Ask への回答 | **自動**: PostToolUse（matcher `AskUserQuestion`） |
| `H4` | ゲートの block の扱い（skip・上書き） | **自動**: PostToolUse（matcher `Bash`）。コマンドに `<word> skip` のサブコマンド（例 `reviewgate skip`）、または `--no-verify` を含む |
| `H5` | 出荷 | **自動**: PostToolUse（matcher `Bash`）。`git push`、`git merge`、`rollout-plugins.sh` を含む |
| `H6` | 顧客との対話 | 手動 |
| `H7` | 測れない問題の問い合わせ | 手動 |
| `U` | 未分類のユーザー発話 | **自動**: UserPromptSubmit。あとで H1〜H7 に分類する元データ |

1 つの Bash コマンドが H4 と H5 の両方に当たる場合（例 `git push --no-verify`）は、**両方を記録する**。

## 保存

- 置き場所: `~/.interventions/log/YYYY-MM-DD.jsonl`（日付は UTC、追記のみ）。home は `harness_core` の慣例（`HARNESS_SANDBOX_HOME` を尊重）で解決する。
- 上書き: 環境変数 `INTERVENTIONS_DIR` があれば、`log/` の親ディレクトリとしてそれを使う。
- 1 行 1 レコード:

```json
{"v":1,"ts":"2026-12-11T12:34:56Z","kind":"H3","source":"hook:AskUserQuestion","project":"<projkey>","session":"<session_id>","parse":"ok","detail":{...}}
```

- `project`: `harness_core::projkey`（`<basename>-<fnv1a32>`）で cwd から求める。求められなければ `"unknown"`。
- `parse`:
  - `"ok"`: 期待どおりに解釈できた。
  - `"undetermined"`: 解釈できなかった。この場合も**レコードは捨てない**。`detail.raw` に入力の先頭 4096 バイトまでを入れる。
- `detail`:
  - H3: `{"questions":[<question text>...],"answers":{<question>:<answer>}}`（`tool_response` から取得）。`answers` が取れなければ `parse:"undetermined"`。
  - H4・H5: `{"command":<コマンド全文>,"match":<当たった語>}`
  - U: `{"prompt":<発話全文>}`
  - 手動: `{"note":<文字列>}`
- 書き込みに失敗したら `~/.interventions/write-failures` に失敗 1 件につき 1 行を追記する。それも失敗したら stderr に出す。いずれの場合も hook は exit 0 で終える。

## CLI

- `interventions hook <event>`: stdin の hook payload を読んで記録する。`<event>` は `post-tool-use` か `user-prompt-submit`。payload が JSON として読めなければ、kind `U`・`parse:"undetermined"` で記録する（`source` は `hook:<event>`）。
- `interventions record --kind <H1..H7> --note <文字列> [--project <key>]`: 手動で 1 件記録する。kind が不正なら非 0 で終了する。
- `interventions report [--since <N>d] [--project <key>] [--json]`:
  - 対象: 直近 N 日（既定 14）。
  - kind ごとの件数、合計、`parse:"undetermined"` の件数を出す。あわせて期間内の `write-failures` 件数を出す（行の日付で判定できない場合は全件）。
  - **write-failures が 1 件以上、または読めない行（JSON として壊れた行）が 1 件以上あるときは、合計の横に `unknown`（`--json` では `"complete": false`）を出し、終了コードを 2 にする。**
  - そうでなければ `"complete": true` で終了コード 0。
  - ログディレクトリが存在しない場合は、件数 0・`complete: true`・終了コード 0。

### `report --json` の形式（2026-12-11 確定）

```json
{"since_days":14,"counts":{"H1":0,"H2":0,"H3":0,"H4":0,"H5":0,"H6":0,"H7":0,"U":0},"total":0,"undetermined":0,"unreadable_lines":0,"write_failures":0,"complete":true}
```

- `counts` には 8 種類すべてのキーを常に出す（0 件でも出す）。
- `complete` は `unreadable_lines == 0 && write_failures == 0` のときだけ true。
- テキスト出力（`--json` なし）では、complete が false のとき合計の行に `unknown` を含める。
- 手動の `record` は `source:"manual"`、`session:"manual"` とする。`--project` を省略したら cwd から projkey を求める。

## hooks.json

- `UserPromptSubmit` → `interventions hook user-prompt-submit`
- `PostToolUse`（matcher `AskUserQuestion|Bash`）→ `interventions hook post-tool-use`

## 対象外（第一段階）

- H1・H2・H6・H7 の自動分類（`U` を後から分類する機能は第二段階）。
- fde の批准や condukt の合意を既存の記録から取り込むこと（第二段階）。
- (user, repo) スコープの解決（F1 が未実装のため、当面は projkey）。
