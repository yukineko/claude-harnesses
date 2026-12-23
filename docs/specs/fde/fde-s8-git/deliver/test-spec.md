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

- 対象リポジトリ: `fde-s8-git`
- 仕様 ID: `fde-s8-git`
- 仕様 fingerprint (sha256 の全 64 桁): `4bc5ea46d08ed2c383fb8df4a4162f72c90b3ad1af17b8c44b166d3903b7ed37`
- 仕様の証跡 ID: SPEC-4bc5ea46d08e

## 3. 試験項目

### R1

- 要件文 (SPEC-4bc5ea46d08e-R1): ``gate は、未批准の登録済み target を名指す(または cwd が target 内の)Bash の `git` を、`read_only_for_unratified` が許可リストの形だけで true にする。`git -C <target>` の `status` `diff` `show` `blame` `grep` と、diff 機構を起動する `log` のオプション(`-p` `--patch` `--stat` `--numstat` `--shortstat` `--name-only` `--name-status` `-S` `-G` `--follow`)は拒否する(exit 2)。許可リストにない・判定できない・未知のサブコマンドとオプションは拒否する。``
- 受入基準:
  1. ``未批准の登録済み target に対し `git -C <target> status`、`status --porcelain`、`diff`、`diff --cached`、`show`、`show HEAD`、`blame README.md`、`grep foo`、`log -p`、`log --patch`、`log --stat`、`log --numstat`、`log --shortstat`、`log --name-only`、`log --name-status`、`log --follow README.md` を gate に通すと、いずれも許可されず exit 2 になる。crates/fde/tests/backlog_20261216_s8_git_exec_surface.rs の ignore を外し(ignore 属性と backlog が書いた RED 参照を除去)、そのテストが GREEN になる。`` (SPEC-4bc5ea46d08e-R1-A1)
  2. ``同じ未批准 target に対し `log --oneline`(`--no-show-signature` なし)、`log -n 3`、`log -S foo`、`log -G foo`、`log --textconv`、`log --ext-diff`、`log --no-such-option`、`ls-files`、`ls-files --cached`、`ls-tree HEAD`、`show-ref`、`tag --list`、`git -c core.fsmonitor=x -C <target> log`、`git -C <target> log --format=%H`(許可リストにない)も許可されず exit 2 になる。判定できない語(`$VAR`、グロブ、閉じていない引用符)を含む git も exit 2。`` (SPEC-4bc5ea46d08e-R1-A2)
  3. ``許可リスト(サブコマンド別・exact spelling のみ。値付き・省略形・未知のオプションは不可): `log` は `--no-show-signature` が必須(検証者が実 git で、log.showSignature=true と署名済みコミットと gpg.format=ssh のとき log が gpg.ssh.program を実行することを観測した。`--no-show-signature` を付けるとマーカー 0 行)で、そのうえで `--oneline` `--graph` `--decorate` `--no-decorate` `--abbrev-commit` `--no-color` `--no-merges` `--merges` `--first-parent` `--reverse` `-n`(値は数字語)`--`。`rev-parse`・`merge-base` は `--` だけ(`ls-files` は検証者が実 git で core.fsmonitor の起動を観測したため許可しない)。`rev-list` は `--no-merges` `--merges` `--first-parent` `--reverse` `-n` `--`。`cat-file` は `-p` `-t` `-s` だけ。`branch` を含むそれ以外のサブコマンドは未批准 target では拒否。この許可リストを bashwords.rs の定数に 1 か所で定義し、doc comment に書く。`` (SPEC-4bc5ea46d08e-R1-A3)
  4. ``bashwords.rs の `read_only_for_unratified` の doc comment と `GIT_READ_OPTIONS` の説明が新しい許可リストと一致している(古い『GIT_READ_OPTIONS はサブコマンド共通』を残さない)。SKILL.md に、未批准 target では読み取り専用の Bash(cat / grep / ls / head 等と上の許可リストの git)だけ通ること、`git status` `diff` `show` `blame` `grep` と diff 系オプションは外部コマンド実行・index 更新の恐れがあるため拒否されること、を日本語で書く(既存の『git コマンドも含めて拒否』の記述と矛盾させない)。`` (SPEC-4bc5ea46d08e-R1-A4)
  5. ``全許可形(`log --no-show-signature --oneline`、`log --no-show-signature -n 3 --oneline`、`rev-parse HEAD`、`rev-list --no-merges HEAD`、`merge-base HEAD HEAD`、`cat-file -p HEAD`)は、観測として、`.git/config` に `core.fsmonitor`(マーカーファイルを作るスクリプト)・`diff.external`・`log.showSignature` + `gpg.program`・`core.pager`・textconv ドライバを仕込んだプローブ repo(index に追跡ファイルが 1 つ以上あり、署名済みコミット〈gpg.format=ssh と ssh-keygen で作れる。log.showSignature=true と gpg.ssh.allowedSignersFile と gpg.ssh.program を設定〉を含む)で実 git を走らせてもマーカーが作られず、`.git/index` のバイト列が変わらないことをテストが実 git で確認する(git のバージョンを出力に残す。git が使えない環境ではテストを skip せず失敗にする)。マーカーが作られる形は許可リストから外す。`` (SPEC-4bc5ea46d08e-R1-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test backlog_20261216_s8_git_exec_surface --test s8_git_probe_no_external_exec` (失敗確認 EV-1 / 合格確認 EV-2)

### R2

- 要件文 (SPEC-4bc5ea46d08e-R2): ``既存の許可ケースと既存 gate テストは通ったまま。既存 S8 テスト(crates/fde/tests/backlog_20261216_s8_unratified_readonly_read.rs)の許可ケース(cat / grep / ls / head / `git log --no-show-signature --oneline` の形)と gate_scope_n10 を含む既存 gate テストが通る。既存の `read_only_command`(批准後・他経路の判定)の挙動は変わらない。``
- 受入基準:
  1. `` `cargo test -p fde --test backlog_20261216_s8_unratified_readonly_read` が全件 ok。ただし同テストが許可として固定していた `git log --oneline`(`readonly_commands_naming_unratified_target_are_allowed` ほか)は `--no-show-signature` を付けた形に直し、`git_readonly_long_options_on_allowlist_are_allowed` が許可として固定していた `log --stat` と `log --name-only` は、R1 の許可リストから外れるため拒否側へ移す(テスト弱体化ではなく、穴 A の修正で仕様が変わった箇所。移した理由をコミットメッセージの test-weakening-justified トレーラーに書く)。それ以外の許可ケースは変えずに通る。 `` (SPEC-4bc5ea46d08e-R2-A1)
  2. `` `cargo test -p fde --test gate_scope_n10` と、`cargo test -p fde --lib`(bashwords のユニットテスト)が全件 ok。`read_only_command` と `git_writes` の既存テストの期待値は変わらない。 `` (SPEC-4bc5ea46d08e-R2-A2)
  3. `` `cargo clippy -p fde --all-targets` に新規の警告が増えず、`cargo fmt -p fde -- --check` が差分なし。 `` (SPEC-4bc5ea46d08e-R2-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
