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
- 仕様 ID: `fde-stopgate-bg`
- 仕様 fingerprint (sha256 の全 64 桁): `666e1122e8742789aebd84158607527af06f45d90201f9ad1da92cc5f8581fd5`
- 仕様の証跡 ID: SPEC-666e1122e874

## 3. 試験項目

### R1

- 要件文 (SPEC-666e1122e874-R1): `Stop payload の background_tasks が 1 件以上の配列のとき、session が所有する branch に main へ未 merge の commit があっても、P-branch は stop を block せず systemMessage の通知にする。`
- 受入基準:
  1. ``所有 branch の HEAD が refs/heads/main の祖先でなく、P-report / P-driver / P-condukt の block が無く、background_tasks が 1 件の配列のとき、`fde stop-gate` は exit 0 で、stdout の JSON は systemMessage を持ち decision キーを持たない`` (SPEC-666e1122e874-R1-A1)
  2. `同じ条件で background_tasks が 2 件以上でも、また stop_hook_active が true でも false でも、同じく decision キーなしになる` (SPEC-666e1122e874-R1-A2)
  3. ``その systemMessage は所有 branch 名を含み、まだ main への merge が要ること（文字列 `merge` を含む。通知は完了ではない）を書いている`` (SPEC-666e1122e874-R1-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test stopgate_bg_r1_20261222` (失敗確認 EV-1 / 合格確認 EV-6)

### R2

- 要件文 (SPEC-666e1122e874-R2): `background_tasks が 1 件以上の配列でない場合の P-branch の block と、判定不能・user stop の扱いは変えない。`
- 受入基準:
  1. ``所有 branch が未 merge で、background_tasks が空配列・キーなし・文字列・数値・null・object のそれぞれのとき、`fde stop-gate` の出力は decision が block で、reason に branch 名を含む`` (SPEC-666e1122e874-R2-A1)
  2. `session の driver record が parse できないとき、background_tasks が 1 件以上でも stop_hook_active=false なら decision が block になる` (SPEC-666e1122e874-R2-A2)
  3. `同じ状態で stop_hook_active=true なら decision なしで、判定不能を述べる systemMessage が出る（background_tasks の有無で変わらない）` (SPEC-666e1122e874-R2-A3)
  4. `branch を読めない（detached HEAD）または refs/heads/main を解決できないときも、background_tasks が 1 件以上で stop_hook_active=false なら block になる` (SPEC-666e1122e874-R2-A4)
  5. `transcript が明示的な停止指示のとき、P-branch は background_tasks の有無にかかわらず何も出力に足さない（現行の AllowSilent のまま）` (SPEC-666e1122e874-R2-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):

### R3

- 要件文 (SPEC-666e1122e874-R3): `P-driver の block は background 中でも block のままにし、P-report と P-branch がともに advisory の場合は 1 つの systemMessage にまとめる。`
- 受入基準:
  1. `P-driver が block する状態で background_tasks が 1 件以上のとき、P-branch が未 merge を観測していても、出力の decision は block になる` (SPEC-666e1122e874-R3-A1)
  2. `owner の target が未完了で所有 branch も未 merge、background_tasks が 1 件以上で他に block が無いとき、stdout は JSON 値 1 つだけで、decision キーを持たない` (SPEC-666e1122e874-R3-A2)
  3. ``その単一の systemMessage は、未完了 target の root と「未完了」または "not done"、および所有 branch 名と `merge` の両方の文面を含む`` (SPEC-666e1122e874-R3-A3)
  4. `未完了 target があり background_tasks が 1 件以上で P-driver または P-condukt が block する stop の出力は decision が block で、その reason に "advisory only" と "this stop is allowed" のどちらも含まない（block なのに許可と書く食い違いを出さない）` (SPEC-666e1122e874-R3-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test stopgate_bg_r3_20261222` (失敗確認 EV-3 / 合格確認 EV-7)

### R4

- 要件文 (SPEC-666e1122e874-R4): `stop-advisory.jsonl への追記は、その stop の最終出力が block でなく advisory として許されたときだけ行い、追記できなければ block する。`
- 受入基準:
  1. `未完了 target があり background_tasks が 1 件以上でも、P-driver が block する stop では、stop-advisory.jsonl の行数が実行前後で変わらない` (SPEC-666e1122e874-R4-A1)
  2. `未完了 target があり background_tasks が 1 件以上でも、P-branch の判定不能（driver record が parse できない、stop_hook_active=false）で block する stop では、行数が変わらない` (SPEC-666e1122e874-R4-A2)
  3. `未完了 target があり background_tasks が 1 件以上で、P-condukt が block する stop（waiver されない場合）では、行数が変わらない` (SPEC-666e1122e874-R4-A3)
  4. `未完了 target があり所有 branch が未 merge で background_tasks が 1 件以上、最終出力が block でないとき、未完了 target ごとに 1 行追記される` (SPEC-666e1122e874-R4-A4)
  5. `同じ条件で stop-advisory.jsonl に追記できない（例: 同名のディレクトリがある）とき、出力の decision は block になる` (SPEC-666e1122e874-R4-A5)
  6. ``未完了 target が無く、所有 branch が未 merge で background_tasks が 1 件以上、最終出力が block でない stop では、その所有 worktree のパスを root とする行が 1 行追記され、その worktree を target とする `fde report` の "advisory stops while background tasks ran" の件数に数えられる（P-branch だけの advisory も無音にしない）`` (SPEC-666e1122e874-R4-A6)
  7. `P-branch だけが advisory になる stop で stop-advisory.jsonl に追記できないとき、出力の decision は block になる` (SPEC-666e1122e874-R4-A7)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test stopgate_bg_r4_20261222` (失敗確認 EV-4 / 合格確認 EV-8)

### R5

- 要件文 (SPEC-666e1122e874-R5): `実挙動の変更と同じ commit で文書と裁定記録を合わせ、fde の version を 3 ファイル lockstep で上げる。`
- 受入基準:
  1. `crates/fde/README.ja.md の stop-gate の advisory 行と所有ブランチ行が、P-branch も background_tasks 1 件以上では advisory になること、P-driver の block が優先のままであること、判定不能は初回 block であることを述べる` (SPEC-666e1122e874-R5-A1)
  2. `crates/fde/skills/fde/references/a-understand.md の「stop-gate の advisory」と「ゴールまで止まらない仕組み」の節が同じ内容を述べる` (SPEC-666e1122e874-R5-A2)
  3. `crates/fde/skills/loop/SKILL.md の「止まる理由ではない」と「出口ではない補足」の段落が、background 中の未 merge branch は block でなく advisory であることと矛盾しない` (SPEC-666e1122e874-R5-A3)
  4. `docs/rulings.md の ruling-20261216-no-autodrive にある元の文「P-branch block (own unmerged committed branch) is unchanged」は残り、background 作業中に限り改めた旨と 2026-12-22 の裁定が追記されている` (SPEC-666e1122e874-R5-A4)
  5. `crates/fde/src/p_branch.rs と crates/fde/src/stop_gate.rs の module doc が、新しい advisory の挙動と追記の条件に一致する` (SPEC-666e1122e874-R5-A5)
  6. `crates/fde/Cargo.toml、crates/fde/.claude-plugin/plugin.json、.claude-plugin/marketplace.json の fde の version が同じ値で、0.1.337 より大きい` (SPEC-666e1122e874-R5-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test stopgate_bg_r5_docs_20261222` (失敗確認 EV-5 / 合格確認 EV-9)
