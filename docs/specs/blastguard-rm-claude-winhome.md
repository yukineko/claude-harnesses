# blastguard: `~/.claude` と Windows ホームの再帰削除を止める

## 背景（2026-12-22 の実測）

ユーザー設定 `~/.claude/settings.json` の `permissions.deny` にある `Bash(rm -rf:*)` / `Bash(rm -fr:*)` は
宛先を見ない前方一致で、scratchpad（`/tmp/claude-1000/s/...`）の削除まで止めていた。ユーザー裁定:
この deny を外し、`rm -rf` の判定は宛先を見る blastguard に任せる（選択肢 1）。外す前提として
blastguard に PreToolUse payload を渡して実測したところ（blastguard 0.2.1893）、次の 2 つが **allow** だった:

- `rm -rf /home/hiroyuki_nakayama/.claude` — Claude Code の settings・plugin・memory・session 記録の全体
- `rm -rf /mnt/c/Users/hiroyuki_nakayama` — WSL から見た Windows のユーザープロファイル

同じ実測で `/`、`/*`、`~`、`$HOME`、`/home/<user>`、`~/.ssh`、`/usr`、`/etc`、main 作業ツリーとその配下、
`.git`、`~/src` は deny、scratchpad・worktree の `target`・`/tmp/foo` は allow だった。
判断記録: `fde-decide-6e2c12fbdbb9`（両方とも deny する）。

## 要件

- **R1 `~/.claude`**: `$HOME/.claude` **そのもの**と、その中身を丸ごと消す `~/.claude/*` を再帰削除・削除するコマンドは deny。
  **直下のエントリ（`~/.claude/settings.json`、`~/.claude/projects`、`~/.claude/plugins` 等）とそれより深い場所は allow のまま**。
  2026-12-10 のユーザー裁定「.claude以下の処理はallowでいい」（`$HOME/.claude/**` の書き込み・`rm -rf` を含む削除は Allow、
  `tests/claude_dir_allow_red_20261210.rs`）に従う。同裁定は `~/.claude` 本体を「not pinned either way」としていたので、
  本体だけをここで deny に決める（当初案の「直下も deny」は裁定と衝突したため撤回、2026-12-22）。
  表記は `~/.claude`、`$HOME/.claude`、`${HOME}/.claude`、絶対パス、cwd 相対（cwd が `$HOME` のとき `.claude`）、
  末尾スラッシュ付き、`rm -fr`・`rm -r -f`・`rm --recursive --force` のいずれでも同じ判定。
- **R2 Windows ホーム**: `/mnt/<drive>/Users/<name>` そのもの、およびその**直下のエントリ**の削除は deny。
  `/mnt/c/Users/<name>` だけでなく他ドライブ文字（`/mnt/d/Users/<name>`）も対象。
- **R3 深い場所は従来どおり**: 上の 2 つより深いパスの削除（例 `~/.claude/plugins/cache/<m>/<p>/<old-version>`、
  `~/.claude/projects/<proj>/<session>/tool-results/x`、`/mnt/c/Users/<name>/src/proj/target`）は、
  この変更では判定を変えない（今 allow のものは allow のまま）。
- **R4 回帰ガード**: 上の実測で deny だったものは deny のまま、allow だった scratchpad・worktree の `target`・
  `/tmp/foo` は allow のまま。
- **R5 判定不能は制限側**: `$HOME` を解決できない等で R1/R2 の判定ができないときは allow にしない
  （既存の blastguard の判定不能の扱いに従う）。

## 限界

`~/.claude` の直下以下（settings・memory を含む `~/.claude/projects/<proj>/memory` など）は 2026-12-10 裁定により守らない。
Windows ホームは直下より深い場所を守らない。
`find <root> -delete`（root が never-deleted top のとき。`-mindepth 1` 以上で root が残る場合を除く）と
`mv <top> <x>`（`~/.claude`・`~/.claude/projects`・`/mnt/<d>/Users[/<name>]`）は、backlog 5f613825 で `rm` と同じ判定
（`protected_top`）の対象になり Deny する（以前は対象外で allow だった）。サブエントリの判定は変えていない。
