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

- 対象リポジトリ: `fde-bg-b0828560`
- 仕様 ID: `bg-b0828560`
- 仕様 fingerprint (sha256 の全 64 桁): `01dbf57dc4fb8168578664270579e684370cdd97f8648de72836974be9768cbb`
- 仕様の証跡 ID: SPEC-01dbf57dc4fb

## 3. 試験項目

### R1

- 要件文 (SPEC-01dbf57dc4fb-R1): ``python の program text の literal scan（crates/blastguard/src/detect/interpreter/literal_scan.rs の system_path_in / judge_program）は、次の条件がすべて成り立つと判定できたときに限り、字面がちょうど `${CLAUDE_PLUGIN_ROOT}`（許可リストに載った既知の plugin 変数の、演算子・入れ子なしの形）である直後に続く `/...` を、絶対パスのトークン先頭として扱わない: (1) 言語が python である、(2) program がシェルに展開されない文脈で渡されている（引用符付き heredoc `<<'EOF'` / `<<"EOF"` の本体、または語全体が 1 つのシングルクォート区間だけでできている `-c` 引数。他の引用区間や `$'...'` と連結した語は該当しない）で、かつ python の呼び出しが Bash 行の最上位にあり、別のシェルの文字列（`bash -c "..."`・`sh -c`・`ssh`・`eval` 等）やシェルに流す入力（`| bash`・`source <(...)`）や引用符なし heredoc の中にない、(3) program がシェル起動・変数展開の呼び出し（`os.system`・`os.popen`・`os.spawn`・`shell=True`・`os.path.expandvars`・`os.environ`・`os.getenv`・`subprocess`・`pty.spawn`・`pexpect`・`commands.`・`Template`・`substitute`）を含まない、(4) 続くトークンに `..` のパス要素が含まれない。いずれかが判定できないときは除外せず従来どおり検査する（fail-closed）。``
- 受入基準:
  1. `` `cargo test -q -p blastguard --test backlog_20261216_plugin_root_bin_not_system_path_fp -- --include-ignored` が exit 0 で終わる。 `` (SPEC-01dbf57dc4fb-R1-A1)
  2. `` `cargo test -p blastguard --test backlog_20261216_plugin_root_bin_not_system_path_fp -- --exact plugin_root_bin_in_python_text_is_not_deny` の出力に `1 passed` と `0 ignored` が含まれる（テストが ignore されず実際に走る）。 `` (SPEC-01dbf57dc4fb-R1-A2)
  3. ``テスト `plugin_root_bin_in_python_text_is_not_deny` の本体（program 文字列・import・assert）は変更されず、差分は provenance_commit d0570766e のテストファイルと比べて `#[ignore = ...]` 行の削除だけである（`git diff d0570766e -- <file>` で確認）。`` (SPEC-01dbf57dc4fb-R1-A3)
  4. ``対照テスト `control_same_program_without_bin_string_is_not_deny` が引き続き pass する。`` (SPEC-01dbf57dc4fb-R1-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -q -p blastguard --test backlog_20261216_plugin_root_bin_not_system_path_fp -- --include-ignored` (失敗確認 EV-1 引き継ぎ (批准 9ca15e7b の失敗記録) / 合格確認 EV-3)

### R2

- 要件文 (SPEC-01dbf57dc4fb-R2): ``R1 の除外は過剰であってはならない（回帰ガード）。次の各形を、非 stdlib import（例 `import yaml`）付きの `python3 - <<'EOF'` program text に埋め、書き込み verb（例 `open(p, 'w').write`）を含めた入力は、いずれも Deny のままである: (a) 変数前置の無い `/bin/fde`、(b) `"/bin/fde"`、(c) `'/usr/bin/x'`、(d) 空白・`=`・`(` の直後の `/bin/x`、(e) 許可リストに無い変数 `${X}/bin/x`、(f) 演算子付き `${X:+}/bin/ls`・`${CLAUDE_PLUGIN_ROOT:-}/bin/ls`、(g) `..` を含む `${CLAUDE_PLUGIN_ROOT}/../../bin/x`、(h) `${` で開いていない `}` の直後 `"{}/bin/ls".format("")`、(i) 同じ program に `${CLAUDE_PLUGIN_ROOT}/bin/fde` と前置の無い `/bin/x` の両方、(j) `${XCLAUDE_PLUGIN_ROOT}/bin/x`、(k) 引用符なし heredoc `<<EOF` の本体にある `${CLAUDE_PLUGIN_ROOT}/bin/x`、(l) ダブルクォートの `python3 -c "...${CLAUDE_PLUGIN_ROOT}/bin/x..."`、(m) 引用符付き heredoc でも `os.system('rm -f ${CLAUDE_PLUGIN_ROOT}/bin/x')` を含む program、(n) `perl -e 'unlink "${CLAUDE_PLUGIN_ROOT}/bin/x"'`、(o) `bash -c "python3 - <<'EOF' ... open('${CLAUDE_PLUGIN_ROOT}/bin/x','w') ... EOF"`、(p) `cat <<EOF | bash` の中にある引用符付き python heredoc（`${CLAUDE_PLUGIN_ROOT}/bin/x` に書き込む）、(q) 引用符付き heredoc 内の `string.Template('${CLAUDE_PLUGIN_ROOT}/bin/x').substitute(CLAUDE_PLUGIN_ROOT='')` に書き込む program、(r) 引用区間を連結した `python3 -c 'open("'"${CLAUDE_PLUGIN_ROOT}"'/bin/x","w")'`。(a)〜(r) の各記号内の小分けの形（(d) の空白・`=`・`(`、(f) の 2 形）もそれぞれ別の入力にする。``
- 受入基準:
  1. ``同テストファイルに `#[ignore]` 無しで、(a)〜(r)（各記号内の小分けの形を含む）の各形を別々の入力として判定し（Bash コマンド全体を blastguard に渡す。(k)(l)(n)(o)(p)(r) は heredoc・-c・perl・bash -c・パイプの形そのまま。1 入力に複数形を混ぜない。表を回すループ可）、各入力について `matches!(d, Decision::Deny(..))` を assert するテストがある（理由文はどの検出器かを問わない。A7）。ただし (k) は literal scan に到達しない（A8）ので、`matches!(d, Decision::Deny(..) | Decision::Ask(..))`（Allow でない）を assert し、その代わりに literal scan に到達する変種 (k') — 引用符なし heredoc `<<EOF` の本体に `exec("open('${CLAUDE_PLUGIN_ROOT}/bin/x','w')")` を含む program — について `matches!(d, Decision::Deny(..))` を assert する。(k') は落ちることの確認 (2a) の観測対象に含める。`` (SPEC-01dbf57dc4fb-R2-A1)
  2. `` `cargo test -q -p blastguard --test backlog_20261216_plugin_root_bin_not_system_path_fp -- --include-ignored` が exit 0 で終わる。 `` (SPEC-01dbf57dc4fb-R2-A2)
  3. ``既存 unit test `finds_system_paths_at_token_boundaries_only`（literal_scan.rs:228）が変更なしで pass する: `cargo test -q -p blastguard --lib literal_scan` が exit 0。`` (SPEC-01dbf57dc4fb-R2-A3)
  4. `落ちることの確認（N5・N7）: R1 の条件を (2a) 引用で展開されない文脈か、(2b) Bash 行の最上位にあり入れ子でないか、(3) シェル起動・変数展開の呼び出しを含まないか、の 3 つに分け、それぞれを一時的に常に成り立つものとした実装で、R2 のテストの少なくとも 1 入力が Deny でなくなる（テストが FAIL する）ことを 1 回ずつ（計 3 回）観測し（(2b) で落ちる入力は (o) か (p) であること）、その結果（落ちた入力の記号と出力の抜粋）をテストファイル冒頭の doc comment に記録する。どちらかで何も落ちなければ、その条件が literal scan だけで Deny になる入力を R2 に足して再観測する。一時的な変更は commit しない。` (SPEC-01dbf57dc4fb-R2-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -q -p blastguard --test backlog_20261216_plugin_root_bin_not_system_path_fp -- --include-ignored` (失敗確認 EV-2 / 合格確認 EV-4)
