# blastguard

Bash コマンドが cmdstyle に合うかだけを判定する PreToolUse フック（`docs/specs/blastguard-cmdstyle.md`、2026-12-29 ユーザー裁定）。

- 対象は Bash だけ。Edit / Write / Read など他のツールは判定せず、何も出力せず exit 0。
- 実効 cwd が linked worktree（`git worktree list --porcelain` の 2 件目以降）か temp（`$TMPDIR`、`/tmp`、`/private/tmp`、`/var/folders`、`/private/var/folders`）の中なら判定しない。実効 cwd はコマンドが `cd <絶対パス> && ...` で始まればそのパス、なければ payload の `cwd`。
- それ以外は次の規則だけを判定し、破れば理由に `cmdstyle:` と規則名と指示文を付けて deny する。合えば何も出力しない。
  - C1 全体 500 文字以下
  - C2 単純コマンド 8 個以下
  - C3 eval / alias / 関数定義 / ブレース展開 / 引用符外グロブ / プロセス置換 / 配列 / zsh 構文 / シェルへのパイプ / 変数のコマンド名を含まない
  - C4 heredoc 本文 10 行以下、`python3 -c` 等の本文 200 文字以下
  - 構文を読めないコマンドは deny
- `blastguard session-start` / `blastguard subagent-start` が cmdstyle の指示文を `additionalContext` として出す（`guidance.txt`）。

cmdstyle に合うコマンドは内容を問わず通る（再帰削除なども止まらない）。それ以外の判定（システム path・main の保護・GHA・秘密情報など）は行わない。フックの経路から呼ばれなくなった旧判定コードのうち、バイナリ専用だったもの（`bang` / `retro` / `shape` / `log` サブコマンドなど）は phase 2 で削除した。`blastguard::detect::detect` は riskgrade / condukt / specguard / daily がライブラリとして使うので lib に残してある（フックは呼ばない）。
