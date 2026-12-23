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

- 対象リポジトリ: `fde-t21`
- 仕様 ID: `fde-t21`
- 仕様 fingerprint (sha256 の全 64 桁): `a24e1117986803478d43bf53e46cdc70ca0d5f3634f6c1dd35af545553b5bb6f`
- 仕様の証跡 ID: SPEC-a24e11179868

## 3. 試験項目

### R1

- 要件文 (SPEC-a24e11179868-R1): ``spec の `[[requirement]]` は任意の `platforms`（値は `linux` / `macos` の配列）を持てる。宣言外の OS での `fde evidence red|green|pass` は CMD を実行せず何も記録せず exit 2、stderr 先頭 `fde: env-mismatch:`。（evidence 記録への実行 OS の保存と ledger の schema 版上げは T22 で行う。）`fde report` と `fde evidence verify` は、RED→GREEN が揃っておらず現在の OS で実行できない要件を、unresolved / unmeasured と別の節 `not runnable here (environment)` に出し、完了に数えない（exit 1）。RED→GREEN が揃った要件は OS に関係なく完了に数える。`platforms` を持たない要件の扱いは変わらない。``
- 受入基準:
  1. `` `platforms = ["macos"]` の要件に Linux で `fde evidence red` を実行すると exit 2、stderr が `fde: env-mismatch:` で始まり、CMD が実行されず（CMD が作るはずのファイルが無い）、evidence.json の記録が増えない。 `` (SPEC-a24e11179868-R1-A1)
  2. ``同じ状態で `fde report` は exit 1、`not runnable here (environment)` の節に要件 ID と `macos` が出て、その要件は unmeasured の節に出ない。`fde evidence verify` も exit 1 で同じ節を出す。`` (SPEC-a24e11179868-R1-A2)
  3. `状態ごとの期待（各 1 テスト。要件は platforms=[macos]、実行は Linux）: 記録なし → not runnable 節。RED→GREEN が揃った要件（ledger に直接用意した記録で模擬）→ 完了に数える。PASS のみ → 従来どおり PASS のみの扱い（完了にしない）。` (SPEC-a24e11179868-R1-A3)
  4. `` `platforms = ["linux"]` の要件は Linux で従来どおり RED→GREEN を記録でき完了に数える。evidence.json の schema は変えない。 `` (SPEC-a24e11179868-R1-A4)
  5. `` `platforms` が空配列・未知の OS 名・配列でない値の spec は `fde begin` が exit 2（後段が拒否する spec と同じ扱い、main.rs の契約表）で何も登録しない。begin と evidence / report は同じ読み取り関数を使う。現在の OS が linux / macos のどちらでもない・判定できないときは、platforms 付きの要件はすべて実行できない扱い（制限側）。 `` (SPEC-a24e11179868-R1-A5)
  6. ``stop-gate の block 理由に `not runnable here (` の行が要件 ID つきで出る（crates/fde/src/stop_gate.rs:67 の拾い出しに新節を足す）。`` (SPEC-a24e11179868-R1-A6)
  7. `` `fde run classify` は `fde: env-mismatch:` で始まる行（既存の env-not-ready と同じ先頭一致の流儀）を class `env-mismatch`、action `run-elsewhere` に分類する。既存の classify テストは変わらず通る。 `` (SPEC-a24e11179868-R1-A7)
  8. `` `platforms` を持たない既存 spec の登録・evidence・report の挙動は変わらない。main.rs の契約表と README.ja.md の spec 項目説明に `platforms` と `env-mismatch` を同じコミットで足す。 `` (SPEC-a24e11179868-R1-A8)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t21_r1_platforms` (失敗確認 EV-1 / 合格確認 EV-6)

### R2

- 要件文 (SPEC-a24e11179868-R2): ``fde の SKILL（crates/fde/skills/fde/SKILL.md）に、アプリをつくるときの環境依存の規則を入れる: (1) テスト作成者は、実行環境（OS・ビルド feature・外部ツール・権限など）に依存するテストを、その言語・テストランナーの理由つきスキップ（Rust の `#[cfg_attr(not(target_os = "macos"), ignore = "<理由>")]`、pytest の `skipif(reason=...)`、Jest の `test.skip` と理由コメント等）で書き、実行できない環境で早期 return して pass にしない。(2) OS に依存する要件は spec に `platforms` を宣言し、別 OS のマシンで記録する（記録の合算は T22 で実装予定。それまでは not runnable のまま完了にならない）。OS 以外の依存（feature・ツール等）は `platforms` では表せないので、理由つきスキップと報告で扱う。(3) 失敗が出たら、本物の失敗と判断する前に環境依存かどうかを分類し（`fde run classify`、action `run-elsewhere` を含む行動表）、環境依存は報告で「この環境では実行していない」と書く。``
- 受入基準:
  1. ``SKILL.md に上の (1)〜(3) を含む節がある。(1) は「早期 return して pass にしない」を逐語で含む。classify の行動表（SKILL と README）に `run-elsewhere` の行がある。テストで本文のキーワード（節見出し、`platforms`、`env-mismatch`、`run-elsewhere`、`理由つきスキップ`）を検査する。`` (SPEC-a24e11179868-R2-A1)
  2. `「早期 return して pass にする」テストの機械検出は今回作らない。backlog に p2 として起票する（CLAUDE.md §0）。` (SPEC-a24e11179868-R2-A2)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t21_r2_skill_rule` (失敗確認 EV-2 / 合格確認 EV-4)

### R3

- 要件文 (SPEC-a24e11179868-R3): ``harness で観測した環境依存の失敗を、理由つきの ignore で見える形に切り分ける（assert の意味は変えない）。対象: (a) macOS の chflags に依存する crates/backlog/tests/cli_contract.rs の claim_r_done_file_is_written_first・claim_r_a_crash_between_the_two_writes と crates/fde/tests/multisession_final.rs の forget_removes_registration_before_owner_json_and_never_orphans_a_registration は Linux で ignored（理由に macOS と chflags）。(b) cli_contract.rs の claim_r_the_ledger_directory_not_being_creatable は Linux で動く前半と chflags を使う後半に分け、前半は Linux で実行、後半だけを ignored にする。(c) crates/fde/tests/fix1_forget_order.rs はファイル全体が `#![cfg(target_os = "macos")]` で Linux では見えないので、Linux で ignored として出る目印のテストを 1 本足す（理由に macOS と chflags とファイル名）。(d) `--features test-grant-dir` が要る fde テストは、feature 無しで実測して落ちるテストを列挙し、それらを feature 無しで ignored（理由に `--features test-grant-dir`）にする。既に `#![cfg(feature = ...)]` で外しているファイルは変えない。(e) Mac での実行確認を backlog に起票する。``
- 受入基準:
  1. ``Linux で `cargo test -p backlog --test cli_contract` が exit 0 で、(a)(b) の対象が ignored として出る（`cargo test -p backlog --test cli_contract -- --list --ignored` に出る）。(b) の前半テストは Linux で実行され通る。`` (SPEC-a24e11179868-R3-A1)
  2. ``Linux で `cargo test -p fde --test multisession_final --test fix1_forget_order` が exit 0 で、(a)(c) の対象が ignored として出る。`` (SPEC-a24e11179868-R3-A2)
  3. ``feature 無しで `cargo test -p fde` の (d) の対象ファイルを実行すると exit 0 で、列挙したテストが ignored として出る。`--features test-grant-dir` 付きでは同じファイルの ignored が 0 件で全件実行される。列挙と実測結果をコミットメッセージに残す。`` (SPEC-a24e11179868-R3-A3)
  4. ``差分は属性の追加・(b) の分割・(c) の目印テストだけで、既存 assert の削除や期待値の変更が無い。check-test-weakening は `cfg_attr(..., ignore)` を数えない（scripts/check-test-weakening.py:164）ので、その通過を根拠にせず、レビューで diff を確認する。このゲートの穴は backlog に p2 で起票する。`` (SPEC-a24e11179868-R3-A4)
  5. `(e) の backlog 起票（Mac で ignored の対象を実行して確認する）がある。` (SPEC-a24e11179868-R3-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `bash scripts/fde-t21-r3-check.sh` (失敗確認 EV-3 / 合格確認 EV-5)
