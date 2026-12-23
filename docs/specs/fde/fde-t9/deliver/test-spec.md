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

- 対象リポジトリ: `fde-t9`
- 仕様 ID: `fde-t9`
- 仕様 fingerprint (sha256 の全 64 桁): `af8698ac23d24e3f95dba158aa9331d122d6cc155efea0c2dd7cdfca191686aa`
- 仕様の証跡 ID: SPEC-af8698ac23d2

## 3. 試験項目

### R1

- 要件文 (SPEC-af8698ac23d2-R1): `` `hypothesis measure <ID>` は、仮説に保存された measure-cmd を `sh -c` で実行し、終了ステータスを先に判定してから、stdout の最後の空でない行（空白だけの行は空とみなす）`metric=value`（metric は英数字と `_`・`.`・`-`、value は `^-?[0-9]+(\.[0-9]+)?$` に一致する 10 進数。`inf`・`NaN`・指数表記・空白入りは不可）を、事前登録の success 基準・kill 基準（`<metric> <op> <number>`、op は `>=` `<=` `>` `<` `==`）と照合する。success を満たし kill に当たらない → validated にして exit 0。kill に当たり success を満たさない → rejected にして exit 0。どちらでもない → 状態を変えず exit 1。stdout に JSON（`result` = `validated` | `rejected` | `unchanged`、`metric`、`value`）を出す。対象は awaiting-measurement の仮説だけ（出荷してから測る。open・validated・rejected の仮説は exit 1 で変えない）。success と kill は同じ metric を持つこと（違えば exit 2）。validated・rejected の記録には metric=value と measure-cmd を証拠として hypotheses.toml に残す（reject は reason に入れる）。CMD の実行中はストアのロックを持たない: 実行前に読んでロックを放し、実行後にロックを取り直して再読込し、仮説の状態・基準・measure-cmd が実行前と同じときだけ書く（変わっていれば exit 2、何も書かない）。`==` の比較は既存の基準の比較（f64::EPSILON）をそのまま使う。判定不能は exit 2 で状態を一切変えない: 仮説が無い、measure-cmd が無い、success と kill のどちらかが未登録、基準が読めない（threshold が有限の 10 進数でない〈`NaN`・`inf` を含む〉ものも読めないとみなす）、CMD の exit≠0、シグナルで死んだ、最後の行が `metric=value` でない、value が数でない、metric 名が基準の metric と違う、success と kill の両方に当たる、success と kill の metric が違う。 ``
- 受入基準:
  1. ``measure-cmd が `echo activation=0.5`、success `activation >= 0.4`、kill `activation <= 0.2` の仮説: exit 0、result validated、`hypothesis list --json` で validated になり、hypotheses.toml に `activation=0.5` と measure-cmd が残る（rejected は reason に残る）。`` (SPEC-af8698ac23d2-R1-A1)
  2. ``同じ基準で `echo activation=0.1`: exit 0、rejected。`echo activation=0.3`: exit 1、状態は変わらない。`` (SPEC-af8698ac23d2-R1-A2)
  3. ``CMD が `exit 3`、CMD が自分を SIGKILL する、最後の行が `hello`、`activation=abc`、metric 名が `retention=0.9`: それぞれ exit 2 で、状態と記録ファイルのバイトが変わらない（各 1 テスト）。`` (SPEC-af8698ac23d2-R1-A3)
  4. ``measure-cmd が無い・success が無い・kill が無い・基準が `activation ~ 0.4` のように読めない（add は読めない基準を拒むので、テストは hypotheses.toml を直接書き換えて作る）: exit 2、状態不変（各 1 テスト）。`` (SPEC-af8698ac23d2-R1-A4)
  5. ``success と kill の両方に当たる基準（success `activation >= 0.1`、kill `activation <= 0.9`、値 0.5）: exit 2、状態不変。`` (SPEC-af8698ac23d2-R1-A5)
  6. `既に validated の仮説・open の仮説に measure: exit 1、状態不変（各 1 テスト）。存在しない id: exit 2。` (SPEC-af8698ac23d2-R1-A6)
  7. ``value が `inf`・`NaN`・`1e3`、および末尾に空白や CR が付いた `activation=0.5 `・`activation=0.5\r`: exit 2、状態不変（各 1 テスト）。`` (SPEC-af8698ac23d2-R1-A7)
  8. ``hypotheses.toml を直接書き換えて success の threshold を `NaN`、kill の threshold を `inf` にした仮説: それぞれ exit 2、状態不変。`` (SPEC-af8698ac23d2-R1-A8)
  9. ``success `a >= 1`・kill `b <= 0`・出力 `a=2`: exit 2、状態不変。`` (SPEC-af8698ac23d2-R1-A9)
  10. ``measure-cmd の実行中に別プロセスが同じ仮説を reject した（CMD の中で `hypothesis reject` を呼ぶ）: measure は exit 2 で、仮説は rejected のまま上書きされない。CMD の中の hypothesis 呼び出しがロックで詰まらない。`` (SPEC-af8698ac23d2-R1-A10)
  11. `stdout の最後の行の後に空行があっても、最後の空でない行を使う。` (SPEC-af8698ac23d2-R1-A11)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p hypothesis --test t9_r1_measure` (失敗確認 EV-1 / 合格確認 EV-6)

### R2

- 要件文 (SPEC-af8698ac23d2-R2): `` `fde intake done` は、`fde report` が 0 で `backlog done` が成功した後、intake.json の tags に `hyp:<ID>` があれば、その ID ごとに `hypothesis await-measurement <ID> --run <RUN>` を 1 回呼ぶ（RUN は fde の spec id）。validate・reject は呼ばない。`hypothesis await-measurement` は validated・rejected の仮説を変えずに exit 2 で拒否するよう直す（確定した結論を上書きしない。open と awaiting-measurement は従来どおり）。hypothesis が PATH に無い・exit≠0・`hyp:` の ID が空 → `intake done` は exit 2 で、理由を逐語で出し、backlog done が済んでいることも stderr に書く。report≠0 なら呼ばない。tags に `hyp:` が無ければ呼ばない。tags が判定不能（intake.json の `tags_undetermined`）なら backlog done を呼ばずに exit 2 で、書き戻し先が判定できないことを書く（供給源なしに倒さない）。書き戻しが失敗したときは、人が手で実行できる正確なコマンド（`hypothesis await-measurement <ID> --run <RUN>`）を stderr に出す。backlog done の前に事前確認をする: 書き戻し先の実行ファイルが見つからない、tags が判定不能、`hyp:` の ID が空なら、backlog done を呼ばずに exit 2。hypothesis は `hypothesis` の実行ファイルを harness_core::plugin_bin と同じ探し方で見つける（hook と同じく PATH に plugin の bin が無い前提）。 ``
- 受入基準:
  1. ``fake `backlog` と fake `hypothesis`（呼び出しを記録するスクリプト）を置き、report 0・tags `["hyp:abc123"]` の target: `hypothesis await-measurement abc123 --run fde-...` がちょうど 1 回、validate・reject は 0 回。intake done は exit 0。`` (SPEC-af8698ac23d2-R2-A1)
  2. `report≠0: hypothesis は呼ばれない（backlog done も呼ばれない、従来どおり）。` (SPEC-af8698ac23d2-R2-A2)
  3. `tags に hyp が無い: hypothesis は呼ばれない。` (SPEC-af8698ac23d2-R2-A3)
  4. ``fake hypothesis が exit 1: intake done は exit 2、stderr に hypothesis の出力、backlog done 済みの旨、手で実行するコマンド `hypothesis await-measurement abc123 --run ...`。`` (SPEC-af8698ac23d2-R2-A4)
  5. `hypothesis が見つからない: backlog done を呼ばずに exit 2。` (SPEC-af8698ac23d2-R2-A5)
  6. `tags_undetermined の intake.json: backlog done を呼ばずに exit 2、stderr に tags が判定できない旨。` (SPEC-af8698ac23d2-R2-A6)
  7. ``本物の hypothesis で、validated の仮説に `hypothesis await-measurement ID --run X`: exit 2、状態は validated のまま。rejected も同じ。`` (SPEC-af8698ac23d2-R2-A7)
  8. ``tags `["hyp:"]`（空 ID）: backlog done を呼ばずに exit 2。`` (SPEC-af8698ac23d2-R2-A8)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t9_r2_intake_done_hyp` (失敗確認 EV-2 / 合格確認 EV-7)
  - `cargo test -p hypothesis --test t9_r2_await_refuses_decided` (失敗確認 EV-3 / 合格確認 EV-8)

### R3

- 要件文 (SPEC-af8698ac23d2-R3): `` `fde intake done` は、report 0 で backlog done が成功した後、tags に `compass` があれば `compass suggest-verdict --tests-delta <N> --regressions 0`（N = 現 epoch で GREEN を持つ要件の数）を実行し、その JSON の `suggested` を verdict として `compass outcome --verdict <suggested> --evidence <要約>` を記録する。要約には fde の spec id、GREEN を持つ要件 id と、その GREEN の CMD を含める。compass はセッションの project（intake.json の backlog を実行したディレクトリ）で実行する。backlog done の前の事前確認: compass の実行ファイルが見つからない、または backlog を実行したディレクトリに `.compass/charter.md` が無いなら、backlog done を呼ばずに exit 2。backlog done の後で、どちらかが exit≠0・suggest-verdict の出力が読めない（`suggested` が forward/unchanged/backward でない）→ exit 2（黙って成功にしない）、backlog done 済みの旨と、手で実行する `compass outcome --verdict ... --evidence ...` の正確なコマンドも stderr に書く。tags に compass が無ければ呼ばない。`hyp:` と `compass` の両方があれば両方行う。 ``
- 受入基準:
  1. ``fake `compass` で、report 0・tags `["compass"]`・GREEN の要件 2 つ: suggest-verdict に `--tests-delta 2 --regressions 0`、outcome に suggest-verdict の verdict と、evidence に両要件 id と GREEN の CMD が入る。exit 0。`` (SPEC-af8698ac23d2-R3-A1)
  2. `tags に compass が無い: compass は呼ばれない。` (SPEC-af8698ac23d2-R3-A2)
  3. ``fake compass の suggest-verdict が exit 1、outcome が exit 1、suggest-verdict の出力が `{"suggested":"maybe"}`: それぞれ exit 2（各 1 テスト）、stderr に backlog done 済みの旨。`` (SPEC-af8698ac23d2-R3-A3)
  4. ``tags `["hyp:abc", "compass"]`: hypothesis と compass の両方が呼ばれる。`` (SPEC-af8698ac23d2-R3-A4)
  5. ``backlog を実行したディレクトリに `.compass/charter.md` が無い: backlog done を呼ばずに exit 2。`` (SPEC-af8698ac23d2-R3-A5)
  6. ``outcome が exit 1 のとき stderr に手で実行する `compass outcome --verdict` のコマンドがある。`` (SPEC-af8698ac23d2-R3-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t9_r3_intake_done_compass` (失敗確認 EV-4 / 合格確認 EV-9)

### R4

- 要件文 (SPEC-af8698ac23d2-R4): ``文書: crates/hypothesis の README（日本語版があればそれ）に `hypothesis measure` の使い方と終了コード、基準の書式を書く。crates/fde/README.ja.md と crates/fde/skills/loop/SKILL.md に、intake done の書き戻し（hyp: → await-measurement、compass → outcome）と、失敗時は exit 2 で backlog done 済みであることを書く。docs/DESIGN-fde-stage4-sources.md の piece 2・4・5 の状態を「済」にする。hypothesis の README に、metric に空白を含む既存の基準は measure では常に exit 2 になることを書く。触った plugin（hypothesis・fde）は version を micro 上げ、3 ファイルを揃える。``
- 受入基準:
  1. ``hypothesis の README に `hypothesis measure` と `metric=value` がある。`` (SPEC-af8698ac23d2-R4-A1)
  2. ``fde の README.ja.md と loop の SKILL.md に `await-measurement` と `compass outcome` がある。`` (SPEC-af8698ac23d2-R4-A2)
  3. ``DESIGN-fde-stage4-sources.md の piece 2・4・5 の行の状態列が `済`。`` (SPEC-af8698ac23d2-R4-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p hypothesis --test t9_r4_docs` (失敗確認 EV-5 / 合格確認 EV-10)
