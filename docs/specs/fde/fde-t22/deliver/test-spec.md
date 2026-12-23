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

- 対象リポジトリ: `fde-t22`
- 仕様 ID: `fde-t22`
- 仕様 fingerprint (sha256 の全 64 桁): `3d6535452035a6ed4bb6f5839b50ff4d47fe513f9d08541a2cf796556083a3ad`
- 仕様の証跡 ID: SPEC-3d6535452035

## 3. 試験項目

### R1

- 要件文 (SPEC-3d6535452035-R1): ``evidence の記録に、記録したマシンの OS（std::env::consts::OS の値）と記録時刻（unix 秒）を保存する。ledger の schema を 4 に上げる。schema 3 以前の記録は os・時刻が無いものとして読み、`fde report` に `os: unknown` と出す。``
- 受入基準:
  1. ``新しく記録した RED / GREEN / PASS の各記録が `os`（現在の OS 名）と `recorded_at`（unix 秒の整数）を持ち、ledger の schema が 4 である（記録ファイルを読み戻して確認）。`` (SPEC-3d6535452035-R1-A1)
  2. ``confinement を持つ記録を含む schema 3 の ledger を読める（corrupt にならない）。`fde report` は exit コードを変えず、その記録に `os: unknown` と出す。読み込み時の schema の昇格で、schema 3 の記録に os や recorded_at が補われない（書き直された ledger を読み戻して確認）。`` (SPEC-3d6535452035-R1-A2)
  3. `` `os` / `recorded_at` / `imported_from` を持つ記録が schema 3 以前の ledger にあれば corrupt（判定不能、exit 2）。confinement は schema 3 と 4 で許可する。 `` (SPEC-3d6535452035-R1-A3)
  4. `未知の schema（5 以上）の ledger は従来どおり判定不能（exit 2）。` (SPEC-3d6535452035-R1-A4)
  5. `` `platforms` を宣言した要件で、os が unknown の記録は、その要件の完了に数えない。platforms の無い要件では os unknown の記録も従来どおり数える。 `` (SPEC-3d6535452035-R1-A5)
  6. `` `fde report` の各記録の行に `os: <名前>` を出す。 `` (SPEC-3d6535452035-R1-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t22_r1_record_os` (失敗確認 EV-1 / 合格確認 EV-5)

### R2

- 要件文 (SPEC-3d6535452035-R2): `` `fde evidence export --out <FILE> [TARGET]` は、批准済み target の現在の epoch で数えられる記録（前の epoch から引き継いだ RED は除く）を、書き出し元の情報（spec fingerprint・ratified_head・os・ホスト名・fde の版・書き出し時刻）とともに 1 つの JSON ファイルに書き出す。 ``
- 受入基準:
  1. `批准済み target で export すると exit 0 で、FILE に schema 版・spec fingerprint・ratified_head・書き出し元の os とホスト名・fde の版・記録の配列（req / kind / cmd / cmd_redacted / exit_code / head / dirty / os / recorded_at / author / confinement / tdd_task）が入る。` (SPEC-3d6535452035-R2-A1)
  2. `未批准・未登録の target では exit 1 で何も書かない。数えられる記録が 0 件なら exit 1 で何も書かない。前の epoch から引き継いだ RED は書き出さない。` (SPEC-3d6535452035-R2-A2)
  3. `FILE が既に存在する（壊れた symlink を含む）、FILE が target の中、FILE が fde の state dir の中、FILE の親ディレクトリが無い、のどれかなら exit 1 で何も書かない（各 1 テスト。target・state dir の判定は親ディレクトリを canonicalize してから行う）。FILE は O_CREAT|O_EXCL|O_NOFOLLOW 相当で作る。` (SPEC-3d6535452035-R2-A3)
  4. ``書き出す cmd は秘密らしい引数だけを伏せる（fde deliver の伏せ字のうち秘密の置換。パスの置換はしない）。秘密を伏せた記録だけが `cmd_redacted: true` を持つ。`` (SPEC-3d6535452035-R2-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t22_r2_export` (失敗確認 EV-2 / 合格確認 EV-6)

### R3

- 要件文 (SPEC-3d6535452035-R3): `` `fde evidence import --file <FILE> [TARGET]` は、ファイルの全記録が検査をすべて通ったときだけ全件を取り込み（全件か無しか）、取り込んだ記録に `imported_from`（書き出し元の os・ホスト名・fde の版・書き出し元の ratified_head・ファイルの sha256）を付ける。取り込めるのは、要件の platforms が宣言されていて、そこに今の OS が含まれない要件（手元では実行できない要件）の記録だけである。取り込んだ記録は、その要件の完了判定にローカルの記録と同じ規則で数える。 ``
- 受入基準:
  1. ``マシン A を模した state dir（OS を macos として記録）で platforms = ["macos"] の要件の RED→GREEN を記録して export し、Linux 上のマシン B を模した別の state dir（同じ repo・同じ spec を批准済み）に import すると exit 0 で、B の `fde report` がその要件を RED then GREEN と示し、各記録に `imported_from` の os とホスト名が出る。`` (SPEC-3d6535452035-R3-A1)
  2. `platforms が無い要件、または platforms に今の OS を含む要件の記録を 1 件でも含むファイルは exit 1 で何も取り込まない（手元で取れる要件は手元の記録が要る）。` (SPEC-3d6535452035-R3-A2)
  3. `記録の os が、その要件の platforms に含まれない、今の OS と同じ、または unknown の記録を 1 件でも含むファイルは exit 1。ファイル全体の os と記録の os が食い違うファイルも exit 1。` (SPEC-3d6535452035-R3-A3)
  4. `今の OS が判定できない（platforms の語彙の外、platforms.rs が None を返す）ときは、どの記録も取り込まず exit 1。` (SPEC-3d6535452035-R3-A4)
  5. `記録の req が B の批准済み spec に無いファイルは exit 1。spec fingerprint が B の現在の批准と違うファイルは exit 1。` (SPEC-3d6535452035-R3-A5)
  6. `記録の head が B の repo に無いコミット、B の批准時 HEAD の子孫でない、または B の現在の HEAD の祖先でない記録を 1 件でも含むファイルは exit 1。git が答えられない（shallow 等）ときは exit 2。どちらも何も取り込まない。` (SPEC-3d6535452035-R3-A6)
  7. `記録の kind と exit_code が食い違う（RED で exit_code 0、GREEN または PASS で非 0）記録、または author が無い・空の記録を 1 件でも含むファイルは exit 1。取り込み後の台帳で、同じ CMD の GREEN の author が RED の author と同じになるなら exit 1。` (SPEC-3d6535452035-R3-A7)
  8. `cmd_redacted: true の記録を含むファイルは exit 1（伏せ字の CMD は組の判定に使えないため取り込まない）。` (SPEC-3d6535452035-R3-A8)
  9. `取り込む記録には B の現在の spec fingerprint と ratified_head を付ける。取り込み後の台帳を既存の評価（evaluate と履歴の検査）にかけ、判定が Known でなければ（未知の要件・順序の矛盾・RED 後の PASS など）exit 1 で何も書かない。記録はファイルの順に、既存の記録の後ろへ追記する。` (SPEC-3d6535452035-R3-A9)
  10. `記録が 0 件のファイルは exit 1。壊れた JSON・未知の schema・読めないファイル・通常ファイルでない（FIFO・ディレクトリ・symlink）・16 MiB を超えるファイルは exit 2。--file が fde の state dir の中なら exit 1。B の target が未批准・未登録なら exit 1。どれも何も取り込まない。` (SPEC-3d6535452035-R3-A10)
  11. `重複キーは (req, kind, cmd, exit_code, head, os, recorded_at, author, 書き出し元のホスト名)。同じファイルを 2 回 import すると 2 回目は exit 0 で増加 0。既に取り込んだ記録と新しい記録が混ざったファイルは、新しい記録だけを追加する。` (SPEC-3d6535452035-R3-A11)
  12. `import は既存の台帳の排他ロックと原子的な書き換えを使い、失敗しても台帳は import 前か後のどちらかの状態になる。` (SPEC-3d6535452035-R3-A12)
  13. ``B の `fde report` は、取り込んだ記録が 1 件でもあれば「取り込んだ記録: N 件（自己申告。fde は書き出し元での実行を確かめていない）」の節と、それに依存して完了した要件の一覧を出す。完了レビュー entry（postreview）にも同じ件数・要件・書き出し元の os とホスト名を載せる。fde deliver の納品文書には、取り込んだ記録に「取り込み（OS: <os>）」とだけ書き、ホスト名は書かない。`` (SPEC-3d6535452035-R3-A13)
  14. ``取り込んだ記録は evidence として数える: 取り込み後、証跡ゼロを条件とする `fde forget` の本人実行は許されない（ローカル記録があるときと同じ）。`` (SPEC-3d6535452035-R3-A14)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t22_r3_import` (失敗確認 EV-3 / 合格確認 EV-7)

### R4

- 要件文 (SPEC-3d6535452035-R4): ``fde gate は `fde evidence import` を state dir に書く操作として、批准済み target に対する単独呼び出しだけ許可する。`fde evidence export` は `--out` が target の外かつ state dir の外のときだけ許可する。SKILL.md と README.ja.md に export / import の手順を足す。``
- 受入基準:
  1. ``未批准の target を名指す `fde evidence import` は gate が拒否する。批准済み target への単独呼び出しは allow。連結・リダイレクト・置換を含む呼び出しは従来の判定。`` (SPEC-3d6535452035-R4-A1)
  2. `` `fde evidence export --out` が target の中・state dir の中を指すとき gate が拒否する。外なら allow。 `` (SPEC-3d6535452035-R4-A2)
  3. `SKILL.md（skills/fde/SKILL.md）と README.ja.md に、別 OS のマシンで記録 → export → ファイルを運ぶ（手段は範囲外）→ import の手順、取り込めるのは手元で実行できない要件だけであること、取り込んだ記録が自己申告であることを書く（文字列の存在を確かめるテスト）。` (SPEC-3d6535452035-R4-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t22_r4_gate_docs` (失敗確認 EV-4 / 合格確認 EV-8)
