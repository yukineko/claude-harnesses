# gate に止められたら課題にして次へ — 3 つの裁定の実装仕様（2026-12-22）

ユーザー指示（逐語）: 「処理できないのはいいが、止まるのは許せない。Gateで止めてなにもできずに対策もできないなら、
それは課題にした上で次の処理があれば実行してほしい」。fde pending の回答（`fde pending resolve` 済み）:

- p-43625be7 → 「証跡保護を優先」
- p-6ceabdc7 → 「untestable 区分を足す」
- p-41244b62 → 「両方」

## A. blastguard: `~/.claude/projects` の削除は deny（p-43625be7）

- **A1**: `$HOME/.claude/projects` そのものを消すコマンド（`rm -rf`・`rm -r`・`rm -fr`・`rmdir`・`unlink`、`~` / `$HOME` /
  絶対パス / cwd 相対の各表記）は deny。2026-12-06 の証跡保護（`tests/transcript_write_deny_20261206.rs`、
  `src/detect/protected_call.rs`）に揃える。現状 `rmdir` は deny、`rm -rf` は allow で食い違っている。
- **A2**: `~/.claude/projects` の**中**の扱い（例 `rm -rf ~/.claude/projects/<proj>/<session>/tool-results/x`）は
  2026-12-06 の既存保護がどう判定しているかに従い、この変更では変えない（回帰ガードで現状を固定する）。
- **A3**: `~/.claude` の他の直下エントリ（`settings.json`・`plugins` 等）は 2026-12-10 裁定どおり allow のまま。

## B. backlog: 再現テスト無しの untestable 区分（p-6ceabdc7）

- **B1**: `backlog add ... --untestable "<理由>"` で、`--repro-test` 無しに起票できる。理由が空・空白だけなら拒否（exit 2、何も書かない）。
  `--repro-test` と同時指定は拒否。
- **B2**: untestable の行は `untestable = "<理由>"` を持ち、`backlog list` に区別できる表示（例 `[untestable]`）で出る。
  status は `pending`。blastguard の分類タグ要件（fail-open / false-positive）など既存の add の検査は同じく掛かる。
- **B3**: README.ja.md に使い分けを書く: 再現テストが書けるなら `--repro-test`（従来どおり優先）、運用・設計・仕様の食い違いなど
  テストにできないものだけ `--untestable`。

## C. 止まらずに課題化させる強制（p-41244b62「両方」）

- **C1（deny 文面）**: 判定を持つ gate が PreToolUse で deny / ask を返すとき、その reason の末尾に、対処できない場合の
  起票手順の一文を添える。共通の文言は harness-core に置き（例 `harness_core::gate::issue_hint()`）、少なくとも
  blastguard・fde gate・session-master gate の deny reason がそれを含む。文言例:
  「対処できなければ `backlog add --untestable "<理由>"`（または再現テスト付き）で課題にして、次の処理へ進む。」
- **C2（Stop hook）**: そのターンで gate の deny が出て、その後に `backlog add`（成功）も `fde pending add` も無いまま
  ターンを終えようとしたら、Stop を block し、deny の要約と起票手順を出す。deny の観測は PostToolUse ではなく
  transcript か deny ledger（overwatch の violations.jsonl 等、既存の記録）から行う。読めない・判定できないときは block しない
  のではなく、systemMessage で「判定できなかった」と明示する（無言の allow にしない）。同一ターンで 2 回目の block はしない
  （無限ループ防止。既存 Stop gate の stop_hook_active の扱いに揃える）。
- **C3**: C2 の置き場所は fde stop-gate の拡張か、独立した小さな Stop hook のどちらでもよいが、既存の Stop hook と二重に
  block しないこと。
