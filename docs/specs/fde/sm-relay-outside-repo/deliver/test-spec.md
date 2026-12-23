# テスト仕様書

## 1. この文書について

この文書は、対象リポジトリの仕様(要件と受入基準)と、それぞれを確かめた試験コマンドをまとめたものです。fde というツールが取った記録から機械的に作られています。fde を知らなくても読めるように、用語を下に示します。

- **要件**: 仕様が定める、満たすべき条件です。要件 ID(例: R1)で区別します。
- **受入基準**: 要件を満たしたと判断するための条件です。要件ごとに番号を付けて並べます。
- **失敗確認(RED)**: 修正を入れる前に試験を実行し、期待どおり失敗することを確かめた記録です。
- **合格確認(GREEN)**: 失敗確認の後に同じ試験を実行し、合格することを確かめた記録です。
- **適合済み(PASS)**: 失敗確認を取らず、試験が合格することだけを確かめた記録です。すでに仕様に適合していたものに使います。
- **証跡 ID**: 記載を記録や仕様に結びつける ID です。`EV-<n>` は記録の ID で、n は記録簿の n 番目の記録を指します。`SPEC-<12 桁>` は仕様全体、後ろに要件 ID が付くものはその要件の文、さらに `-A<n>` が付くものは n 番目の受入基準を指します。
- **伏せ字**: 秘密の値や個人のパスを `[REDACTED]` の印や `~` などに置き換えること。既知の形式だけが対象で、完全ではありません。

## 2. 対象

- 対象リポジトリ: `session-562eca5f`
- 仕様 ID: `sm-relay-outside-repo`
- 仕様 fingerprint (sha256 の全 64 桁): `7d8d105cd15aaaf8bcbb035c6d630a153442045ba9ba38e65eab5ff1bc4b005c`
- 仕様の証跡 ID: SPEC-7d8d105cd15a

## 3. 試験項目

### R1

- 要件文 (SPEC-7d8d105cd15a-R1): ``session-master の PreToolUse gate は、SendMessage の payload の cwd のどの祖先にも `.git` が無い(git repo の外)場合でも、`to` が `main` か、Claude Code が transcript に記録した自セッションの subagent の agentId(type が user の行のトップレベル `toolUseResult.agentId`)と完全一致し、その行の tool_result の `tool_use_id` が同じ transcript 内の `name` が `Agent` または `Task` の tool_use の `id` を指すなら Allow する。transcript_path のファイル名(拡張子 .jsonl を除く)は payload の session_id と一致していなければならない。``
- 受入基準:
  1. ``cwd のどの祖先にも `.git` が無い payload(session_id あり、transcript_path のファイル名が `<session_id>.jsonl`)で、transcript に `type` が `user` で `toolUseResult.agentId` が `to` と完全一致する行があるとき、`session-master gate` は exit 0 で deny JSON を出力しない`` (SPEC-7d8d105cd15a-R1-A1)
  2. ``同じ条件で `to` に末尾の ` [ref]` や前後空白が付いていても、relay.rs の normalize_to で正規化した名前が一致すれば deny JSON を出力しない`` (SPEC-7d8d105cd15a-R1-A2)
  3. ``repo の外で、`to` が transcript の次の場所にしか現れないときは deny になる: Agent / Task の tool_use の `input.name`、SendMessage の tool_use の `input.to`、任意の tool_use の input の中の `agentId` / `agent_id` キー、`type` が `user` 以外の行の `toolUseResult.agentId`、message の本文テキスト`` (SPEC-7d8d105cd15a-R1-A3)
  4. ``repo の外で、transcript_path のファイル名が payload の session_id と一致しない(別セッションの transcript)とき、その transcript に一致する `toolUseResult.agentId` があっても deny になり、reason に「判定不能」を含む`` (SPEC-7d8d105cd15a-R1-A4)
  5. ``repo の外で、`type=user` の行の `toolUseResult.agentId` が `to` と一致しても、その行の tool_result の `tool_use_id` が Agent / Task 以外の tool_use(例: Bash、MCP の tool)を指す、または対応する tool_use が transcript に無いときは deny になる`` (SPEC-7d8d105cd15a-R1-A5)
  6. `` `.git` が読めないケースのテストは、権限が効かない実行者(root)で vacuous に pass しない: root ではテストが失敗するか、権限に依存しない再現(例: 読めない対象を指す gitfile、ディレクトリでない `.git`)を使う `` (SPEC-7d8d105cd15a-R1-A6)
  7. ``cwd の祖先に `.git` があるが読めない(権限が無い)、または gitfile が壊れている場合は、repo の外として扱わず従来どおり deny になる`` (SPEC-7d8d105cd15a-R1-A7)
  8. ``cwd が repo の外で `to` が `main`、または前後空白を付けた ` main ` のとき、transcript_path が無くても deny JSON を出力しない`` (SPEC-7d8d105cd15a-R1-A8)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p session-master --test relay_outside_repo_r1_20261222` (失敗確認 EV-1 / 合格確認 EV-4)

### R2

- 要件文 (SPEC-7d8d105cd15a-R2): `repo の外で確かめられない宛先や必須項目の欠けた SendMessage は従来どおり Deny し、repo 内の SendMessage の判定と repo の外の Bash の扱いは変えない。`
- 受入基準:
  1. ``cwd が repo の外で、transcript に `to` の該当がないとき deny JSON を出力し、reason に `判定不能` と `git repo が見つからない` の両方を含む`` (SPEC-7d8d105cd15a-R2-A1)
  2. ``cwd が repo の外で、payload に transcript_path が無いとき、または transcript_path のファイルを開けない・読めないとき、`to` が `main` でなければ deny JSON を出力し、reason に `判定不能` と `git repo が見つからない` を含む`` (SPEC-7d8d105cd15a-R2-A2)
  3. ``cwd が repo の外で、`to` が transcript の本文の文字列、または Agent / Task 以外の tool_use の `input.name` にだけ現れ、構造的な一致がないとき deny JSON を出力し、reason に `判定不能` と `git repo が見つからない` を含む`` (SPEC-7d8d105cd15a-R2-A3)
  4. ``cwd が repo の外で `to` が `Main` のように大文字小文字だけ `main` と異なり、transcript でも確かめられないとき deny JSON を出力する`` (SPEC-7d8d105cd15a-R2-A4)
  5. ``payload に session_id が無い、cwd が無い、`tool_input.to` が無いの各場合は、transcript に一致があっても deny JSON を出力する`` (SPEC-7d8d105cd15a-R2-A5)
  6. ``repo 内では、master からの SendMessage は Allow、member から別の member 宛ては Deny、member から master 宛てと `main` 宛ては Allow、未知の宛先は Deny のまま(既存の crates/session-master/tests/gate_relay.rs が pass する)`` (SPEC-7d8d105cd15a-R2-A6)
  7. ``repo の外の Bash で `git push` は Deny のまま、master 専用でない Bash は Allow のまま`` (SPEC-7d8d105cd15a-R2-A7)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):

### R3

- 要件文 (SPEC-7d8d105cd15a-R3): `session-master と fde の文書を、repo の外の SendMessage の実挙動に R1 の実装と同じ commit で合わせ、両 plugin の version を 3 ファイル lockstep で上げる。`
- 受入基準:
  1. ``crates/session-master/README.ja.md の判定不能表(repo が見つからない行と SendMessage の行)と SendMessage の規則の節の両方に、repo の外でも自セッションの subagent 宛てと `main` 宛ては通り、それ以外は Deny される旨が書かれている`` (SPEC-7d8d105cd15a-R3-A1)
  2. `crates/session-master/skills/session-master/SKILL.md の判定不能の説明に同じ旨が書かれている` (SPEC-7d8d105cd15a-R3-A2)
  3. `crates/session-master/src/gate.rs と src/relay.rs の module doc のそれぞれに同じ旨が書かれている` (SPEC-7d8d105cd15a-R3-A3)
  4. ``crates/fde/skills/fde/SKILL.md と crates/fde/README.ja.md の `cd /tmp` の案内の両方に、repo の外では他セッション宛ての SendMessage が session-master に Deny される(自分の subagent 宛ては通る)旨が書かれている`` (SPEC-7d8d105cd15a-R3-A4)
  5. `session-master の version が 0.1.44 より大きく、Cargo.toml・.claude-plugin/plugin.json・marketplace.json の当該エントリで一致する` (SPEC-7d8d105cd15a-R3-A5)
  6. `fde の version が 0.1.339 より大きく、Cargo.toml・.claude-plugin/plugin.json・marketplace.json の当該エントリで一致する` (SPEC-7d8d105cd15a-R3-A6)
  7. `R1 の挙動を実装する commit に、上の文書変更が含まれる` (SPEC-7d8d105cd15a-R3-A7)
  8. `crates/session-master 配下で「repo が見つからない」または「判定不能」と SendMessage の Deny を結び付けて書いている文書・ヘルプ文字列（README.md を含む）は、すべて上と同じ旨に直っている（実装者が grep で網羅し、直した一覧をコミットメッセージに書く）` (SPEC-7d8d105cd15a-R3-A8)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p session-master --test relay_outside_repo_r3_docs_20261222` (失敗確認 EV-3 / 合格確認 EV-6)
