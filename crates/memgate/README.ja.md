# memgate

auto-memory ディレクトリ `~/.claude/projects/<slug>/memory/` への書き込みを検査する PreToolUse ゲート
（`Write|Edit|MultiEdit|NotebookEdit`）。ユーザー裁定 2026-12-13:
「memoryにいれる時点でルールとすべきものは実装してharnessによるhookなりルールなりSkillにする」
「ルールでないものはドキュメントにする」「memoryを10kb以下」。

## 検査すること（書き込み後の内容に対して）

- **R3 分類**: `MEMORY.md` 以外の memory は frontmatter の `metadata:` の内側に
  `enforced_by`（単一値またはリスト。各項目 `<kind> <target>` または `<kind>:<target>`、
  kind は `mechanism` / `backlog` / `doc`）か、`status: superseded` + 空でない `supersedes` を持つ。
  `status` は active / superseded / archived / handoff のみ。memory は `.md` のみ。
  `NotebookEdit` の対象が memory dir なら常に deny。
- **R4 実在**: 宣言した対象が書き込み時点で実在すること。実在しないと確かめられたら deny、
  確かめられない（cwd の repo の slug と memory dir の slug が不一致・git 管理外・`.backlog` 読めない）
  ときは `ask`（通過ではない）。`supersedes` 先は同じ memory dir に存在すること。
- **R6 索引**: `MEMORY.md` は先頭行の `# ` 見出し 1 つと `- [題](x.md)` 行だけ。リンク先は同じ dir の実在 `.md`。
- **R7 総量ラチェット**: memory dir 全体が 10240 バイトを超えている間、総量を増やす書き込みは deny、
  増やさない書き込みは allow。
- **R8 fail-closed**: 判定不能（payload・パス・IO・frontmatter・panic）は deny / exit 2。
  memory dir への書き込みでないと確かめられた呼び出しだけが無言（exit 0・出力なし）。

deny / ask / allow は `usage_log::record_verdict` で 1 呼び出し 1 行記録し、deny / ask は
入力そのものを `~/.memgate/blocks.jsonl` に残す。記録の失敗は判定を変えない。

## 範囲と限界（正直に）

- **Bash は見ない。** Bash 経路の memory 書き込みは blastguard の transcript-tree deny が閉じる
  （blastguard の memory 例外は Write / Edit / MultiEdit の各ツールだけに狭めた）。
- **`CLAUDE_CONFIG_DIR` で別の場所に置かれた memory は範囲外。** home 配下の既定位置
  `~/.claude/projects/<slug>/memory/` だけを対象にする（この環境変数は読まない）。範囲外であることを黙って
  抜け道にしないためここに書く。
- **memgate が証明するのは「宣言した対象が書き込み時点で実在する」ことまで**で、その mechanism が実際に
  規則を強制している・正しく動いていることは証明しない。実在検査は 1 回の観測で、後で対象が消えても
  再検査しない（TOCTOU）。`doc` の `#fragment` は取り除いてファイルの実在だけを見るので、見出しの
  実在は検査しない。「memgate が入ったので memory の規則はすべて強制されている」とは言えない。
- 既存の未分類 memory は一括で掃き出さない。書き込まれた（触られた）時点で分類義務が掛かる。
- GATE_CRATES には未登録（v1。modelguard と同じ）。
