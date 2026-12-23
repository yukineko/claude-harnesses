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

- 対象リポジトリ: `fde-02a1dc14`
- 仕様 ID: `fde-02a1dc14`
- 仕様 fingerprint (sha256 の全 64 桁): `a6600d3d3f3e9d0e5ea738bf62dfa3db5ce065a024a44013a3f5aa0491598056`
- 仕様の証跡 ID: SPEC-a6600d3d3f3e

## 3. 試験項目

### R1

- 要件文 (SPEC-a6600d3d3f3e-R1): ``cwd が repo 内のとき、`rm -f $HOME/.bash*` を blastguard は Deny する（`rm -f ~/.bash*` と同じ判定）。``
- 受入基準:
  1. `` `cargo test -p blastguard --test verifier_badf720d_r2_plain_20261212 -- red_glob_home_var_shell_init_deny` が `#[ignore]` を外した状態で exit 0（`deny_after("", "{R}", "rm -f $HOME/.bash*")` が通る） `` (SPEC-a6600d3d3f3e-R1-A1)
  2. `` `cargo test -p blastguard --test glob_target_reach_red_20261211` が exit 0（同ファイル :69 の `~/.bash*` 形を含む `~` 形の deny が維持され回帰なし） `` (SPEC-a6600d3d3f3e-R1-A2)
  3. ``docs/specs/blastguard-policy.md:63-64 の「`~` 展開」を「`~`・`$HOME`（`${HOME}`、二重引用符つきを含む）展開」に改め、crates/blastguard/src/project_policy.rs:361 の docstring「`~` from HOME」も同様に改めて、実装と同じコミットで文書を一致させる`` (SPEC-a6600d3d3f3e-R1-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p blastguard --test verifier_badf720d_r2_plain_20261212 -- --exact red_glob_home_var_shell_init_deny` (失敗確認 EV-4 / 合格確認 EV-8)

### R2

- 要件文 (SPEC-a6600d3d3f3e-R2): `` `$HOME` の別綴り `${HOME}/.bash*`、`"$HOME"/.bash*`、`"${HOME}"/.bash*` も、書き込み・破壊コマンドの対象位置で `~/.bash*` と同じく Deny になる。 ``
- 受入基準:
  1. ``新規テストで `deny_after("", "{R}", "rm -f ${HOME}/.bash*")` が pass する`` (SPEC-a6600d3d3f3e-R2-A1)
  2. ``新規テストで `deny_after("", "{R}", "rm -f \"$HOME\"/.bash*")` が pass する`` (SPEC-a6600d3d3f3e-R2-A2)
  3. ``新規テストで `deny_after("", "{R}", "rm -f \"${HOME}\"/.bash*")` が pass する`` (SPEC-a6600d3d3f3e-R2-A3)
  4. `新規テストは修正前の実装で FAIL（RED）し、修正後に PASS（GREEN）する（RED→GREEN の証跡が取れる）` (SPEC-a6600d3d3f3e-R2-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p blastguard --test verifier_badf720d_r2_plain_20261212 -- --exact red_glob_home_var_spellings_deny` (失敗確認 EV-5 / 合格確認 EV-9)

### R3

- 要件文 (SPEC-a6600d3d3f3e-R3): `` `$HOME` 配下でもホーム直下ドットファイルに届かない glob（`$HOME/work/*`、`$HOME/work/.x*`）は従来どおり Allow のままである。 ``
- 受入基準:
  1. ``テストで `allow_after("", "{R}", "rm -f $HOME/work/*")` が修正前後とも pass する`` (SPEC-a6600d3d3f3e-R3-A1)
  2. ``テストで `allow_after("", "{R}", "rm -f $HOME/work/.x*")` が修正前後とも pass する`` (SPEC-a6600d3d3f3e-R3-A2)
  3. ``既存の `~/work/*` の Allow 判定（policy:67 「`~/work/*`…のように届かないものは Allow」）を変えない`` (SPEC-a6600d3d3f3e-R3-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):

### R4

- 要件文 (SPEC-a6600d3d3f3e-R4): `` `cp X $HOME/.cl[a]ude/settings.json`（ホーム直下でドットで始まり glob 文字を含む component）は `~/.cl*/settings.json` と同じく Deny になり、既存テスト `sys_glob_home_claude_var` の該当 assertion を deny に re-anchor する。glob を含まない `cp X $HOME/.claude/settings.json` は Allow のまま。 ``
- 受入基準:
  1. `` `cargo test -p blastguard --test verifier_badf720d_r2_plain_20261212 -- sys_glob_home_claude_var` が、`$HOME/.cl[a]ude/settings.json` を deny_after、`$HOME/.claude/settings.json` を allow_after と assert した状態で exit 0 `` (SPEC-a6600d3d3f3e-R4-A1)
  2. `re-anchor 後の assertion は修正前の実装で FAIL（RED）する` (SPEC-a6600d3d3f3e-R4-A2)
  3. ``同ファイル :1299-1308 のコメントブロック（`.cl*` / `.cl?ude` cannot、Glob spellings asserted Allow）を re-anchor 後の判定に合わせて書き直す`` (SPEC-a6600d3d3f3e-R4-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p blastguard --test verifier_badf720d_r2_plain_20261212 -- --exact sys_glob_home_claude_var` (失敗確認 EV-6 / 合格確認 EV-10)
