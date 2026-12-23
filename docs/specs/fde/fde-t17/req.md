# fde-t17 — dogfood を止める 3 つの不足（T17・T18・T19）

出典: docs/ANALYSIS-goal-gap-20261214.md §7「dogfood の実走結果」1〜3。
target: /home/hiroyuki_nakayama/src/.harness-worktrees/fde-t17（harness の linked worktree）。触る crate は fde と backlog。

## R1（T17）共有の primary 作業ツリーを target にしない

事故: agent が target 引数を省いて `fde begin --spec` を実行し、cwd の harness main（primary 作業ツリー）が登録され、
全セッションの Bash が deny された。

根拠:
- crates/fde/src/ratify.rs:664 `pub fn begin(target: &ResolvedTarget, spec: &Path, state_dir: &Path) -> Verdict {` — target の種類を見ていない。
- crates/fde/src/delegate.rs:321 `pub fn is_linked_worktree(root: &Path) -> Determination<bool>` — `Known(false)` は「`.git` is a directory (a normal clone / main work tree)」。
- crates/fde/src/intake.rs:269 `let code = match ratify::begin(target, spec, state_dir) {`

要件: `fde begin` と `fde intake` は、解決した target root が **linked worktree を 1 つ以上持つ repo の primary 作業ツリー**
（`.git` がディレクトリで、`.git/worktrees/` に 1 件以上のエントリがある）なら、何も登録・claim せず exit 1 で拒否する。
メッセージは root を逐語で含み、linked worktree を target にするよう促す。target を明示したときも省略したときも同じ。
linked worktree を持たない primary 作業ツリー（素の clone・テスト用の一時 repo）は今どおり登録できる。
`.git/worktrees` の有無・中身が読めない等の判定不能は exit 2（何も登録しない）。

仮定（可逆）: 分析文書の「target 引数の省略を許さない」は採らない。事故の原因は省略そのものではなく共有の primary ツリーの登録であり、
省略禁止は既存テスト 40 本超の呼び出し形を壊す。省略しても cwd が linked worktree なら安全。

## R2（T18）未批准・証跡ゼロの intake 済み target は begin で spec を差し替えられる

根拠:
- crates/fde/README.ja.md:438 「intake した target への `fde begin` は拒否される(やり直しは `fde forget` が先)。」
- SKILL の (b2) 手順 2「修正して再検証（仮定の追加・spec の修正のあと、1 に戻る。spec を直すと fingerprint が変わるので検証もやり直す）」

要件: intake で登録した target が **未批准かつ証跡ゼロ** なら、同じ target への `fde begin --spec <NEW>` は spec を NEW に差し替えて exit 0。
intake link（intake.json）は残り、`fde intake done` は従来どおり使える。`fde status` は新しい spec の未批准を示す。
批准済み、または証跡が 1 件以上ある intake 済み target への begin は今どおり exit 1（何も変えない）。証跡の有無が判定できないときは exit 2。
fde gate は、未批准の target があっても `fde begin --spec <SPEC> <TARGET>` の単独呼び出しを allow する（既存の例外。回帰テストで固定する）。

## R3（T19）`fde intake --task ID` は指定した候補だけを判定する

根拠:
- crates/fde/src/intake.rs:4-5 「`intake` claims the backlog task for this session (`backlog next --claim`; the CLI has no claim-by-id, so a claim of a different task is released」
- crates/fde/src/intake.rs:257 `"fde intake: refused: the next pending task is {id}, not {task} ..."`
- 実測: キュー先頭の 573d0e44（別マシンの古いタスク）のせいで `--task 9fc5baa5` が claim できなかった。

要件:
- backlog に `next --claim --id <ID>` を追加する。指定 ID が pending で他セッションの lease が無ければその ID だけを claim して JSON を出す。
  pending でない・lease 中・存在しない・スコープ外なら非 0 で理由を出し、**他のタスクは claim しない**。`--id` は `--claim` 無しでも使え、そのときは読むだけ。
- `fde intake --task ID` は `backlog next --claim --id ID` を使う。キュー先頭に別の（優先度の高い）タスクがあっても ID を claim して登録する。
  先頭のタスクは claim されないまま残る。ID が claim できないときは何も登録せず exit 1。
