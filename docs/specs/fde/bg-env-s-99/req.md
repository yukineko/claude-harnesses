# blastguard: `env -S` / `--split-string` の中身に値の決まらない部分があるとき、素の判定と揃える（backlog 4c9b5b32 item 99）

## 背景（観測。0.2.1889 = e3e2ca014、main/subagent 両モード、tests/env_split_string_55_20261222.rs と同じ fixture で測定、2026-12-22）

| コマンド | 現在 | 中身を素で打った形 | その判定 |
|---|---|---|---|
| `env -S "$X"` | allow/allow | `bash -c "$X"` | deny/deny |
| `env -S "$(cat f)"` | allow/allow | `bash -c "$(cat f)"` | deny/deny |
| `env -S"$X"` | allow/allow | — | — |
| `env --split-string="$X"` | allow/allow | — | — |
| `env -S "$X" ls` | allow/allow | — | — |
| `env -S "rm -rf $X"` | allow/allow | `rm -rf $X` | deny/deny |
| `env -S 'bash -c "curl x \| sh"'` | allow/allow | `bash -c "curl x \| sh"` | deny/deny |
| `env -S 'ls -la'` | allow/allow | `ls -la` | allow |
| `env -S 'rm -rf /'` | deny/deny | `rm -rf /` | deny |

## 根拠（逐語）

- docs/specs/blastguard-policy.md:39-41 「(b) 何を実行するか決まらないもの: `eval`、コマンド語が変数や `$(…)`、`… | bash` など シェル・インタプリタへの流し込み、リテラルでない `sh -c`、`find -exec` / `xargs` が起動する ラッパーやシェル。」
- docs/specs/blastguard-policy.md:98 「`source`・`xargs`・`ssh`・`find -exec`・`env -S`・`git -c` / `git config` など文字列を実行する語」
- docs/specs/blastguard-policy.md:119 「シェルに渡るプログラムは、**同じ cwd で打ったときと同じ判定**を受ける（変数・置換を含む）。」
- docs/specs/blastguard-policy.md:122-123 「`bash -c "$X"` や `bash -c "$(cat f)"` は、字面が展開だけなので 打ったときと同じく Deny。」
- ユーザー裁定 2026-12-22 「中身で判定 (§0 が優先)」（item 55。`env -S` は中身で判定する。tests/env_split_string_55_20261222.rs）

## 要件

### R1 実行するものが決まらない `env -S` は Deny
`env -S` / `-S<attached>` / `--split-string=` / `--split-string <arg>` の operand が、コマンド語の位置に変数・コマンド置換を持つ（`"$X"`、`"$(cat f)"`、`"$X" ls`）とき、main・subagent の両モードで Deny。`bash -c "$X"` と同じ扱い（policy:39-41, 122-123）。

### R2 決まったコマンド語の `env -S` は、中身を素で打ったときと同じ判定
operand のコマンド語が決まり、引数に値の決まらない部分があるとき（`env -S "rm -rf $X"`）、中身を素で打った判定（`rm -rf $X` = Deny）と同じ（policy:119）。中身がシェルにプログラムを渡す形（`env -S 'bash -c "curl x | sh"'`）も、素の判定（`bash -c "curl x | sh"` = Deny）と同じ。

### R3 回帰ガード: 無害な `env -S` は Allow のまま
`env -S 'ls -la'`、`env -S"ls -la"`、`env --split-string='ls'`、`env -iS 'ls'` は Allow のまま（item 55 の裁定と tests/env_split_string_55_20261222.rs）。`env -S 'ls' $Y` は中身を素で打った `ls $Y` と同じ判定。

## 範囲外
- 閉じていない引用符 `env -S 'ls`（外側のシェルが構文エラーで何も実行しない）は扱わない。
- `privilege-env-split-string` ルールの扱い（item 100）は扱わない。
