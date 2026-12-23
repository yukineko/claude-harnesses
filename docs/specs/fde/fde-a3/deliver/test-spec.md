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

- 対象リポジトリ: `fde-t7`
- 仕様 ID: `fde-a3`
- 仕様 fingerprint (sha256 の全 64 桁): `005aef34afd08974d81e3beb0228e074419b19be737c224e21d6d1276d21e5b7`
- 仕様の証跡 ID: SPEC-005aef34afd0

## 3. 試験項目

### R1

- 要件文 (SPEC-005aef34afd0-R1): `` `fde baseline --cmd '<CMD>' [TARGET]` が、批准済み target に限り、evidence と同じ実行器で target root 上の CMD を実行し、CMD 出力の libtest 形式 `test <name> ... ok` / `... FAILED` 行を解析して、合格テスト名の集合・CMD の終了ステータス・現在の ratified HEAD・CMD を state dir の target 配下に baseline 記録として保存する。保存できたときだけ exit 0 とし、判定不能なら何も書かず非 0 で終わる。 ``
- 受入基準:
  1. ``批准済み target で、`test a::x ... ok` と `test a::y ... ok` を stdout に出して exit 0 で終わる CMD を渡すと、`fde baseline` は exit 0 で、state dir の target 配下に baseline 記録が作られる。記録には合格名集合 {a::x, a::y}、CMD の終了ステータス 0、記録時の ratified HEAD、CMD 文字列そのものが含まれる (記録ファイルを読み戻して検査できる)。`` (SPEC-005aef34afd0-R1-A1)
  2. ``CMD が `test a::x ... ok` と `test a::z ... FAILED` を出して非 0 で終わる場合、記録される合格名集合は {a::x} だけで、a::z は含まれず、記録の終了ステータスは CMD の実際の非 0 値である (exit 0 で記録できる)。`` (SPEC-005aef34afd0-R1-A2)
  3. ``未批准 (未登録・登録済みだが未批准・spec 変更後) の target に対して `fde baseline` を実行すると exit 非 0 で、baseline 記録が一切作られず、既存の記録があれば内容が変化しない。`` (SPEC-005aef34afd0-R1-A3)
  4. `CMD が実行不能 (シェルが exit 126/127 を返す、書込み閉じ込めが拒否される、空 CMD など) の場合、exit 非 0 で何も書かれない。` (SPEC-005aef34afd0-R1-A4)
  5. ``CMD の出力が解析不能、すなわち `test <name> ... ok` 行が 0 件で CMD が exit 0 のとき (例: `true`、`echo hello`)、exit 非 0 で何も書かれない。`test ... ok` が 0 件で CMD が非 0 のときも、比較の根拠となる合格集合が空なので exit 非 0 で何も書かれない (A1/A4)。`` (SPEC-005aef34afd0-R1-A5)
  6. `CMD の実行中に target の HEAD が動いた場合、evidence と同じく判定不能として exit 非 0 で何も書かれない。` (SPEC-005aef34afd0-R1-A6)
  7. `baseline の CMD は evidence の CMD と同じ閉じ込め (target root 外への書込み拒否) で動き、target root 外にファイルを書く CMD は evidence と同じ理由で拒否される (同一実行器であることの観測)。` (SPEC-005aef34afd0-R1-A7)
  8. `` `--cmd` を欠いた `fde baseline` は exit 非 0 で何も書かない。 `` (SPEC-005aef34afd0-R1-A8)
  9. ``baseline の CMD 出力に同名テストが ok と FAILED の両方で現れる場合、`fde baseline` は exit 非 0 で何も書かない (判定不能)。report 再実行側で同名が混在した場合も判定不能 (exit 2)。`` (SPEC-005aef34afd0-R1-A9)
  10. ``gate は未批准 target の Bash で `fde baseline` を拒否する (許可リストに加えない)。`` (SPEC-005aef34afd0-R1-A10)
  11. ``target の HEAD が ratified_head と異なる（前進後）とき、または作業ツリーが dirty なとき `fde baseline` は拒否し、既存の記録を変えない（各 1 テスト）`` (SPEC-005aef34afd0-R1-A11)
  12. `記録は ok 名集合に加え FAILED 名集合と CMD の終了ステータスを持つ` (SPEC-005aef34afd0-R1-A12)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test backlog_20261214_baseline_regression r1_` (失敗確認 EV-1 / 合格確認 EV-4)

### R2

- 要件文 (SPEC-005aef34afd0-R2): ``baseline 記録がある批准済み target に対して `fde report` は、report 評価時に同じ CMD を再実行し、記録時に ok だったテストのうち今 ok でないもの (FAILED または消失) を「回帰ベースライン: 退行」として逐語で列挙し、退行が 1 件でもあれば終了コードを非 0 にする。再実行が実行不能・解析不能なら exit 2 とする。退行が無ければ「回帰ベースライン: 退行なし (N 件比較)」と出す。``
- 受入基準:
  1. ``記録時の合格集合が {a::x, a::y} で、再実行が `test a::x ... ok` と `test a::y ... FAILED` を出すとき、report 本文に「回帰ベースライン: 退行」の行と a::y (FAILED) を列挙する行が出て、終了コードは非 0 である。`` (SPEC-005aef34afd0-R2-A1)
  2. `記録時 ok だったテスト a::y の行が再実行の出力から無くなった (消失) とき、a::y が「消失」として退行に列挙され、終了コードは非 0 である。` (SPEC-005aef34afd0-R2-A2)
  3. ``退行が 1 件でもあれば、report が本来 exit 0 (全要件 RED→GREEN の Clean) であっても終了コードは非 0 になる。この場合は report の verdict が Clean から Violation に変わるため、`postreview::ensure_recorded` による完了レビュー entry は記録されない (main.rs の `if matches!(r.verdict, Verdict::Clean(_))` 分岐に入らない)。`` (SPEC-005aef34afd0-R2-A3)
  4. `report が既に非 0 (未解決・未計測など) のとき、退行の有無にかかわらず終了コードは従来の値のまま据え置かれる (退行が加わっても値が変わらない)。` (SPEC-005aef34afd0-R2-A4)
  5. `記録時 ok だったテストがすべて再実行でも ok のとき、report 本文に「回帰ベースライン: 退行なし (N 件比較)」が出る。N は記録時の合格テスト数と一致する。新たに増えたテストは N に含めず、退行の原因にもならない。` (SPEC-005aef34afd0-R2-A5)
  6. ``再実行が実行不能 (exit 126/127・閉じ込め拒否) のとき、または `test ... ok` / `... FAILED` 行が 0 件で解析不能なとき、report の終了コードは 2 (EXIT_UNDETERMINED) で、「回帰ベースライン: 退行なし」とは出力されず、判定不能の理由が出る。他の要因で report が Clean でも 0 にならない。`` (SPEC-005aef34afd0-R2-A6)
  7. ``再実行の CMD 自身が非 0 で終わっても、`test ... ok` 行が解析できる限り、それだけでは判定不能にならず、比較結果 (退行あり/なし) で決まる (A6)。`` (SPEC-005aef34afd0-R2-A7)
  8. `baseline 記録はあるが target が未批准の場合、既存どおり「ratification: UNRATIFIED」の report になり、CMD は再実行されない (A4)。` (SPEC-005aef34afd0-R2-A8)
  9. `baseline 以外の evidence 判定が Clean でない（未完了の要件がある）とき、CMD は再実行されず、report 本文に「回帰ベースライン: 未実行 (未完了の要件あり)」と出て、終了コードは従来の値のまま。ただし stale と壊れた記録は再実行を要さないので、未完了でも判定し exit 2 にする（max(既存, 2)）` (SPEC-005aef34afd0-R2-A9)
  10. `baseline 記録の fingerprint または ratified_head が現在の批准と一致しない (再批准後の古い記録) とき、report は「未設定」ではなく「回帰ベースライン: stale」と出して exit 2 にする。` (SPEC-005aef34afd0-R2-A10)
  11. ``baseline の評価は `evidence::report` の内側で行い、退行は Verdict::Violation、判定不能・stale は Verdict::Undetermined にする。したがって stop-gate・push-grant(delegated)・deliver・intake done・完了レビュー entry（postreview）はすべて同じ判定を受け、判定不能のときも完了レビュー entry は書かれない（テスト: 判定不能で entry が無い）`` (SPEC-005aef34afd0-R2-A11)
  12. `CMD の再実行は、baseline 以外の evidence 判定が Clean のときだけ行う（未完了の要件がある間は再実行しない）` (SPEC-005aef34afd0-R2-A12)
  13. `再実行の結果は state dir に (baseline 記録の sha256, target HEAD) をキーとして保存し、同じキーで HEAD が同じかつ作業ツリーが clean の間は再実行せずその結果を使う（stop のたびに CMD を走らせない）。キーが違う・dirty・キャッシュが読めない・壊れているときは再実行する。キャッシュするのは完了した比較（退行あり・退行なし）だけで、判定不能はキャッシュしない。キャッシュを使ったときは report 本文に「キャッシュ使用 (HEAD <sha>)」と出す（命中・非命中で各 1 テスト）` (SPEC-005aef34afd0-R2-A13)
  14. ``stdout と stderr の両方からテスト行を読む。stderr だけにある `test <name> ... FAILED` も退行として数える（テスト 1 件）`` (SPEC-005aef34afd0-R2-A14)
  15. `同名のテストが ok と FAILED の両方で出たら判定不能（exit 2）（テスト 1 件）` (SPEC-005aef34afd0-R2-A15)
  16. ``解析した ok・FAILED・ignored の行数の合計が、出力中の全 `test result: ... N passed; M failed; K ignored` 行の N+M+K の総和と一致しなければ判定不能（exit 2）。テスト行があるのに `test result:` 行が 0 件のときも判定不能。テスト出力に紛れた偽の `test x ... ok` 行で退行を隠せない（各 1 テスト）`` (SPEC-005aef34afd0-R2-A16)
  17. `report の baseline 行に、記録時の CMD（逐語）・記録時 HEAD・baseline 時の FAILED 件数と終了ステータスを出す` (SPEC-005aef34afd0-R2-A17)
  18. ``再実行の前後で target の HEAD が変わった、または再実行がタイムアウトしたときは判定不能（exit 2）。`fde baseline` の clean 判定は CMD 実行の前に行い、実行後は HEAD 不変だけを要求する（CMD が gitignore 外にファイルを作っても記録は拒否しない）`` (SPEC-005aef34afd0-R2-A18)
  19. `終了コード: 判定不能は max(既存, 2)。退行は既存が 0 なら 1、それ以外は据え置き` (SPEC-005aef34afd0-R2-A19)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test backlog_20261214_baseline_regression r2_` (失敗確認 EV-2 / 合格確認 EV-5)

### R3

- 要件文 (SPEC-005aef34afd0-R3): ``baseline 記録が無い批准済み target に対して `fde report` は「回帰ベースライン: 未設定」と明示し、終了コードは従来のままとする。``
- 受入基準:
  1. ``baseline 記録が無い target で `fde report` を実行すると、出力に「回帰ベースライン: 未設定」の行が含まれる。CMD は実行されない。`` (SPEC-005aef34afd0-R3-A1)
  2. `baseline 記録が無い target での終了コードは、本変更前と同じ (全要件 RED→GREEN なら 0、未解決・未計測なら従来の非 0) で、「未設定」の表示によって変化しない。` (SPEC-005aef34afd0-R3-A2)
  3. `baseline 記録が壊れていて読めない・パースできない場合は「未設定」と扱わず、判定不能として exit 2 になる (3. 判定不能は制限側)。` (SPEC-005aef34afd0-R3-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test backlog_20261214_baseline_regression r3_` (失敗確認 EV-3 / 合格確認 EV-6)
