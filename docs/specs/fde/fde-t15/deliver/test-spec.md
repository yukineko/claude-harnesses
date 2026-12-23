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

- 対象リポジトリ: `fde-t15`
- 仕様 ID: `fde-t15`
- 仕様 fingerprint (sha256 の全 64 桁): `1f6bf08a3d62fe179de1e4b3cc0f2d5d7fbabe2faf51fb512c7e39259f5ed598`
- 仕様の証跡 ID: SPEC-1f6bf08a3d62

## 3. 試験項目

### R1

- 要件文 (SPEC-1f6bf08a3d62-R1): ``spec の `[[requirement]]` は任意のキー `kind` を持てる。値は文字列 "guard" だけが有効。キーが無い要件は従来どおり（通常の要件）。`kind` が "guard" 以外の文字列・文字列でない値のときは判定不能で、`fde begin` / `fde intake` は exit 2 で何も登録しない（platforms と同じ扱い）。`begin`・`evidence`・`report`・`verify`・`deliver`・`run next` は同じ読み取り関数で、批准時の spec のバイト列から `kind` を読み、食い違わない。読めない・不正なら各コマンドとも判定不能（exit 2）で、通常の要件として扱わない。``
- 受入基準:
  1. `` `kind = "guard"` の要件を持つ spec は `fde begin` で登録できる（exit 0）。 `` (SPEC-1f6bf08a3d62-R1-A1)
  2. `` `kind = "other"`・`kind = 1`・`kind = ["guard"]` の spec は `fde begin` が exit 2 で何も登録しない（registration.json が作られない）。 `` (SPEC-1f6bf08a3d62-R1-A2)
  3. `` `kind` の無い spec は従来どおり登録できる。 `` (SPEC-1f6bf08a3d62-R1-A3)
  4. ``批准済み spec のバイト列に不正な `kind` がある状態（台帳と批准を直接 seed して作る）で、`fde report`・`fde evidence verify`・`fde evidence pass` が exit 2。`` (SPEC-1f6bf08a3d62-R1-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t15_r1_kind_parse` (失敗確認 EV-1 / 合格確認 EV-5)

### R2

- 要件文 (SPEC-1f6bf08a3d62-R2): `` `kind = "guard"` の要件は、現 epoch で数えられる PASS が 1 件以上あれば完了とする。RED→GREEN でも完了（従来どおり）。RED があって GREEN が無い guard 要件は従来どおり unresolved。証跡が無い guard 要件は unmeasured。通常の要件（kind 無し）の PASS のみは従来どおり未完了（`PASS only, never RED then GREEN`）。platforms を宣言した guard 要件の PASS は、T22 の規則（os が unknown の記録は数えない、取り込んだ記録は手元で実行できない要件だけ数える）に従う。 ``
- 受入基準:
  1. ``guard 要件 1 つだけの spec で PASS を記録すると、`fde evidence verify` と `fde report` が exit 0。`` (SPEC-1f6bf08a3d62-R2-A1)
  2. ``同じ spec で kind を外した（通常の要件）場合、PASS のみでは verify・report とも exit 1 で stderr に `PASS only, never RED then GREEN` が出る（従来どおり）。`` (SPEC-1f6bf08a3d62-R2-A2)
  3. `guard 要件で RED→GREEN を記録しても exit 0（完了）。RED だけなら exit 1 で unresolved に挙がる。証跡なしなら exit 1 で unmeasured に挙がる。` (SPEC-1f6bf08a3d62-R2-A3)
  4. `guard 要件と通常の要件が混在する spec で、guard は PASS、通常は PASS のみのとき、report は exit 1 で通常の要件だけを PASS only として挙げる。` (SPEC-1f6bf08a3d62-R2-A4)
  5. `platforms = ["macos"] の guard 要件に os 無しの PASS（schema 3 の記録）しか無いとき、Linux 上の report は完了に数えない。` (SPEC-1f6bf08a3d62-R2-A5)
  6. `` `fde deliver` は guard 要件が PASS で完了した spec でも納品文書を書く（report 0 のとき）。 `` (SPEC-1f6bf08a3d62-R2-A6)
  7. `` `fde run next` は PASS で完了した guard 要件を `parallel.red` にも `parallel.green` にも挙げない。 `` (SPEC-1f6bf08a3d62-R2-A7)
  8. ``通常の要件に PASS を記録したあと spec に `kind = "guard"` を足して再批准すると、その PASS は数えられず unmeasured（要件 fingerprint が変わる）。`` (SPEC-1f6bf08a3d62-R2-A8)
  9. ``guard 要件に RED を記録したあと spec から `kind` を外して再批准すると、その RED は引き継がれない（要件が変わった扱い）。`` (SPEC-1f6bf08a3d62-R2-A9)
  10. ``guard 要件に RED を記録したあとの `fde evidence pass` は従来どおり拒否（exit 1、`has a recorded RED`）。`` (SPEC-1f6bf08a3d62-R2-A10)
  11. ``guard 要件の最後の PASS が dirty（未コミットの作業ツリーで記録）のとき、report は完了に数えるが `fde deliver` は exit 1 で納品文書を書かない（dirty な最後の GREEN と同じ扱い）。`` (SPEC-1f6bf08a3d62-R2-A11)
  12. `platforms を宣言しない guard 要件では、os 無し（schema 3）の PASS も完了に数える（T22 の規則どおり）。` (SPEC-1f6bf08a3d62-R2-A12)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t15_r2_guard_completion` (失敗確認 EV-2 / 合格確認 EV-6)

### R3

- 要件文 (SPEC-1f6bf08a3d62-R3): ``表示: `fde report` の要件行で、guard 要件には `回帰ガード（PASS で完了）` と出す。deliver の test-report.md と traceability.csv にも guard であることを示す（test-report.md に `回帰ガード`、traceability.csv に列 `kind` を加え、guard は `guard`、通常は空）。完了レビュー entry（postreview）にも guard 要件の id を載せる。``
- 受入基準:
  1. ``guard 要件の report 出力に `回帰ガード（PASS で完了）` が含まれ、通常の要件の行には含まれない。`` (SPEC-1f6bf08a3d62-R3-A1)
  2. ``deliver の test-report.md に `回帰ガード` が含まれる。traceability.csv のヘッダに `kind` 列があり、guard 要件の行は `guard`、通常の要件は空。`` (SPEC-1f6bf08a3d62-R3-A2)
  3. ``postreview の review entry 本文に guard 要件の id と `回帰ガード` が含まれる。`` (SPEC-1f6bf08a3d62-R3-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t15_r3_guard_display --test deliver_documents --test deliver2_looks` (失敗確認 EV-3 / 合格確認 EV-7)

### R4

- 要件文 (SPEC-1f6bf08a3d62-R4): ``文書: crates/fde/skills/fde/SKILL.md と crates/fde/README.ja.md に、`kind = "guard"` の書き方、guard だけ PASS で完了に数えること、通常の要件は RED→GREEN が要ること、いつ guard にするか（既に満たされている性質を回帰から守るための要件に限る。新しい振る舞いは通常の要件にする）を書く。「PASS のみは完了ではない」「全要件 RED→GREEN」とだけ読める記述（README.ja.md の完了条件の説明、crates/fde/src/delegate.rs の `fully RED then GREEN` 等）は、guard の例外を併記して直す。``
- 受入基準:
  1. ``SKILL.md と README.ja.md の両方に `kind = "guard"` がある。`` (SPEC-1f6bf08a3d62-R4-A1)
  2. ``両方で、`kind = "guard"` と同じ段落に `PASS` と `RED` が出る（guard は PASS で完了、通常は RED→GREEN）。`` (SPEC-1f6bf08a3d62-R4-A2)
  3. ``両方で、`回帰` と `新しい` が同じ段落に出る（いつ guard にするか）。`` (SPEC-1f6bf08a3d62-R4-A3)
  4. ``crates/fde/src/delegate.rs で `fully RED then GREEN` を含む行の近傍（同じコメントブロック）に `guard` がある。README.ja.md の「全要件 RED→GREEN」を含む段落に `回帰ガード` がある。`` (SPEC-1f6bf08a3d62-R4-A4)
  5. ``R2 の dirty と deliver の受入、R3 の deliver の受入のテストは、guard 要件が PASS だけで完了した spec で組み、実装前に RED を観測する（deliver の現行実装は RED の CMD ごとに数えるので、PASS のみの guard は対象外になりうる: deliver.rs の `filter(|r| r.kind == Kind::Red)`）。`` (SPEC-1f6bf08a3d62-R4-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t15_r4_docs` (失敗確認 EV-4 / 合格確認 EV-8)
