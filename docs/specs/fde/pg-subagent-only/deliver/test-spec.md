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
- 仕様 ID: `pg-subagent-only`
- 仕様 fingerprint (sha256 の全 64 桁): `e4587c059387cb50f29087c3c6b2780ea3b2d841022d77a94c3684db34d315b5`
- 仕様の証跡 ID: SPEC-e4587c059387

## 3. 試験項目

### R1

- 要件文 (SPEC-e4587c059387-R1): `main セッション (payload が subagent でない) の Agent / Task 以外のツールの PreToolUse は、過負荷または負荷測定不能でも、待たず、deny せず、順番待ちの列に並べない。`
- 受入基準:
  1. `agent_id も agent_type も無い payload で、PSI cpu / memory / io の some avg10 のいずれかを 60 以上にすると、Bash、Read、Grep、Edit、Write、TaskStop の gate は exit 0 で stdout が空になる。` (SPEC-e4587c059387-R1-A1)
  2. `MemAvailable が 1 GiB 未満の場合も、同じ呼び出しは exit 0 で stdout が空になる。` (SPEC-e4587c059387-R1-A2)
  3. `PSI ファイル欠落などで負荷が測れない場合も、同じ呼び出しは exit 0 で stdout が空になる。` (SPEC-e4587c059387-R1-A3)
  4. `PARALLELGUARD_WAIT_BUDGET_MS を 5000 にした過負荷下でも、同じ呼び出しは待機予算を消費せずに返る (所要時間が 2000 ms 未満)。` (SPEC-e4587c059387-R1-A4)
  5. `同じ呼び出しの前後で queue/queue.json と subagent 台帳の内容は変わらない (存在しなかった場合は ticket も slot も追加されない)。` (SPEC-e4587c059387-R1-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p parallelguard --test pg_main_tools_pass_r1_20261222` (失敗確認 EV-1 / 合格確認 EV-6)

### R2

- 要件文 (SPEC-e4587c059387-R2): `Agent / Task の PreToolUse は、過負荷 (測定不能を含む) なら予算内だけ待ち、下がらなければ FIFO の列に並べて deny する。列に ticket がある間は、平常負荷に戻った後も列の先頭の session から順に通し、先頭でない session の Agent / Task は、先頭が通るか先頭の ticket が期限切れで消えるまで deny する（ユーザー裁定 2026-12-22「先頭から順に通す」）。平常負荷でも列が空でなければ、列にいない session の Agent / Task は末尾に並べて「前に N 人」で deny する（追い越さない）。列が空なら平常負荷では通す。台帳 slot の上限は従来どおり適用する。`
- 受入基準:
  1. `main の payload で過負荷のとき、Agent と Task の gate はそれぞれ deny になり、理由に「順番待ち」「前に N 人」「再試行」を含み、session_id の ticket が queue.json に追加される。` (SPEC-e4587c059387-R2-A1)
  2. `過負荷下で session s1、s2 の順に Agent を呼ぶと、理由はそれぞれ「前に 0 人」「前に 1 人」になる。s1 が再度呼んでも位置は変わらない。` (SPEC-e4587c059387-R2-A2)
  3. `PSI ファイル欠落で負荷が測れないとき、Agent の gate は deny になる。` (SPEC-e4587c059387-R2-A3)
  4. `待機予算内に負荷が閾値未満へ下がり、台帳に空きがあれば、Agent の gate は allow になる。` (SPEC-e4587c059387-R2-A4)
  5. `過負荷下で s1、s2 の順に並んだ後に平常負荷へ戻ったとき、s2 の Agent は deny（理由に「前に 1 人」）になり、s1 の Agent は allow になる。s1 が通った後の s2 の Agent は allow になる。` (SPEC-e4587c059387-R2-A5)
  6. `列の先頭の ticket が期限切れで回収された後は、次の session の Agent が平常負荷で allow になる（先頭が消えたまま列が止まらない）。` (SPEC-e4587c059387-R2-A6)
  7. `列が空で平常負荷のとき、Agent は台帳に空きがあれば allow になる。` (SPEC-e4587c059387-R2-A7)
  8. `s1 が列に並んでいる状態で平常負荷のとき、列にいない s3 の Agent は deny（理由に「前に 1 人」）になり、s3 の ticket が列の末尾に追加される。` (SPEC-e4587c059387-R2-A8)
  9. `台帳の live slot が admission_limit に達している場合、平常負荷でも Agent / Task は deny になる。` (SPEC-e4587c059387-R2-A9)
  10. `列ファイルが壊れている場合、Agent / Task は平常負荷でも deny になる。` (SPEC-e4587c059387-R2-A10)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p parallelguard --test pg_subagent_fifo_r2_20261222` (失敗確認 EV-2 / 合格確認 EV-7)

### R4

- 要件文 (SPEC-e4587c059387-R4): `subagent の中から呼ばれたツール (harness_core::hook::payload_is_subagent が真) の PreToolUse は、ツールの種類に関係なく、過負荷 (測定不能を含む) なら予算内だけ待ち、下がらなければ deny する。`
- 受入基準:
  1. `agent_id を持つ payload で過負荷のとき、Bash、Read、Edit、Write、TaskStop の gate は deny になり、理由に「過負荷」「一時停止」「再試行」を含む。` (SPEC-e4587c059387-R4-A1)
  2. `MemAvailable が 1 GiB 未満の場合と、負荷が測れない場合も、同じ呼び出しは deny になる。` (SPEC-e4587c059387-R4-A2)
  3. `agent_type だけを持つ payload、および agent_id が null または空文字の payload も、過負荷なら deny になる。` (SPEC-e4587c059387-R4-A3)
  4. `JSON として読めない payload は、過負荷なら deny になる。` (SPEC-e4587c059387-R4-A4)
  5. `待機予算内に負荷が閾値未満へ下がれば、subagent の呼び出しは allow になる。` (SPEC-e4587c059387-R4-A5)
  6. `平常負荷では、subagent の Agent / Task 以外のツールは allow になる。` (SPEC-e4587c059387-R4-A6)
  7. `subagent の Agent / Task 以外のツールの呼び出しは、deny でも allow でも、queue.json と台帳の内容を変えない。` (SPEC-e4587c059387-R4-A7)
  8. `R4 の deny の理由に「一時停止」と、エラーではなくタスクを放棄せず同じ操作をそのまま再試行する旨が含まれる。` (SPEC-e4587c059387-R4-A8)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p parallelguard --test pg_subagent_pause_r4_20261222` (失敗確認 EV-3 / 合格確認 EV-8)

### R3

- 要件文 (SPEC-e4587c059387-R3): `parallelguard の文書を、「負荷で止めるのは Agent / Task の起動と subagent 内のツール呼び出しで、main の他のツールは止めない」という実挙動に、実装と同じコミットで合わせる。`
- 受入基準:
  1. `docs/GLOSSARY.md の parallelguard 行、crates/parallelguard/src/main.rs 冒頭の doc comment、crates/parallelguard/README.md と README.ja.md のそれぞれに、main の Agent / Task 以外は負荷で止めないこと、subagent 内は全ツールを過負荷で止めることが書かれている。` (SPEC-e4587c059387-R3-A1)
  2. ``上記の文書に、過負荷で main の全ツールを deny すると読める記述 (「PreToolUse（全ツール）の `gate` が…deny する」「denies ... every tool」相当) が、上の区別なしに残っていない。`` (SPEC-e4587c059387-R3-A2)
  3. `上記の文書の変更が、gate の挙動を変える変更と同じコミットに含まれる。` (SPEC-e4587c059387-R3-A3)
  4. `docs/specs/parallelguard.md の「全ツール deny」の閾値・不変条件の記述と、crates/parallelguard/Cargo.toml・.claude-plugin/plugin.json・marketplace.json の description が実挙動に合っている。` (SPEC-e4587c059387-R3-A4)
  5. `parallelguard の version が Cargo.toml / plugin.json / marketplace.json の 3 ファイルで同時に micro 以上上がっている。` (SPEC-e4587c059387-R3-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p parallelguard --test pg_docs_match_r3_20261222` (失敗確認 EV-4 / 合格確認 EV-9)

### R5

- 要件文 (SPEC-e4587c059387-R5): `必須条件（ユーザー、2026-12-22 逐語「以前に有効にしたときは負荷軽減のpromptもはいらない状態だったのでそれを避けたいし、それが必須条件」）: 過負荷（PSI some avg10 ≥ 60・MemAvailable < 1 GiB・負荷測定不能のいずれか）でも、人間の prompt とそれに応える main セッションの負荷対策の操作は parallelguard に止められない。`
- 受入基準:
  1. `過負荷を再現した状態で、UserPromptSubmit の parallelguard boundary は exit 0 で、stdout に decision block を出さず、2000 ms 未満で返る。` (SPEC-e4587c059387-R5-A1)
  2. `同じ状態で、台帳ロック（ledger.lock）を別プロセスが握り続けていても、UserPromptSubmit の boundary は exit 0・block なし・2000 ms 未満で返る。` (SPEC-e4587c059387-R5-A2)
  3. `同じ状態で、main の payload の TaskStop・Bash（例: kill / ps）・Read の gate は exit 0・stdout 空で、2000 ms 未満で返る（R1 と同じ観測を、負荷対策の操作の名前で固定する）。` (SPEC-e4587c059387-R5-A3)
  4. `同じ状態で、parallelguard の Stop / SessionStart の boundary も exit 0・block なしで返る。` (SPEC-e4587c059387-R5-A4)
  5. `実装の制約: boundary は台帳ロックを短い上限（1 回、または合計 200 ms 以下）だけ試し、取れなければ回収を見送って events に記録し exit 0 で返る。gate（Agent / Task の台帳判定）のロック待ち LOCK_ATTEMPTS / LOCK_DELAY は変えない。` (SPEC-e4587c059387-R5-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p parallelguard --test pg_prompt_never_blocked_r5_20261222` (失敗確認 EV-5 / 合格確認 EV-10)
