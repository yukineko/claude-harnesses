# blastguard — cmdstyle 判定だけを行う (2026-12-29 ユーザー裁定)

## 裁定（逐語）

> blastguardはコマンド実行の範囲のいとし、それ以外のことは一切するな。そして、cmdstyleにのっとっているかどうか、それ以外のコマンドについてはすべて拒否するだけとせよ。worktree内、temp内の処理についての判定はするな
>
> cmdstyleを独立にする意味があると思ってないので、それも統合する。

経緯: blastguard が直近 30 日の crates 追加行の 41.7%・commit の 20.7% を占め、実用性を失った
（測定: scratchpad の rootcause-blastguard.md、rev 9e06c64ee）。原因は、形ごとの規則と敵対的レビューが
際限なく行を生み、凍結の例外が自己申告だったこと。

## 判定（これだけ）

- **R1 対象は Bash だけ。** Bash 以外のツール（Edit / Write / MultiEdit / NotebookEdit / Read / Grep / Glob）は判定しない。
  hook が呼ばれても何も出力せず exit 0（判定なし）。
- **R2 worktree・temp の中は判定しない。** 実効 cwd が次のどれかの中なら、何も出力せず exit 0:
  - main checkout ではない linked worktree（`git worktree list --porcelain` の 2 件目以降）
  - temp: `$TMPDIR`、`/tmp`、`/private/tmp`、`/var/folders`、`/private/var/folders`
  実効 cwd は、コマンドが `cd <引用符なしの絶対パス> && ...` で始まればそのパス、そうでなければ payload の `cwd`。
  パスは symlink を解決して比べる。解決できない・git が失敗したら「中ではない」とみなし R3 で判定する（判定する側に倒す）。
- **R3 それ以外は cmdstyle に合うかだけを判定する。** 合えば allow、合わなければ deny（理由に破った項目と cmdstyle の文面）。
  - C1 コマンド全体が 500 文字以下。
  - C2 単純コマンドが 8 個以下（`;` `&&` `||` `|` 改行で区切られた数）。
  - C3 次を含まない: `eval`、`alias`、関数定義（`name()` / `function`）、ブレース展開（`{a,b}` / `{1..3}`）、
    引用符の外のグロブ（`*` `?` `[`）、プロセス置換（`<(` `>(`）、配列（`a=(` / `${a[`）、zsh 固有の構文
    （`=(`、`**/`、glob 修飾子 `(.)` 等）、シェルへのパイプ（`| bash` `| sh` `| zsh` `| dash`）、変数をコマンド名にする形（`$X ...`）。
  - C4 heredoc の本文が 10 行以下、`python3 -c` / `python -c` / `node -e` / `ruby -e` / `perl -e` の本文が 200 文字以下。
  - 構文を読めないコマンドは deny（判定不能は制限側。CLAUDE.md §3）。
- **R4 それ以外のことは一切しない。** システム path・保護 path・main の保護・GHA・秘密情報・learned table・mission
  フィルタ・interpreter 解析などの判定は外す。

## cmdstyle の統合

- **R5** cmdstyle の指示文（SessionStart / SubagentStart で注入）を blastguard が出す。最後の行は
  「worktree と temp の外では、これに合わないコマンドを blastguard が拒否する」と書く。
- **R6** cmdstyle crate は blastguard が指示文を出すようになってから marketplace と workspace から外す。

## 段階

1. blastguard バイナリを R1〜R5 に置き換えて rollout する（hooks.json は今の matcher のまま。Bash 以外は R1 で素通り）。
   今の blastguard が自分の hooks / rules への書き込みを拒否するため、hooks.json の変更は 2 にまわす。
2. 新しい blastguard の rollout 後に: hooks.json を Bash だけ + SessionStart / SubagentStart にし、cmdstyle を外し（R6）、
   使われなくなった旧判定コードを削除する。

## 手放すもの（測れないので判断で決めた。事後レビュー対象）

cmdstyle に合うコマンドは内容を問わず allow になる。たとえば `rm -rf ~`、`cat ~/.ssh/id_rsa`、main checkout での
`git reset --hard` は blastguard では止まらない。残る防御は Claude Code の権限設定・fde gate・repo の git hook。
