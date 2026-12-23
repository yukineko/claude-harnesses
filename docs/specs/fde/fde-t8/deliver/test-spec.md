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

- 対象リポジトリ: `fde-t8`
- 仕様 ID: `fde-t8`
- 仕様 fingerprint (sha256 の全 64 桁): `b10871346d2c38e3f0a8f67ee30e684a2dee37e2c7daab16e0876dfb77f70a9c`
- 仕様の証跡 ID: SPEC-b10871346d2c

## 3. 試験項目

### R1

- 要件文 (SPEC-b10871346d2c-R1): `` `fde run stall [TARGET]` は、登録済みで未完了の target が停滞しているかを判定し、JSON を stdout に出す。停滞は次のどれか 1 つ以上: (a) 進捗なし — 最後の進捗時刻から現在まで idle 上限を超えた。最後の進捗時刻 = max(登録時刻 `registered_at`, 現 epoch の evidence 記録〈RED・GREEN・PASS のどれも数える。author・セッションは問わない。`imported_from` を持つ取り込み記録と `recorded_at` を持たない記録は数えない〉の `recorded_at` の最大値)。(b) 連続失敗 — `fde run classify` の streak 記録が現 epoch のもので、その count が `classify::shrinks` で shrink になる。streak は直近の 1 要件だけを持つので、検出できるのもその 1 要件だけ。JSON のキーは `stalled`（bool）、`reasons`（各要素 `kind` = `idle` | `repeated_failure`、`idle` は `idle_secs` と `since`、`repeated_failure` は `req` と `count`）、`last_progress_at`（unix 秒）、`idle_limit_secs`。終了コードは 0 = 停滞なし、1 = 停滞あり、2 = 判定不能。完了済み（report と同じ完了判定で完了）の target は停滞なし（exit 0、`stalled: false`）。完了判定は report と共有する副作用のない関数で行い、stall は review entry を記録しない（report の完了時の記録処理を呼ばない）。判定不能（exit 2、停滞なしに倒さない）: 未登録（stderr に `is not registered`）、登録時刻が無い・読めない、台帳が読めない・壊れている、streak 記録が読めない・壊れている（無いのは「連続失敗なし」）、現在時刻が取れない、最後の進捗時刻が現在より未来、idle 上限が不正（R2）、批准済みなのに現 epoch が決まらない。未批准の target は epoch を持たないので、(a) は登録時刻だけで数え、(b) は出さない（classify は批准前は記録されない）。批准が遅い target は、批准直後に記録が無ければ登録時刻からの idle で停滞と出うる（A2 で許容。表示だけで block は増えない）。 ``
- 受入基準:
  1. ``批准済み・未完了で、最後の記録の recorded_at が idle 上限より古い target: exit 1、reasons に kind `idle`、idle_secs が上限より大きい。`` (SPEC-b10871346d2c-R1-A1)
  2. ``同じ target で最後の記録が上限以内: exit 0、`stalled: false`。`` (SPEC-b10871346d2c-R1-A2)
  3. `記録が無い target は登録時刻から idle を数える（登録時刻が上限より古ければ exit 1、新しければ exit 0）。` (SPEC-b10871346d2c-R1-A3)
  4. ``上限より古い通常の記録と、上限以内の `imported_from` 付きの記録だけがある target: 取り込み記録は数えず exit 1（idle）。`` (SPEC-b10871346d2c-R1-A4)
  5. ``現 epoch の streak の count が shrink の閾値に達している target（要件 R1）: exit 1、reasons に kind `repeated_failure`、req `R1`、count。閾値未満なら repeated_failure は出ない。streak の epoch が現 epoch と違えば repeated_failure は出ない。`` (SPEC-b10871346d2c-R1-A5)
  6. `streak 記録が壊れている（JSON でない）: exit 2。` (SPEC-b10871346d2c-R1-A6)
  7. ``完了済み（report 0）の target: exit 0、`stalled: false`。stall の実行で review entry が増えない（stall 前後で `fde status` の entry 表示が変わらない、または完了レビューの記録処理が呼ばれないことを観測するテスト）。`` (SPEC-b10871346d2c-R1-A7)
  8. ``未登録: exit 2、stderr に `is not registered`。`` (SPEC-b10871346d2c-R1-A8)
  9. `未批准の target: 登録時刻が上限より古ければ exit 1（idle）、新しければ exit 0。批准済みで現 epoch が決まらない（批准記録が壊れている）target: exit 2。` (SPEC-b10871346d2c-R1-A9)
  10. ``台帳が壊れている: exit 2。最後の進捗時刻が現在より未来（`FDE_TEST_NOW` を記録より前にする）: exit 2。`` (SPEC-b10871346d2c-R1-A10)
  11. ``現在時刻はテスト専用の cargo feature `test-clock`（既定で無効）の下でだけ、環境変数 `FDE_TEST_NOW`（unix 秒）で差し替えられる。既定ビルドでは環境変数を付けても無視される（`#[cfg(not(feature = "test-clock"))]` のテストで固定）。`` (SPEC-b10871346d2c-R1-A11)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-clock --test t8_r1_stall` (失敗確認 EV-1 / 合格確認 EV-6)
  - `cargo test -p fde --test t8_r1_stall --test t8_r3_stall_display` (失敗確認 EV-5 / 合格確認 EV-7)

### R2

- 要件文 (SPEC-b10871346d2c-R2): ``idle 上限は既定 3600 秒。人間が target.toml の `[stall] idle_secs = N` で変えられる（モデルは target.toml を書けない、従来どおり）。有効範囲は 300〜86400 の整数（両端を含む）。範囲外・整数でない（浮動小数・文字列・負数）・`stall` が表でない・読めない値は判定不能（exit 2）で、既定値に倒さない。`[stall]` を持つ target.toml でも、他のコマンド（evidence・ratify --delegated 等）の target.toml の読み取りは失敗しない。``
- 受入基準:
  1. `target.toml が無い・[stall] が無いとき idle_limit_secs は 3600。` (SPEC-b10871346d2c-R2-A1)
  2. `` `[stall] idle_secs = 600` のとき idle_limit_secs は 600 で、判定もそれに従う。 `` (SPEC-b10871346d2c-R2-A2)
  3. `` `idle_secs = 300` と `idle_secs = 86400` は受け付ける。 `` (SPEC-b10871346d2c-R2-A3)
  4. `` `idle_secs = 299`、`86401`、`-5`、`600.0`、`"x"`、および `stall = 5`（表でない）は exit 2（各 1 テスト）。 `` (SPEC-b10871346d2c-R2-A4)
  5. `` `[stall] idle_secs = 600` を持つ target.toml の target で `fde evidence red` が従来どおり記録できる（target.toml の他の読み手が [stall] で失敗しない）。 `` (SPEC-b10871346d2c-R2-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-clock --test t8_r2_stall_limit` (失敗確認 EV-2 / 合格確認 EV-8)

### R3

- 要件文 (SPEC-b10871346d2c-R3): ``表示: `fde report` は未完了の target で停滞していれば `停滞:` で始まる行に理由（idle なら経過分数、repeated_failure なら要件と回数）を出す。停滞が判定不能なら `停滞: 判定不能` と理由を出す。report の終了コードは変えない。`fde stop-gate` が未完了 target で block するときの理由にも同じ行を含める。``
- 受入基準:
  1. ``idle で停滞した未完了 target の `fde report` 出力に `停滞:` で始まる行があり、終了コードは停滞が無い場合と同じ（1）。`` (SPEC-b10871346d2c-R3-A1)
  2. ``停滞していない未完了 target の report に `停滞:` の行は無い。`` (SPEC-b10871346d2c-R3-A2)
  3. ``停滞の判定が不能（streak 記録が壊れている）な未完了 target の report に `停滞: 判定不能` があり、終了コードは 1 のまま。`` (SPEC-b10871346d2c-R3-A3)
  4. ``停滞した未完了 target を持つセッションの stop-gate の block 理由に `停滞:` が含まれる。`` (SPEC-b10871346d2c-R3-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-clock --test t8_r3_stall_display` (失敗確認 EV-3 / 合格確認 EV-9)

### R4

- 要件文 (SPEC-b10871346d2c-R4): ``文書: SKILL.md と README.ja.md に `fde run stall` の用途（無人実行の監督で止まっている target を見つける）、終了コード、停滞の 2 種類（idle・repeated_failure）、`[stall] idle_secs`、判定不能を停滞なしに倒さないことを書く。/fde:loop の skill（crates/fde/skills/loop/SKILL.md）に、各課題の区切りで `fde run stall` を見て停滞なら問題を小さくする・やり方を変える（CLAUDE.md §0 の W-G の順）旨を書く。``
- 受入基準:
  1. ``SKILL.md と README.ja.md に `fde run stall` と `idle_secs` がある。`fde run stall` と `repeated_failure` と `idle` が同じ段落にある。`` (SPEC-b10871346d2c-R4-A1)
  2. ``loop の skill に `fde run stall` があり、同じ段落に `小さく` がある。`` (SPEC-b10871346d2c-R4-A2)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t8_r4_docs` (失敗確認 EV-4 / 合格確認 EV-10)
