# bg-b0828560 — blastguard: `${VAR}/bin/...` を program text のシステムパスと読まない

target: harness の linked worktree `/home/hiroyuki_nakayama/src/.harness-worktrees/fde-bg-b0828560`（crate: blastguard）
backlog: b0828560（p2, false-positive）

## 観測（2026-12-16）

Bash `python3 - <<'EOF' ... EOF` の program text に JSON 文字列 `"${CLAUDE_PLUGIN_ROOT}/bin/fde session-start"` を含め、
非 main の worktree 内の tracked ファイルを書き換えようとしたら Deny された。逐語:
"the python program text names the system path `/bin/fde` (literal scan, policy section 3) — a file in a system directory; changing, overwriting or removing an OS file can break the machine itself, so blastguard refuses it"

`${CLAUDE_PLUGIN_ROOT}/bin/fde` は plugin 相対パスであり `/bin` ではない。

## 原因（コードの逐語）

- `crates/blastguard/src/detect/interpreter/literal_scan.rs:17-19`:
  `fn is_path_char(c: char) -> bool { c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+' | '@' | '%' | '~' | ',') }`
- `crates/blastguard/src/detect/interpreter/literal_scan.rs:26`:
  `let starts_token = chars[i] == '/' && (i == 0 || !is_path_char(chars[i - 1]));`
  → `}` は path char ではないので、`${CLAUDE_PLUGIN_ROOT}` の直後の `/bin/fde` がトークン先頭（絶対パス）と判定される。
- 再現テスト（ignore 付き RED、main に commit 済み）:
  `crates/blastguard/tests/backlog_20261216_plugin_root_bin_not_system_path_fp.rs:38-52`
  `plugin_root_bin_in_python_text_is_not_deny`（`#[ignore = "RED(b0828560): ..."]`）。
  非 stdlib import（`import yaml`）があるときだけ literal scan に到達する（同ファイル :54-56 の doc）。

## 要件

R1: program text 中で `${NAME}`（シェル変数展開の閉じ括弧 `}`）の直後に続く `/...` は、絶対パスの始まりとして扱わない
（その変数の値は不明で、`/bin` などのシステムディレクトリを指すとは言えないため、変数を前置したパスはシステムパス判定の対象外）。
- 完了判定: `cargo test -q -p blastguard --test backlog_20261216_plugin_root_bin_not_system_path_fp -- --include-ignored` が exit 0、
  かつ `plugin_root_bin_in_python_text_is_not_deny` から `#[ignore]` が外れている。

R2（回帰ガード）: 変数の前置が無い本物のシステムパス（例 `/bin/fde`、`"/bin/fde"`、`'/usr/bin/x'`、空白や `=`・`(`・引用符の直後の `/bin/...`）を
program text に書き、かつ書き込み・削除・実行の verb を含む場合は、従来どおり Deny のまま。
- 完了判定: 同じテストファイルに、本物のシステムパス + verb の program が Deny であることを検査するテストが ignore なしで存在し、
  `cargo test -q -p blastguard --test backlog_20261216_plugin_root_bin_not_system_path_fp -- --include-ignored` が exit 0。
  既存の `literal_scan.rs` 内 unit test `finds_system_paths_at_token_boundaries_only`（:228）が通り続ける（`cargo test -q -p blastguard --lib literal_scan`）。

## 仮定（推測。根拠つき）

- A1 type: harness（harness 自身の gate の修正）。
- A2 `${...}` 以外の前置（`$VAR/bin`）は `R` が path char なので既にトークン先頭にならない（:17-19, :26 の読みからの推測。テストで未確認）。R1 の範囲は `}` の直後に限る。
- A3 `}` の直後でも `${` で開いていない `}`（例 Python の dict `{}` の直後の `/bin/x`）を R1 の例外に含めるかは、`}` 直前に対応する `${` があるかで判定するのが保守的（含めない＝従来どおりスキャン）。可逆な設計判断。
- A4 修正は blastguard の version micro bump（Cargo.toml / plugin.json / marketplace.json lockstep）を伴う。blastguard は GATE クレートなので rollout は `--canary` 必須。
