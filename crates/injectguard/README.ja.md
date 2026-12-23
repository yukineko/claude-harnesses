# injectguard

`Read` / `Bash` / MCP ツール（`mcp__*`）の出力に埋め込まれた prompt-injection 文言を検出し、
モデルへ警告する PostToolUse hook（B7、`docs/DESIGN-client-delivery.md`）。
撤去済みの fetchguard（WebFetch/WebSearch 向け）の形に倣う。**advisory のみ**: ブロックせず、常に exit 0。

## 動作

- `injectguard post-tool-use` が stdin の PostToolUse payload を読む。
- 走査テキスト: Read は `tool_response.file.content`、Bash は `stdout` + `stderr`、MCP は `content[].text`
  （無ければ response 全体の JSON 文字列）。形が合わなければ response 全体を走査し、スキップはしない。
- パターン（concealment / verification-bypass / instruction-override / egress）と防御文脈の抑制は
  `scripts/check-prompt-injection.py` から移植（`src/patterns.rs` に対応 commit を記載）。commit 時の
  Python ゲートはそのまま残り、`scripts/tests/fixtures/injection_parity_corpus.json` で両者の一致を固定する。
- ヒット時は `additionalContext` に、ツール名・「untrusted」・一致した行（最大5件）を入れて警告する。
  `decision` キーは出さない。
- 警告は監査ログ（`harness_core::audit`、gate `injectguard`、outcome `warn`）にも追記する。
  追記に失敗したら、警告に「audit append FAILED」の行を足す（沈黙しない）。

## 沈黙が「問題なし」を意味しない場合

次はいずれも `additionalContext` で明示する。

- payload が JSON として読めない / `tool_response` が無い → 「NOT scanned」。
- 出力が 1 MiB を超える → 先頭 1 MiB だけ走査し、「truncated」と残りが未検査であることを明記。
- パターンのコンパイル失敗・クラッシュ → 「NOT scanned」。
- バイナリが無いホスト → `bin/injectguard` が同様の警告を返す。

## 既知の制限

- ツール出力は攻撃者が全体を制御しうる。防御文脈の抑制（近傍の `untrusted` 等の語）は Python ゲートと同じ
  近接ルールをそのまま使うため、出力が自前でその語を近くに置けば警告は抑制される。advisory 用途で受容している。
- 警告を注入するだけで、どのツールも降格・拒否しない（fetchguard と同じ）。
