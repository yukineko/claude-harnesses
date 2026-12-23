# fde S8 の穴 A: 未批准 target 向け git の許可を、外部実行・index 更新を起こさない形だけに絞る

target: /home/hiroyuki_nakayama/src/.harness-worktrees/fde-s8-git（harness の worktree、crate `fde`）。
出所: backlog 0fb41225（2026-12-16 独立レビュー CONFIRMED）。ignore 付き RED 再現テスト
`crates/fde/tests/backlog_20261216_s8_git_exec_surface.rs` が既にある。
対象コード: crates/fde/src/bashwords.rs の `read_only_for_unratified`・`GIT_READ_OPTIONS`、gate.rs の呼び出し。

## 課題の種類

課題の種類の仮定の statement は厳密に `type: harness` とする。

## R1 未批准 target 向けの git は、外部コマンド・index 更新・diff 機構を起動しない形だけを許可する

`git -C <target> status|diff|show|blame|grep`、および diff を出す `log` のオプション
(`-p` `--patch` `--stat` `--numstat` `--shortstat` `--name-only` `--name-status` `-S` `-G` `--follow` 等)は、
未批准 target では gate が拒否する(exit 2)。許可するのは許可リストの形だけ。判定できない・未知は拒否。
SKILL.md の該当説明(未批准 target の Bash の扱い)も同じコミットで直す。

## R2（kind = "guard"）既存の許可ケースと既存の gate テストは通ったまま

既存 S8 テスト(crates/fde/tests/backlog_20261216_s8_unratified_readonly_read.rs)の許可ケース(cat / grep / ls / head /
`git log` の単純形)と gate_scope_n10 などの既存 gate テストが通ったままである。既存の `read_only_command`
(批准後や他経路)は変えない。
