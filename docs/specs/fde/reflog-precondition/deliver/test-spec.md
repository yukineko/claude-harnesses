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
- 仕様 ID: `reflog-precondition`
- 仕様 fingerprint (sha256 の全 64 桁): `d5a36fbb1f87246f0439ae8b2360955d526ef6b2182bbd7010edcfc14270b669`
- 仕様の証跡 ID: SPEC-d5a36fbb1f87

## 3. 試験項目

### R1

- 要件文 (SPEC-d5a36fbb1f87-R1): ``test_non_amend_commit_one_reflog_step_from_the_certified_head_is_recorded の precondition を、`git rev-parse HEAD@{1}` ではなく、HEAD の reflog のエントリ列を直接読んで確かめる形に直す: commit 前に `git rev-parse HEAD` が C0 かつ `git log -g -1 --format=%H HEAD` が C1（他 worktree からの ref 更新が reflog に載らない状況）、commit 後に `git log -g --format=%H HEAD` の 2 行目が C1。テストの主張（post-commit が親 C0 のコミットを ledger に 1 件記録し、その sha が当該コミット）は弱めない。`HEAD@{1}` が C0 を返す観測（`git reflog show HEAD` と `git rev-parse HEAD@{0} HEAD@{1} HEAD@{2}` の出力）を修正 commit のメッセージに逐語で残す。``
- 受入基準:
  1. `` `python3 -m pytest -q scripts/test_gate_bypass.py -k test_non_amend_commit_one_reflog_step_from_the_certified_head_is_recorded` が通る `` (SPEC-d5a36fbb1f87-R1-A1)
  2. `` `python3 -m pytest -q scripts/test_gate_bypass.py` の全件が通る `` (SPEC-d5a36fbb1f87-R1-A2)
  3. ``修正 commit の `git show -U0 HEAD -- scripts/test_gate_bypass.py | grep '^-' | grep -E 'assertLedgerHas|assertNotIn|ledger'` が何も出さない（主張の assert を削除・変更していない）`` (SPEC-d5a36fbb1f87-R1-A3)
  4. ``commit 前の観測で `git log -g -1 --format=%H HEAD` が C1 でなかった場合は、precondition を合わせに行かず、止まって観測を報告する`` (SPEC-d5a36fbb1f87-R1-A4)
  5. ``テストのコメントに、docstring が名指す `HEAD@{1}` ではなく reflog のエントリ列を観測している理由（git 2.43 の `HEAD@{1}` は C0 を返す）を 1 行残す`` (SPEC-d5a36fbb1f87-R1-A5)
  6. ``test-weakening ゲートが commit を止めた場合は、block 理由を逐語で報告に残したうえで、ゲートを変えず skip もせず、commit メッセージの `test-weakening-justified: scripts/test_gate_bypass.py:<kind> - <reason>` の 1 行で個別に acknowledge する（止められなければ不要）`` (SPEC-d5a36fbb1f87-R1-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `python3 -m pytest -q scripts/test_gate_bypass.py -k test_non_amend_commit_one_reflog_step_from_the_certified_head_is_recorded` (失敗確認 EV-1 / 合格確認 EV-2)

### R2

- 要件文 (SPEC-d5a36fbb1f87-R2): ``post-commit / gate-bypass の実装は変えない（変更はテストファイルだけ。scripts/ と .githooks/ は plugin ではないので version bump は要らない）。直したテストがこの test 固有の主張を見ていることを変異で確かめる: (m1) .githooks/post-commit の親照合（`[ "$p" = "$certified_head" ] && exit 0` の判定）を、親に関係なく exit 0 する形に一時的に変える、(m2) 親照合を、reflog の 1 つ前のエントリ（`git log -g --format=%H HEAD` の 2 行目）と certified_head の比較に一時的に置き換える（reflog の 1 つ前だけで判定するゲート。git 2.43 の `HEAD@{1}` は C0 を返すので、HEAD@{1} 版の変異はこの環境では主張を突けない）。どちらでもテストが落ち、戻すと通る。``
- 受入基準:
  1. `修正 commit の diff が scripts/test_gate_bypass.py だけである` (SPEC-d5a36fbb1f87-R2-A1)
  2. `m1・m2 それぞれの変異でテストが落ちた結果行と、戻して通った結果行が修正 commit のメッセージに逐語で残る（m2 でテストが落ちない場合は、その事実を残して止まり報告する）` (SPEC-d5a36fbb1f87-R2-A2)
  3. ``修正前に `grep -n 'reflog\|HEAD@' .githooks/* scripts/gate-bypass.py` の出力を commit メッセージに残す（ゲートが reflog を使っていないことの観測）。grep がゲートの判定で reflog / HEAD@ を使う箇所を拾った場合は、テストを直さず止まって報告する（fail-open を隠す恐れ）`` (SPEC-d5a36fbb1f87-R2-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
