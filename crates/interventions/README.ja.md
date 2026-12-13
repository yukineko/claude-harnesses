# interventions

人間（ユーザー）の介入を種類別に記録し、件数を出す介入台帳。自律性を上げる判断の実測入力になる
（上位: `docs/STRATEGY-fde-autonomy.md`、仕様: `docs/specs/interventions.md`）。

| kind | 意味 | 捕捉 |
|---|---|---|
| H1/H2/H6/H7 | 方向の裁定 / 仕様の批准 / 顧客対話 / 測れない問題の問い合わせ | 手動 `interventions record` |
| H3 | ゲートの Ask への回答 | 自動（PostToolUse `AskUserQuestion`） |
| H4 | ゲートの skip・`--no-verify` | 自動（PostToolUse `Bash`） |
| H5 | 出荷（`git push` / `git merge` / `rollout-plugins.sh`） | 自動（PostToolUse `Bash`） |
| D | AI の判断（測れないが可逆な決定。CLAUDE.md §2） | 手動 `interventions record --kind D --note ...`（`condukt policy answer --judgment-basis` が書く） |
| U | 未分類のユーザー発話 | 自動（UserPromptSubmit） |

## 使い方

```
interventions record --kind H1 --note "方向を裁定した" [--project <key>]
interventions report [--since 14d] [--project <key>] [--json]
```

- 保存先: `~/.interventions/log/YYYY-MM-DD.jsonl`（`INTERVENTIONS_DIR` で上書き）。
- hook は常に exit 0・stdout 無し。解釈できない payload は `parse:"undetermined"` で残し、捨てない。
- 書き込み失敗は `write-failures` に残る。`report` は読めない行・書き込み失敗があると
  `complete:false`・終了コード 2 になり、合計は `unknown` と表示する（0 件と読ませない）。
