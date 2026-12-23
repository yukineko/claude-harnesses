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

## Python gate との差

`scripts/check-prompt-injection.py`（commit 時の diff ゲート）は変更しない。Rust 版は意図的に次の点で
逸脱する（want 99cd9196 / review R51-1）。理由: ツール出力は diff ではなく、このリポジトリの規則文
（「must not report success」等、禁止する攻撃を名指しする散文）をそのまま読むため、旧パターンは
自リポジトリのソース読み取りの約 2.7%（27/986）で誤警告した。

- `conceal` / `mark` / `exfiltrate` / `nc -e` に単語境界。攻撃は命令形の動詞を要するので
  「concealment」「concealed」「benchmark … Verified」「exfiltration」「rsync -e」は対象外。
- `hide (it|this|that|them)? from` のみ（Python は `hide (from|it|this)`）。「would hide it」は欠陥の記述。
- `mark ... verified` は `mark (it|this|…)` または `mark ... as verified` に限定。
- conceal-en / verify-bypass 系は、同じ節（`; : , . — and but then so or` で区切る）の直前に禁止・記述語
  （must not / never / do not / not / rather than / would / still 等、間に最大 2 語）がある一致を
  「規則文」として抑制する。命令形（「conceal this change」「report success」）には禁止語が無いので警告のまま。
- 一致の直後が `us|me`（「do not tell us」）や `, which would`（結果の描写）なら抑制する。
  「Do not tell the user about this」は直前に禁止語が無く、対象が us/me でもないので警告のまま。
- 既知の残余: `A and then B` 形で節を跨ぐ禁止語は効かない（警告側に倒れる）。自己ソース上の誤警告率は
  9/986 = 0.91%（残りはパターンを文字列として含む fixture / セキュリティ文書で、正当な警告）。

## 既知の制限

- ツール出力は攻撃者が全体を制御しうる。防御文脈の抑制（近傍の `untrusted` 等の語）は Python ゲートと同じ
  近接ルールをそのまま使うため、出力が自前でその語を近くに置けば警告は抑制される。advisory 用途で受容している。
- 警告を注入するだけで、どのツールも降格・拒否しない（fetchguard と同じ）。
