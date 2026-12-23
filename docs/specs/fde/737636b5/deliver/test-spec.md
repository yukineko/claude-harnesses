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

- 対象リポジトリ: `fde-737636b5`
- 仕様 ID: `fde-737636b5`
- 仕様 fingerprint (sha256 の全 64 桁): `6d632bbabfb4f0079d4e63fd7b543b72bfb2c4af9e61657093e72c5ce702b3e5`
- 仕様の証跡 ID: SPEC-6d632bbabfb4

## 3. 試験項目

### R1

- 要件文 (SPEC-6d632bbabfb4-R1): `同じ行で値の決まらない alias を git config に設定し、その alias を実行する行は、mission 層で Allow に解決されず Deny になる。`
- 受入基準:
  1. ``修正のコミットは blastguard の version を `crates/blastguard/Cargo.toml` の `[package].version`・`crates/blastguard/.claude-plugin/plugin.json` の `version`・`.claude-plugin/marketplace.json` の blastguard エントリの `version` の 3 か所で同時に patch bump する（CLAUDE.md の lockstep 禁忌ルール。`scripts/check-plugin-versions.py` が exit 0）。`` (SPEC-6d632bbabfb4-R1-A1)
  2. ``修正と同じコミットで `crates/blastguard/src/mission.rs` 冒頭の doc（:6-12「every `Ask` ... any analysis limit -- becomes `Allow`」）を、判定不能な git alias の Ask（`analysis-limit-git-config-alias` / `git-alias-unsettled-ask`）は Deny に残る実挙動と一致するように直す（CLAUDE.md §4）。`` (SPEC-6d632bbabfb4-R1-A2)
  3. `` `crates/blastguard/tests/verifier_badf720d_r2_plain_20261212.rs` の `n_same_line_alias_var_value` から `#[ignore]` を外し、`cargo test -p blastguard --test verifier_badf720d_r2_plain_20261212 -- --exact n_same_line_alias_var_value` が exit 0 になる（修正前 HEAD では同コマンドが exit 101 で `UNDETERMINED READ AS ALLOW` を出す）。 `` (SPEC-6d632bbabfb4-R1-A3)
  4. `` `mission::apply` は rule id `analysis-limit-git-config-alias` の Ask を `Decision::Deny` に解決し、`Decision::Ask` も `Decision::Allow` も返さない。 `` (SPEC-6d632bbabfb4-R1-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p blastguard --test verifier_badf720d_r2_plain_20261212 -- --exact n_same_line_alias_var_value` (失敗確認 EV-1 / 合格確認 EV-4)

### R2

- 要件文 (SPEC-6d632bbabfb4-R2): ``alias を読むべき git config が読めない（`~/.gitconfig` が chmod 000）とき、git builtin でない verb を実行する行は Allow に解決されず Deny になる。``
- 受入基準:
  1. `` `crates/blastguard/tests/verifier_badf720d_r1_plain_20261212.rs` の `n_unreadable_gitconfig` から `#[ignore]` を外し、`cargo test -p blastguard --test verifier_badf720d_r1_plain_20261212 -- --exact n_unreadable_gitconfig` が exit 0 になる（修正前 HEAD では exit 101）。 `` (SPEC-6d632bbabfb4-R2-A1)
  2. `` `mission::apply` は rule id `git-alias-unsettled-ask` の Ask を `Decision::Deny` に解決する。 `` (SPEC-6d632bbabfb4-R2-A2)
  3. `` `chmod 000` が効かない環境（root 実行など）でこのテストが期待どおりに動かない場合は、環境依存の失敗として理由を付けて切り分け、pass には数えない（未観測。本 run は非 root の WSL で実行する）。 `` (SPEC-6d632bbabfb4-R2-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p blastguard --test verifier_badf720d_r1_plain_20261212 -- --exact n_unreadable_gitconfig` (失敗確認 EV-2 / 合格確認 EV-5)

### R3

- 要件文 (SPEC-6d632bbabfb4-R3): ``判定できる行は Allow のまま保たれる。具体的には、同じ行で git config を変えても verb が git builtin なら Allow、`~/.gitconfig` が読めなくても verb が git builtin なら Allow。``
- 受入基準:
  1. ``別 agent が書く新しいテストで、`git config --global alias.hh "$V" && git status` のように、同じ行で git config を変えた後の verb が git builtin（`status`）の行が `Decision::Allow` になる。このテストは修正前 HEAD で exit 0（PASS）であり、修正後も PASS を保つ。`` (SPEC-6d632bbabfb4-R3-A1)
  2. ``同テスト内で、`~/.gitconfig` を chmod 000 にしても、`git -C {C} status` が `Decision::Allow` になる。このテストは修正前 HEAD で exit 0（PASS）であり、修正後も PASS を保つ。`` (SPEC-6d632bbabfb4-R3-A2)
  3. `` `cargo test -p blastguard` の既存テストのうち、修正で落ちるものがあれば、それぞれ報告に載せる。報告では、判定可能なのに Ask を出している誤検知か、期待の側が fail-open かを区別する。 `` (SPEC-6d632bbabfb4-R3-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
