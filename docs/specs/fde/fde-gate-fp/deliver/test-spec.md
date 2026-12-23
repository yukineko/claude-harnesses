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

- 対象リポジトリ: `fde-gate-fp`
- 仕様 ID: `fde-gate-fp`
- 仕様 fingerprint (sha256 の全 64 桁): `734b50c9f69ed0a8de286c402affcd1ec7997b3144f41e9c40595887487c3796`
- 仕様の証跡 ID: SPEC-734b50c9f69e

## 3. 試験項目

### R1

- 要件文 (SPEC-734b50c9f69e-R1): ``読み取り専用コマンドの `--opt=glob` 形の語(例 `--include=*.py`)を、`=` を含む glob であることだけを理由に undetermined として Deny しない。書き込み形のコマンドの glob と、target / state dir へ届き得る glob は従来どおり Deny / undetermined とする。``
- 受入基準:
  1. `` `cargo test -q -p fde --test backlog_20261216_gate_readonly_grep_include_glob_fp -- --include-ignored` が exit 0 になる(`grep -rn "x" --include=*.py --include=*.json scripts crates/foo` が未批准 target 登録下で `allow`)。 `` (SPEC-734b50c9f69e-R1-A1)
  2. `` `readonly_grep_with_include_glob_outside_target_is_allowed` から `#[ignore` 属性が外れている。 `` (SPEC-734b50c9f69e-R1-A2)
  3. ``ignore 無しの `control_grep_without_include_glob_is_allowed` が通り続ける。`` (SPEC-734b50c9f69e-R1-A3)
  4. `書き込み形のコマンドの glob、および target / state dir へ届き得る glob は Deny / undetermined のままである(既存テストが通り続ける)。` (SPEC-734b50c9f69e-R1-A4)
  5. `` `cargo test -q -p fde --test backlog_20261216_gate_readonly_grep_include_glob_fp -- --include-ignored && ! grep -q '#\[ignore' crates/fde/tests/backlog_20261216_gate_readonly_grep_include_glob_fp.rs && test "$(grep -c 'fn guard_' crates/fde/tests/backlog_20261216_gate_readonly_grep_include_glob_fp.rs)" -ge 2` が exit 0 になる(--include-ignored は ignore が残っていても通るため、`#[ignore` が 0 件であることを同じ CMD の中で機械判定する。さらに `fn guard_` の件数が下限以上であることも同じ CMD で判定し、批准後に追加する回帰ガードが 0 件で空振りに通るのを防ぐ。これを証跡の CMD とする)。 `` (SPEC-734b50c9f69e-R1-A5)
  6. ``批准後・RED 記録前に、実装者とは別のテスト agent が同ファイルへ ignore 無しの回帰ガード `guard_*` を追加する: (a) 書き込み形(リダイレクト先や `rm --x=*` 等)で `=` を含む glob を持つ呼び出しが Deny / undetermined のまま、(b) `--include=<state dir 絶対パス>/*` のように state dir・未批准 target へ届き得る `--opt=glob` が Deny のまま。これらも上の CMD に含まれる。`` (SPEC-734b50c9f69e-R1-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -q -p fde --test backlog_20261216_gate_readonly_grep_include_glob_fp -- --include-ignored && ! grep -q '#\[ignore' crates/fde/tests/backlog_20261216_gate_readonly_grep_include_glob_fp.rs && test "$(grep -c 'fn guard_' crates/fde/tests/backlog_20261216_gate_readonly_grep_include_glob_fp.rs)" -ge 2` (失敗確認 EV-1 / 合格確認 EV-7)

### R2

- 要件文 (SPEC-734b50c9f69e-R2): ``heredoc 本文の行頭が `fde` + `$` 語でも、`fde` を実行していなければ Deny しない。対象は `<<-'EOF'`(タブ字下げ)、引用付き heredoc の開始行に `&& cmd` が続く形、引用なし `<<EOF`。実際に `fde $x` を実行する形は従来どおり Deny とする。``
- 受入基準:
  1. `` `cargo test -q -p fde --test backlog_20261216_gate_heredoc_body_fde_word_fp -- --include-ignored` が exit 0 になる。 `` (SPEC-734b50c9f69e-R2-A1)
  2. `` `dash_quoted_heredoc_body_fde_word_is_text` / `chained_opener_heredoc_body_fde_word_is_text` / `unquoted_heredoc_body_fde_word_is_text` から `#[ignore` 属性が外れている。 `` (SPEC-734b50c9f69e-R2-A2)
  3. ``ignore 無しの `control_plain_quoted_heredoc_with_fde_words_is_allowed` が通り続ける。`` (SPEC-734b50c9f69e-R2-A3)
  4. ``heredoc 外で `fde $x` を実行する形が Deny のままであることを、既存テストまたは追加テストで固定する(fail-closed 維持)。`` (SPEC-734b50c9f69e-R2-A4)
  5. `` `cargo test -q -p fde --test backlog_20261216_gate_heredoc_body_fde_word_fp -- --include-ignored && ! grep -q '#\[ignore' crates/fde/tests/backlog_20261216_gate_heredoc_body_fde_word_fp.rs && test "$(grep -c 'fn guard_' crates/fde/tests/backlog_20261216_gate_heredoc_body_fde_word_fp.rs)" -ge 1` が exit 0 になる(--include-ignored は ignore が残っていても通るため、`#[ignore` が 0 件であることを同じ CMD の中で機械判定する。さらに `fn guard_` の件数が下限以上であることも同じ CMD で判定し、批准後に追加する回帰ガードが 0 件で空振りに通るのを防ぐ。これを証跡の CMD とする)。 `` (SPEC-734b50c9f69e-R2-A5)
  6. ``批准後・RED 記録前に、別のテスト agent が同ファイルへ ignore 無しの回帰ガード `guard_*` を追加する: heredoc の外(開始行の前後・heredoc 終端の後)で `fde $x` を実行する形が Deny のまま。これも上の CMD に含まれる。`` (SPEC-734b50c9f69e-R2-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -q -p fde --test backlog_20261216_gate_heredoc_body_fde_word_fp -- --include-ignored && ! grep -q '#\[ignore' crates/fde/tests/backlog_20261216_gate_heredoc_body_fde_word_fp.rs && test "$(grep -c 'fn guard_' crates/fde/tests/backlog_20261216_gate_heredoc_body_fde_word_fp.rs)" -ge 1` (失敗確認 EV-2 / 合格確認 EV-8)

### R3

- 要件文 (SPEC-734b50c9f69e-R3): ``git のグローバルオプション(`-C <dir>` / `--no-pager`)がサブコマンドの前にあっても、読み取り専用サブコマンド(`grep`/`log`/`show` 等)の `$` を含む語を write-capable コマンドの引数として Deny しない。グローバルオプションを読み飛ばしてサブコマンドを特定する。読み飛ばせないオプション、サブコマンドが特定できない形、書き込み系サブコマンドは従来どおり write-capable とする。``
- 受入基準:
  1. `` `cargo test -q -p fde --test backlog_20261216_gate_git_global_opt_dollar_fp -- --include-ignored` が exit 0 になる(`git --no-pager grep -c "$id" HEAD -- f` を含む)。 `` (SPEC-734b50c9f69e-R3-A1)
  2. `` `git_C_grep_with_dollar_pattern_is_allowed` / `git_no_pager_grep_with_dollar_pattern_is_allowed` / `observed_for_loop_command_is_allowed` から `#[ignore` 属性が外れている。 `` (SPEC-734b50c9f69e-R3-A2)
  3. ``ignore 無しの `control_git_grep_dollar_without_global_opt_is_allowed` / `control_git_C_grep_without_dollar_is_allowed` が通り続ける。`` (SPEC-734b50c9f69e-R3-A3)
  4. `読み飛ばせないオプション・サブコマンド不明・書き込み系サブコマンドは write-capable 扱いのままである(既存テストが通り続ける)。` (SPEC-734b50c9f69e-R3-A4)
  5. `` `cargo test -q -p fde --test backlog_20261216_gate_git_global_opt_dollar_fp -- --include-ignored && ! grep -q '#\[ignore' crates/fde/tests/backlog_20261216_gate_git_global_opt_dollar_fp.rs && test "$(grep -c 'fn guard_' crates/fde/tests/backlog_20261216_gate_git_global_opt_dollar_fp.rs)" -ge 1` が exit 0 になる(--include-ignored は ignore が残っていても通るため、`#[ignore` が 0 件であることを同じ CMD の中で機械判定する。さらに `fn guard_` の件数が下限以上であることも同じ CMD で判定し、批准後に追加する回帰ガードが 0 件で空振りに通るのを防ぐ。これを証跡の CMD とする)。 `` (SPEC-734b50c9f69e-R3-A5)
  6. ``批准後・RED 記録前に、別のテスト agent が同ファイルへ ignore 無しの回帰ガード `guard_*` を追加する: `git -C <dir> commit $x` / `git --no-pager push $x` など書き込み形 subcommand に `$` 語が付く形が Deny のまま。同じコミットで `bashwords.rs` の `git_writes` docstring(「-C … restrictive side」)を実挙動に合わせて直す。`` (SPEC-734b50c9f69e-R3-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -q -p fde --test backlog_20261216_gate_git_global_opt_dollar_fp -- --include-ignored && ! grep -q '#\[ignore' crates/fde/tests/backlog_20261216_gate_git_global_opt_dollar_fp.rs && test "$(grep -c 'fn guard_' crates/fde/tests/backlog_20261216_gate_git_global_opt_dollar_fp.rs)" -ge 1` (失敗確認 EV-3 / 合格確認 EV-9)

### R4

- 要件文 (SPEC-734b50c9f69e-R4): ``state dir パス(`~/.fde`)を、書き込み先として使わずテキストとして含むだけの Bash コマンドは Deny しない。書き込み先(redirect 先、`rm` / `cp` / `tee` 等の書き込みコマンドの引数)に当たる語だけを Touch とする。``
- 受入基準:
  1. `` `cargo test -q -p fde --test backlog_20261216_gate_state_path_in_string_fp -- --include-ignored` が exit 0 になる(`echo 'see <state>/target.toml'`、`grep -c foo <state>/target.toml`、`backlog add --notes '... <state> ...'`、`git commit -m '... <state> ...'` が `allow`)。 `` (SPEC-734b50c9f69e-R4-A1)
  2. `` `commands_that_only_name_the_state_dir_as_text_are_allowed` から `#[ignore` 属性が外れている。 `` (SPEC-734b50c9f69e-R4-A2)
  3. ``ignore 無しの `control_writes_into_the_state_dir_stay_denied` が通り続ける(`> <state>/x`、`rm <state>/x`、`cp a <state>/y`、`>> <state>/target.toml`、`tee <state>/x` は Deny のまま)。`` (SPEC-734b50c9f69e-R4-A3)
  4. `` `cargo test -q -p fde --test backlog_20261216_gate_state_path_in_string_fp -- --include-ignored && ! grep -q '#\[ignore' crates/fde/tests/backlog_20261216_gate_state_path_in_string_fp.rs && test "$(grep -c 'fn guard_' crates/fde/tests/backlog_20261216_gate_state_path_in_string_fp.rs)" -ge 3` が exit 0 になる(--include-ignored は ignore が残っていても通るため、`#[ignore` が 0 件であることを同じ CMD の中で機械判定する。さらに `fn guard_` の件数が下限以上であることも同じ CMD で判定し、批准後に追加する回帰ガードが 0 件で空振りに通るのを防ぐ。これを証跡の CMD とする)。 `` (SPEC-734b50c9f69e-R4-A4)
  5. ``批准後・RED 記録前に、別のテスト agent が同ファイルへ ignore 無しの回帰ガード `guard_*` を追加する: 引用内でも `bash -c` / `sh -c` / `python3 -c` / `eval` / `xargs` / `mv` / `dd` / `sed -i` 等が state dir を書く形は Deny のまま(WRITERS 外の書き込み手段への網を失わない)。これも上の CMD に含まれる。`` (SPEC-734b50c9f69e-R4-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -q -p fde --test backlog_20261216_gate_state_path_in_string_fp -- --include-ignored && ! grep -q '#\[ignore' crates/fde/tests/backlog_20261216_gate_state_path_in_string_fp.rs && test "$(grep -c 'fn guard_' crates/fde/tests/backlog_20261216_gate_state_path_in_string_fp.rs)" -ge 3` (失敗確認 EV-4 / 合格確認 EV-10)

### R5

- 要件文 (SPEC-734b50c9f69e-R5): ``ラッパー(`timeout 60` など)の後ろが読み取り専用または未知のコマンドなら、その `$` 語を write-capable の引数として Deny しない。ラッパー自身のオプション/オペランドを読み飛ばして内側のコマンドを分類する。読み飛ばせないラッパーは従来どおり write-capable とする。``
- 受入基準:
  1. `` `cargo test -q -p fde --test backlog_20261216_gate_wrapper_dollar_fp -- --include-ignored` が exit 0 になる。 `` (SPEC-734b50c9f69e-R5-A1)
  2. `` `timeout_wrapped_readonly_with_dollar_is_allowed` と `observed_for_loop_with_timeout_claude_is_allowed` から `#[ignore` 属性が外れている。 `` (SPEC-734b50c9f69e-R5-A2)
  3. ``ignore 無しの `control_expanded_lines_without_dollar_are_allowed` / `control_unwrapped_claude_with_dollar_is_allowed` / `guard_timeout_wrapped_writer_with_dollar_is_denied` が通り続ける(`timeout 60 rm $x` / `timeout 60 tee $x` / `rm $x` は Deny のまま)。`` (SPEC-734b50c9f69e-R5-A3)
  4. `` `cargo test -q -p fde --test backlog_20261216_gate_wrapper_dollar_fp -- --include-ignored && ! grep -q '#\[ignore' crates/fde/tests/backlog_20261216_gate_wrapper_dollar_fp.rs && test "$(grep -c 'fn guard_' crates/fde/tests/backlog_20261216_gate_wrapper_dollar_fp.rs)" -ge 2` が exit 0 になる(--include-ignored は ignore が残っていても通るため、`#[ignore` が 0 件であることを同じ CMD の中で機械判定する。さらに `fn guard_` の件数が下限以上であることも同じ CMD で判定し、批准後に追加する回帰ガードが 0 件で空振りに通るのを防ぐ。これを証跡の CMD とする)。 `` (SPEC-734b50c9f69e-R5-A4)
  5. ``批准後・RED 記録前に、別のテスト agent が同ファイルへ ignore 無しの回帰ガード `guard_*` を追加する: 未知のラッパー(`wrapper-x rm $x` の形)と、内側が書き込み形のラッパー(`nice rm $x` 等)が Deny のまま。これも上の CMD に含まれる。`` (SPEC-734b50c9f69e-R5-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -q -p fde --test backlog_20261216_gate_wrapper_dollar_fp -- --include-ignored && ! grep -q '#\[ignore' crates/fde/tests/backlog_20261216_gate_wrapper_dollar_fp.rs && test "$(grep -c 'fn guard_' crates/fde/tests/backlog_20261216_gate_wrapper_dollar_fp.rs)" -ge 2` (失敗確認 EV-5 / 合格確認 EV-11)

### R6

- 要件文 (SPEC-734b50c9f69e-R6): ``同一コマンド内の `NAME=/abs/literal`(値に `$`・バッククォート・glob・brace・`~user` を含まない)を追跡し、`$NAME/...` を解決して通常の path 判定に流す。非リテラル代入、未知変数、値が state dir 内を指す代入は従来どおり Deny とする。``
- 受入基準:
  1. `` `cargo test -q -p fde --test backlog_20261216_gate_literal_assign_redirect_fp -- --include-ignored` が exit 0 になる。 `` (SPEC-734b50c9f69e-R6-A1)
  2. `` `literal_assign_then_redirect_is_allowed_without_target` と `literal_assign_then_redirect_is_allowed_with_unratified_target` から `#[ignore` 属性が外れている(`L=/tmp/x; echo hi > $L/f` が未批准 target なし・ありの両方で `allow`)。 `` (SPEC-734b50c9f69e-R6-A2)
  3. ``ignore 無しの `control_read_with_assigned_var_is_allowed` / `control_literal_path_redirect_is_allowed` / `control_non_literal_assign_redirect_stays_denied` / `control_assign_pointing_into_state_dir_stays_denied` が通り続ける(`L=$(mktemp -d)`、`L=$X`、`L=<home>/.fde` を使う形は Deny のまま)。`` (SPEC-734b50c9f69e-R6-A3)
  4. `` `cargo test -q -p fde --test backlog_20261216_gate_literal_assign_redirect_fp -- --include-ignored && ! grep -q '#\[ignore' crates/fde/tests/backlog_20261216_gate_literal_assign_redirect_fp.rs && test "$(grep -c 'fn guard_' crates/fde/tests/backlog_20261216_gate_literal_assign_redirect_fp.rs)" -ge 3` が exit 0 になる(--include-ignored は ignore が残っていても通るため、`#[ignore` が 0 件であることを同じ CMD の中で機械判定する。さらに `fn guard_` の件数が下限以上であることも同じ CMD で判定し、批准後に追加する回帰ガードが 0 件で空振りに通るのを防ぐ。これを証跡の CMD とする)。 `` (SPEC-734b50c9f69e-R6-A4)
  5. ``批准後・RED 記録前に、別のテスト agent が同ファイルへ ignore 無しの回帰ガード `guard_*` を追加する: 未批准 target を指す代入 `L=<target>; echo hi > $L/f`、同一コマンド内の再代入(`L=/tmp/x; L=$X; echo hi > $L/f`)、接頭代入(`L=/tmp/x echo hi > $L/f`)が Deny のまま。これも上の CMD に含まれる。`` (SPEC-734b50c9f69e-R6-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -q -p fde --test backlog_20261216_gate_literal_assign_redirect_fp -- --include-ignored && ! grep -q '#\[ignore' crates/fde/tests/backlog_20261216_gate_literal_assign_redirect_fp.rs && test "$(grep -c 'fn guard_' crates/fde/tests/backlog_20261216_gate_literal_assign_redirect_fp.rs)" -ge 3` (失敗確認 EV-6 / 合格確認 EV-12)
