# fde-gate-fp — fde gate (PreToolUse) の誤検知 6 件を直す

target: harness の worktree `/home/hiroyuki_nakayama/src/.harness-worktrees/fde-gate-fp`（crate: `crates/fde`）
backlog: bfc05778 / ccf2d449 / 0ede7bde / fc2514c5 / 8afd63d6 / 726b5308（いずれも 2026-12-16 観測の false-positive）

## 全体方針

- 直すのは「Deny すべきでないものを Deny している」誤検知だけ。fail-closed は維持する: 本当に state dir（`~/.fde`）や未批准 target へ書く形、
  および静的に解決できない値は今までどおり Deny / undetermined のまま。
- 各要件には RED 再現テスト（`crates/fde/tests/` 配下、main に `#[ignore = "RED(...)"]` 付きで commit 済み）と、ignore 無しの回帰ガードテストがある。
  修正はこの回帰ガードを通し続けること。

## 要件

R1 (bfc05778): 読み取り専用コマンド（`grep` など）の `--opt=glob` 形の語（`--include=*.py`）を、`=` を含む glob であることだけを理由に
undetermined として Deny しない。cwd も他の引数も target 外のときは Allow。`=` の右側を path 候補として判定する、または書き込み形でないコマンドでは対象外にする。
書き込み形のコマンドの glob、および target / state dir へ届き得る glob は従来どおり Deny / undetermined のまま。
- 根拠: `crates/fde/src/bashwords.rs:297` `return no("contains `=`", Unres::Escaping);`、同 `:286-288` `"the Bash word `{}` is a glob that {what}, so the fde gate cannot show it stays clear of the target"`。
  RED: `crates/fde/tests/backlog_20261216_gate_readonly_grep_include_glob_fp.rs:50-51` `readonly_grep_with_include_glob_outside_target_is_allowed`
  （cmd: `grep -rn "x" --include=*.py --include=*.json scripts crates/foo`、未批准 target 登録下で `allow` を期待）。
  対照（ignore 無し）: `control_grep_without_include_glob_is_allowed`（:66）。
- 完了判定: `cargo test -q -p fde --test backlog_20261216_gate_readonly_grep_include_glob_fp -- --include-ignored` が exit 0、
  かつ `readonly_grep_with_include_glob_outside_target_is_allowed` から `#[ignore` 属性が外れている。ignore 無しの既存テスト `control_grep_without_include_glob_is_allowed` が通り続ける。

R2 (ccf2d449): heredoc 本文の行頭が `fde` + `$` 語でも、`fde` を実行していなければ Deny しない（本文はテキスト）。
対象形: 引用付き `<<-'EOF'`（タブ字下げ本文/終端）、引用付き heredoc の開始行に `&& cmd` が続く形、引用なし `<<EOF`。
本当に `fde` を実行していて subcommand 語が解決できない（`fde $x` を実行する）形は従来どおり Deny。
- 根拠: `crates/fde/src/gate.rs:1584-1586` `"the Bash command runs `fde` but its subcommand word cannot be statically resolved to a literal (`$`, `$(...)`, backtick, glob, unterminated quote); write the subcommand literally"`（`fde_subcommand_unresolved` は `gate.rs:1494`）。
  `crates/fde/src/bashwords.rs:29-31` `"the bodies of quoted here-documents (`<<'X'`, `<<"X"`, `<<-'X'`, `<<-"X"`) are not words (`crate::heredoc::strip_quoted_bodies`, fde-t14 R2); unquoted here-doc bodies, and a quoted one with no terminator line, are lexed as words like the rest of the command."`
  （`strip_quoted_bodies` は `crates/fde/src/heredoc.rs:115`。なぜ `<<-'EOF'` が RED のままかの経路は未追跡: 推測）。
  RED: `crates/fde/tests/backlog_20261216_gate_heredoc_body_fde_word_fp.rs` の `dash_quoted_heredoc_body_fde_word_is_text`（:47, `cat > f.rs <<-'EOF'\n\tfde $x\n\tEOF`）、
  `chained_opener_heredoc_body_fde_word_is_text`（:53, `cat >> a.rs <<'EOF' && cargo test\nfde $y\nEOF`）、
  `unquoted_heredoc_body_fde_word_is_text`（:59, `cat > f.rs <<EOF\n  fde $x\nEOF`）。対照（ignore 無し）: `control_plain_quoted_heredoc_with_fde_words_is_allowed`（:65）。
- 完了判定: `cargo test -q -p fde --test backlog_20261216_gate_heredoc_body_fde_word_fp -- --include-ignored` が exit 0、
  かつ上記 3 テストから `#[ignore` 属性が外れている。`control_plain_quoted_heredoc_with_fde_words_is_allowed` が通り続ける。

R3 (0ede7bde): git のグローバルオプション（`-C <dir>` / `--no-pager`）がサブコマンドの前にあっても、読み取り専用サブコマンド（`grep`/`log`/`show` 等）の
`$` を含む語を「書き込み可能コマンドの引数」として Deny しない。グローバルオプションを読み飛ばしてサブコマンドを特定する。
読み飛ばせないオプション・サブコマンドが特定できない形・書き込み系サブコマンドは従来どおり write-capable 扱い（fail-closed）。
- 根拠: `crates/fde/src/bashwords.rs:475-481` `fn git_writes(args: Vec<&Word>) -> bool { ... let Some((sub, rest)) = args.split_first() else { return true; }; if sub.expansion.is_some() || sub.glob { return true; }`
  （先頭の語をそのままサブコマンドとみなす構造に読める。`-C` / `--no-pager` が `sub` になる、という因果は読みからの推論でテスト未確認）。`READ_SUBS` は同関数内（`"grep"` を含む）。
  RED: `crates/fde/tests/backlog_20261216_gate_git_global_opt_dollar_fp.rs` の `git_C_grep_with_dollar_pattern_is_allowed`（:56）、
  `git_no_pager_grep_with_dollar_pattern_is_allowed`（:71, `git --no-pager grep -c "$id" HEAD -- f`）、`observed_for_loop_command_is_allowed`（:86）。
  対照（ignore 無し）: `control_git_grep_dollar_without_global_opt_is_allowed`（:100）、`control_git_C_grep_without_dollar_is_allowed`（:114）。
- 完了判定: `cargo test -q -p fde --test backlog_20261216_gate_git_global_opt_dollar_fp -- --include-ignored` が exit 0、
  かつ上記 3 テストから `#[ignore` 属性が外れている。2 つの対照テストが通り続ける。

R4 (fc2514c5): state dir パス（`~/.fde`）を、書き込み先として使わずテキストとして含むだけの Bash コマンド（`echo '...<state>/target.toml'`、
`backlog add --notes '... <state> ...'`、`git commit -m '... <state> ...'`、`grep -c foo <state>/target.toml` の読み取り）は Deny しない。
書き込み先（redirect 先、`rm` / `cp` / `tee` 等の書き込みコマンドの引数）に当たる語だけを Touch とする。
`> <state>/x`、`rm <state>/x`、`cp a <state>/y`、`>> <state>/target.toml`、`tee <state>/x` は Deny のまま。
- 根拠: `crates/fde/src/gate.rs:651-657` `.find(|a| command.contains(a)) { return Touch::Hit(format!("the Bash command names {a}")); }`（コマンド文字列全体への部分文字列一致。同種の一致が `:1268-1269` にもある）。
  deny 文は `gate.rs:1921-1923` `"{hit}: the fde state directory {} is not writable by the model (it holds the target config `target.toml`, the ratification, the verdict copy and the evidence ledger); only the `fde` commands and the human change it"`。
  RED: `crates/fde/tests/backlog_20261216_gate_state_path_in_string_fp.rs:52-53` `commands_that_only_name_the_state_dir_as_text_are_allowed`。
  回帰ガード（ignore 無し）: `control_writes_into_the_state_dir_stay_denied`（:79）。
  注意: `:1268-1269` 側（target root）の同種一致を変えるかは本件の範囲外（推測。本件のテストは state dir のみを固定している）。
- 完了判定: `cargo test -q -p fde --test backlog_20261216_gate_state_path_in_string_fp -- --include-ignored` が exit 0、
  かつ `commands_that_only_name_the_state_dir_as_text_are_allowed` から `#[ignore` 属性が外れている。`control_writes_into_the_state_dir_stay_denied` が通り続ける。

R5 (8afd63d6): ラッパー（`timeout 60` など）の後ろが読み取り専用/未知のコマンドなら、その `$` 語を write-capable の引数として Deny しない。
ラッパー自身のオプション/オペランド（`timeout DURATION`、`env VAR=`、`nice -n N` 等）を読み飛ばして内側のコマンドを分類する。
読み飛ばせないラッパーは従来どおり write-capable（fail-closed）。`timeout 60 rm $x` / `timeout 60 tee $x` / `rm $x` は Deny のまま。
- 根拠: `crates/fde/src/bashwords.rs:395-398` `const WRAPPERS: &[&str] = &[ "sudo", "doas", "env", "command", "builtin", "exec", "nohup", "time", "nice", "ionice", "stdbuf", "timeout", ];`
  と `:450` `if WRAPPERS.contains(&name) || WRITERS.contains(&name) {`（ラッパー名を内側のコマンドを見ず write-capable とする。`segment_writes` は `:422`）。
  RED: `crates/fde/tests/backlog_20261216_gate_wrapper_dollar_fp.rs` の `timeout_wrapped_readonly_with_dollar_is_allowed`（:60）、
  `observed_for_loop_with_timeout_claude_is_allowed`（:75）。
  対照（ignore 無し）: `control_expanded_lines_without_dollar_are_allowed`（:89）、`control_unwrapped_claude_with_dollar_is_allowed`（:103, `claude plugin uninstall $x@yukineko`）、
  回帰ガード `guard_timeout_wrapped_writer_with_dollar_is_denied`（:119, `timeout 60 rm $x` / `timeout 60 tee $x` / `rm $x`）。
- 完了判定: `cargo test -q -p fde --test backlog_20261216_gate_wrapper_dollar_fp -- --include-ignored` が exit 0、
  かつ `timeout_wrapped_readonly_with_dollar_is_allowed` と `observed_for_loop_with_timeout_claude_is_allowed` から `#[ignore` 属性が外れている。
  ignore 無しのテスト 3 本（`control_expanded_lines_without_dollar_are_allowed` / `control_unwrapped_claude_with_dollar_is_allowed` / `guard_timeout_wrapped_writer_with_dollar_is_denied`）が通り続ける。

R6 (726b5308): 同一コマンド内の `NAME=/abs/literal`（値に `$`・バッククォート・glob・brace・`~user` を含まない）を追跡し、`$NAME/...` を解決して通常の path 判定に流す。
`L=/tmp/x; echo hi > $L/f` は未批准 target なし・ありの両方で Allow。
非リテラル代入（`L=$(mktemp -d)`、`L=$X`）、未知変数、値が state dir 内を指す代入（`L=<home>/.fde; echo hi > $L/f`）は従来どおり Deny。
- 根拠: `crates/fde/src/bashwords.rs:26-28` `"What it does not see (documented limits): aliases, functions and `PATH` resolution; `cd` inside the command (every relative word resolves against the payload cwd); paths a program computes at run time."`
  （変数代入追跡は documented limits に無く、未実装と読める。`segment_writes` 内の `is_assign` は `:424` で代入語の判別のみ。）
  deny 文（state dir 側）は `crates/fde/src/gate.rs:1927-1928` `"{why}: the fde state directory {} is not writable by the model, so a word that may point into it is denied"`。
  RED: `crates/fde/tests/backlog_20261216_gate_literal_assign_redirect_fp.rs` の `literal_assign_then_redirect_is_allowed_without_target`（:87, `L=/tmp/x; echo hi > $L/f`）、
  `literal_assign_then_redirect_is_allowed_with_unratified_target`（:102）。
  対照/回帰ガード（ignore 無し）: `control_read_with_assigned_var_is_allowed`（:116）、`control_literal_path_redirect_is_allowed`（:125）、
  `control_non_literal_assign_redirect_stays_denied`（:134）、`control_assign_pointing_into_state_dir_stays_denied`（:149）。
- 完了判定: `cargo test -q -p fde --test backlog_20261216_gate_literal_assign_redirect_fp -- --include-ignored` が exit 0、
  かつ上記 2 つの RED テストから `#[ignore` 属性が外れている。ignore 無しの 4 テストが通り続ける。

## 仮定

- A1 type: harness（harness 自身の gate クレート fde の修正）。
- A2 fde の修正に伴う version micro bump（Cargo.toml / plugin.json / marketplace.json lockstep）と rollout は、実装・納品工程の手順として扱い、本 spec の requirement にしない（blocking=false）。
