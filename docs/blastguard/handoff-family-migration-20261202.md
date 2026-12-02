# blastguard 宣言ルール移行 — 引き継ぎ（2026-12-02 セッション 7177fd2a 終了時点）

次のセッションはこのファイルから再開する。数字・状態は下の測定点のもの。再開時は測り直すこと。

- 測定点: main `e2f54e6dd`（origin/main と同じ）、blastguard 0.2.1212（rollout 済み、`--canary`）
- 全体の母集団と完了条件: [`docs/specs/blastguard-family-catalog.md`](../specs/blastguard-family-catalog.md)
- 移行の仕様: [`docs/specs/blastguard-declarative-rules.md`](../specs/blastguard-declarative-rules.md)

## 現在地

| 区分 | 数 |
|---|---|
| 移行済み family | 18（今回 C1 Privilege / C2 GitEnvRange を追加） |
| 未移行 | 10（C3〜C12） |
| 移行済み family 内の残り | R1（53 箇所）、R2（1 箇所） |
| 未分類 | U（5 箇所） |

全移行（「判定は全部ルール」）の完了は、C3〜C12・R1・R2・U がすべて 0 になったとき。最終切替（NotCovered→Ask）はその後。

## 次にやること（優先順）

1. **C1 / C2 の敵対的レビュー（未実施）**。opus の read-only reviewer（`reviewgate:reviewgate-typing` など。general-purpose は modelguard が sonnet を強制する）に、`git show e2f54e6dd^2` 系の差分を渡す。
2. **旧コードから持ち越した穴**: C2 の分は c02c1e07 として起票済み（下記）。C1 の「`git_subcommand_index` が None なら非該当」は再現しなかった（下記）。
3. **次の family**。小さいものから: C10 DestructiveDevice（4 箇所）、C11 SystemHarmMark（2 箇所）。C6 StdinProgram は今日の修正で判定の中身が固まったので候補。C3 VarExpansionBan は d83ff7b3（heredoc の扱い）と絡むので後。
4. **一覧の機械検査（未着手）**: engine を通らずに Decision を作る箇所が catalog のどれかに属することをテストで検査し、新規は失敗させる。その後 C3〜C12・R1・R2・U を 1 件ずつ backlog に起票する。

## 再現しなかった発見（起票していない）

稼働中の 0.2.1212 の hook binary に入力を流して確かめた（scratchpad の b11 / b12 / b13、2026-12-02）。

- 引用符の中の文章の「. 」の直後にパスが来ると `.`（source）と誤認される件: 当時の notes の文面と、似た文面 6 件はすべて allow だった。再現できる入力が見つかれば起票する。
- C1 で `git_subcommand_index` が None なら非該当になる件: `git -c k=v` / `-C` / `--git-dir` / `--work-tree` / `--` を前に付けた worktree repair・config core.worktree / core.bare は、すべて deny だった。`src/detect/git.rs:28-30` によれば、None になるのはサブコマンドが無いとき（`git` だけ、またはグローバルオプションだけ）に限られる。

## 起票済み（今日）

- cb3f42a0 p1: 正体のわからないラッパーを挟んだ `cat x | foo python` が Allow（RED: `tests/unknown_wrapper_stdin_program_red_20261202.rs`。Allow でないことだけを固定している）
- c02c1e07 p1: C2 で home が不明なとき、`~/` の値と `. ~/FILE` から事実が出ない（fail-open。RED: `tests/git_env_range_home_unknown_red_20261202.rs`、facts 層。HOME を外した hook では判定が変わらず観測できなかった）

- a5520049 p1: ssh / docker exec -i / kubectl exec -i / at に stdin で program を流す形が Allow
- 1f502d8c p1: shutdown / reboot / poweroff / halt / systemctl reboot が Allow
- 7141fb2b p1: 自分の worktree の `.git/worktrees/<own>/index.lock` の rm が main-tree ルールで Deny（人間しか解除できない）
- d83ff7b3 p1: quoted heredoc でファイルにデータを書くだけで止められる

## family 移行の手順（今日の実績）

1. family ごとに worktree を切る（`mig-<id>-<name>`）。`tdd trust` / `donegate trust` を打つ。
2. 実装しない agent が「誰が判定するか」の RED テストを書く（ひな形: `tests/privilege_rules_migrated_red_20261202.rs`、`tests/git_env_range_rules_migrated_red_20261202.rs`）。main で `--include-ignored` を回して RED を観測する。
3. 実装 agent（condukt-worker、sonnet）。形は `git show 576b6955a`（Protected）と今回の C1/C2 を参照。
4. **`rules/*.toml` は保護パス**で subagent からは書けない（Ask→subagent では Deny）。agent に scratchpad へ `<name>.toml.draft` を書かせ、main が中身（allow ルールの有無）を読んでから `cp` で置く（人間の承認が出る）。
5. 判定が変わらないことの確認:
   - 関連する既存テストを前後で回し、テスト単位で突き合わせる。
   - `/private/tmp` に書く既存テスト（rework_5ab1661f、verifier_5c848034_*、verifier_badf720d_* など 16 本）はこの環境では落ちるので根拠にならない。代わりに移行前の稼働 binary と移行後の binary に同じ入力を流して突き合わせる（今日の結果: C2 32 入力で判定一致、理由文の変化 1 件）。
   - 変数展開を含む入力は shellexp が先に Deny にするので、family の判定確認には静的な値の入力を使う。
6. 統合用 worktree で merge。`ruleengine/mod.rs` の衝突は基本的に両方残す。ただし match の腕で `}` を共有している箇所と、評価関数が混ざる箇所は手で直す。catalog の数字を数え直す。version を上げる。
7. main へ merge → push（pre-push の spec-doc ゲートが新規 src ファイルの `.specguard/spec-docs.toml` 登録を要求する）→ `scripts/rollout-plugins.sh --plugin blastguard --canary`。

## 環境の注意

- subagent の作業中の worktree に `cd` したままターンを終えると、donegate がその作りかけのコードで落ちる。確認は `git -C` / 絶対パスで行う。
- テストを回している最中に同じ target で `cargo build` すると、binary が差し替わってテストが「binary が見つからない」で落ちる。
- テストファイルをまとめて回すと、時間上限のあるテスト（`depth_limit_fail_open` など）や `cd_and_chain_equivalence::c3_repo_absolute_form_allow` が負荷で落ちることがある。単独で回して確かめる（ユーザー裁定 2026-12-02: 負荷由来なら追わない）。
