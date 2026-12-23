# fde DoD-C1 再走で見つかった欠陥 4 件の修正

target: /home/hiroyuki_nakayama/src/.harness-worktrees/fde-dodc1-fix2（harness の worktree、crate `fde`）。
出所: /home/hiroyuki_nakayama/.local/share/fde-specs/dodc1/run2/run-log.md。
backlog: S8=86d4c3ac / S9=7ec9ad4a / baseline=aa7d4240 / 起動確認=977d3580。
各欠陥には ignore 付き RED 再現テスト `crates/fde/tests/backlog_20261216_*.rs` が既にある。

## 課題の種類

課題の種類の仮定の statement は厳密に `type: harness` とする。

## R1 (S8) 未批准 target を名指す読み取り専用 Bash を gate が許可する
## R2 (S9) guard 要件の例外宣言 overridden_by / override_note
## R3 baseline が TAP も読む
## R4 smoke 満たしの report 行 `起動確認: 満たした (R<id> の GREEN)`
