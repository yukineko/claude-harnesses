# 自律運用の規範とコード強制の監査（2026-12-22）

ユーザー裁定（逐語）: 「仕組みはコードで強制されること」「memory内にのこすのではなくコードになること。memory.mdも監査して」。

この文書は 2 つの読み取り監査（別 agent。grep と読解。拒否が実際に発火することはテストで観測していない）の結果をまとめ、
コード化の順序を決める。各行の「強制済み」は grep で見つけた箇所であり、発火の観測ではない。

## 1. fde の「止まらずに進む」規範

| 規範 | 現状 | 強制する場所（案） |
|---|---|---|
| push の権限を問う Ask を出さない（SKILL.md:200） | 未強制。pre-push は案内するだけ（.githooks/pre-push:322）。人間 Ask の grant 経路（ask.rs:166）は push.toml に関係なく有効 | PreToolUse AskUserQuestion: `[push-grant` marker の remote が push.toml にあり push-human.toml が無ければ deny |
| 判定不能の作業を push しない（SKILL.md:215「コードは強制しない」） | 一部。委任 push-grant は登録 target の report を見る（push_delegate.rs:797-812）。人間 grant・main 以外の ref・forget 済み target は見ない | pre-push（check-push-grant.py）と人間 grant 発行時にも report を見る |
| 判定不能の作業を merge しない（同上） | 未強制。P-branch はむしろ未 merge を block する（p_branch.rs:14-15） | pre-merge-commit / fde gate の `git merge`。P-branch は Undetermined の間 advisory |
| 止まってよい 3 つ以外で Ask しない（SKILL.md:218-224） | 未強制 | 既知の禁止 marker だけ deny（意味判定は不可） |
| report 0 後に merge→push→deliver→forget を進める | 一部。Stop は report 非 0 と未 merge のセッション branch だけ見る | Stop に P-deliver（deliver・push 済みでなければ block） |

文書の矛盾（コード化の前に解く）: SKILL.md:70・README.ja.md:393・references/b2-delegated-ratify.md:43 は「判定不能は Ask してよい」、SKILL.md:212・218-224 は「判定不能では止まらない」。

## 2. MEMORY.md（memory 50 ファイル）

- A（コード強制済み → 発火をテストで確かめてから pointer 化）: backlog-add-no-push（crates/backlog/src/integrate.rs:11-14）、feedback-regression-guard-pass（crates/fde/src/evidence.rs:439）、push-delegated-needs-push-toml（.githooks/pre-push）、feedback-main-tree-unrecoverable-only（crates/blastguard/src/main_tree.rs:7-11）、feedback-enterworktree-not-manual-cd（scripts/guard-maintree-edit.py）、ほか部分的なもの。
- B（memory・手順書だけ。害の大きい順）:
  1. 判定不能の作業を merge・push しない（上表）
  2. 「コードは強制しない」と書かれた手順を残さない（今回の裁定。SKILL.md の該当文言を検出する検査）
  3. 人間しか解除できないゲートを作らない（feedback-no-human-required-gates）
  4. 環境依存の失敗を pass に数えない（feedback-fde-separate-env-dependence、T21 待ち）
  5. /mnt/c 配下でビルドしない（condukt が worktree_base を /mnt/* で受けたら拒否）
  6. Bash 並列 4 まで（parallelguard の Bash プール廃止裁定 2026-12-10 と矛盾。先に整合）
  7. src 内 `#[cfg(test)]` を増やさない（baseline 付き ratchet）
  8. 測定手段の無い仮説を awaiting-measurement に入れない（hypothesis CLI）
  9. RED テストを早く main へ（backlog の repro-test 検査）
  10. mac 固有テストは Linux で skip
  11. `!` コマンドを人間に頼まない（機械判定は困難）
- C（事実・参照）: 残す。古さの確認が要るもの: github-auth-pinned-yukineko（helper の現存未確認）、fugu-router-duration-signal（計測継続未確認）、blastguard-family-migration（23/28 は古い可能性）。
- D（片付け済み 2026-12-22）: MEMORY.md の feedback-no-full-suite-per-agent 重複行を削除、pending-20261215-probe-bus-and-fde-drift.md を削除（本文が「Safe to delete」）。

## 3. 進め方

B を上から 1 件ずつ fde の spec にし、RED → GREEN で強制する。強制できたものから memory を pointer に縮めるか削除する。
最初の 2 件: (1) 判定不能の作業の merge・push を拒否、(2) push.toml に登録済みの remote への push 許可 Ask を拒否。
