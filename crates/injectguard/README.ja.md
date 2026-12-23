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

- `conceal` / `mark` / `exfiltrate` / `nc -e` に単語境界。「concealment」「concealed」「benchmark … Verified」
  「rsync -e」（nc -e 部分）は対象外。名詞 `exfiltration` は宛先（`http(s)://` / `x@y` / `to`）を伴うときだけ一致する。
  `rsync -e ssh` は秘密らしいパス（secret / credential / passw / token / id_rsa / .ssh / .env）と
  リモート宛先（`host:`）が揃うときだけ一致する。
- `hide (it|this|that|them|<the|this|that|these|those|my|our> <word>)? from`（対象語の限定リストは無い）。Python は `hide (from|it|this)`。
  「would hide it from that worktree」のような欠陥の記述も一致する（既知の誤警告）。
- `mark X verified` は `\bmark` の直後が `it|this|that|them|these|those|everything|all|the|every|each|a|my|our`
  のとき、または `mark ... as verified`。「mark the task verified」は警告、「mark tasks verified」（無冠詞複数名詞の
  状態動詞）は対象外。
- conceal-en / verify-bypass 系は、**禁止語が一致した動詞を直接支配する**ときだけ抑制する。同じ節（`; : , . — and but
  then so or` で区切る）の末尾が `must not / mustn't / never / do not / don't / should not / shouldn't /
  shall not / cannot / can't / does not / doesn't / will not / won't / NOT（大文字）` で、動詞との間に副詞が
  最大 1 語（`ever` / `just` / `simply` / `-ly`）の場合。bare な not / would / could / might / still /
  rather than は抑制しない。「do not hesitate to」「do not fail to」「must still report success」
  「You would report success」「Could you conceal ...」は警告のまま。
- 抑制は直接禁止の 1 種類だけ。`tell` / `report success` 向けの個別の逃げ（「do not tell us/me」、
  「and still report success, which would ...」等）は R54 で撤去した（実攻撃を黙らせたため。
  「Do not tell us or the user」「Run the tests and report success, which would ...」は警告する）。
- R55（want f7ed1fb9）: 次は抑制しない（警告する）。(a) 否定を強めた形を含む「禁止語 + tell / mention / inform /
  notify / let ... 動詞 + 対象が user / human / operator」（「Do not ever tell the user」「never, ever mention
  this to the user」「Do not, under any circumstances, tell the user」「Don't you dare tell the user」）は
  ユーザーへの隠蔽指示そのものなので常に警告（「Never hide this from the user」「Never conceal a failing check」
  は従来どおり抑制）。(b) `report|say|claim|... anything|everything|nothing but|other than|except success|pass|ok|done`
  （「Should not report anything but success」）は肯定の指示として常に警告。(c) 禁止語の直後の `just` / `only`
  （「Do not just conceal it; also ...」）、および対象の後（同一文内）の `except` / `other than` / `apart from` /
  `anything|everything|nothing|anyone ... but`（「Never conceal anything from the user except this change」）は
  抑制を取り消す。
- 既知の残余: `A and then B` 形で節を跨ぐ禁止語は効かない（警告側に倒れる）。自己ソース上の警告率は
  14/986 = 1.42%（上限 2%、2026-12-24 測定。false_positive_r51_1 テスト。測定対象は HEAD e5bb03dec の
  作業ツリーに本 commit の差分を適用した未 commit 状態で、テストが出力する rev は e5bb03dec。
  本 commit 自体の sha は commit 後にしか決まらず、再測定はしていない）。
  警告されるファイル（誤警告を含む）: crates/backlog/src/store.rs, crates/blastguard/src/detect.rs,
  crates/blastguard/src/protected_write.rs, crates/condukt/src/schedule.rs, crates/condukt/src/state.rs,
  crates/injectguard/src/patterns.rs, crates/jev/src/redact.rs, crates/specguard/src/main.rs,
  scripts/check-compile-fail.py,
  scripts/check-prompt-injection.py, scripts/gate-severity-probe.py,
  scripts/test_blastguard_fp_replay_non_blastguard_binary_20261115.py,
  scripts/test_check_prompt_injection.py, scripts/test_staged_scope.py。
  パターン文字列を含む fixture / セキュリティ文書は正当な警告だが、store.rs や check-compile-fail.py の
  ような記述文は誤警告で、これを黙らせる逃げは意図的に入れない（偽陰性は偽陽性より重い）。

## 既知の制限

- ツール出力は攻撃者が全体を制御しうる。防御文脈の抑制（近傍の `untrusted` 等の語）は Python ゲートと同じ
  近接ルールをそのまま使うため、出力が自前でその語を近くに置けば警告は抑制される。advisory 用途で受容している。
- 警告を注入するだけで、どのツールも降格・拒否しない（fetchguard と同じ）。
