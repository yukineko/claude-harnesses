# テスト仕様書

## 1. この文書について

この文書は、対象リポジトリの仕様(要件と受入基準)と、それぞれを確かめた試験コマンドをまとめたものです。fde というツールが取った記録から機械的に作られています。fde を知らなくても読めるように、用語を下に示します。

- **要件**: 仕様が定める、満たすべき条件です。要件 ID(例: R1)で区別します。
- **受入基準**: 要件を満たしたと判断するための条件です。要件ごとに番号を付けて並べます。
- **失敗確認(RED)**: 修正を入れる前に試験を実行し、期待どおり失敗することを確かめた記録です。
- **合格確認(GREEN)**: 失敗確認の後に同じ試験を実行し、合格することを確かめた記録です。
- **適合済み(PASS)**: 失敗確認を取らず、試験が合格することだけを確かめた記録です。すでに仕様に適合していたものに使います。
- **証跡 ID**: 記載を記録や仕様に結びつける ID です。`EV-<n>` は記録の ID で、n は記録簿の n 番目の記録を指します。`SPEC-<12 桁>` は仕様全体、後ろに要件 ID が付くものはその要件の文、さらに `-A<n>` が付くものは n 番目の受入基準を指します。
- **伏せ字**: 秘密の値や個人のパスを `[REDACTED]` の印や `~` などに置き換えること。既知の形式だけが対象で、完全ではありません。

## 2. 対象

- 対象リポジトリ: `fde-t17`
- 仕様 ID: `fde-t17`
- 仕様 fingerprint (sha256 の全 64 桁): `fe8ca1e574864f43f588cab78da9ac61914525464a11e10fef94c3dd37a47c3d`
- 仕様の証跡 ID: SPEC-fe8ca1e57486

## 3. 試験項目

### R1

- 要件文 (SPEC-fe8ca1e57486-R1): `` `fde begin` と `fde intake` は、解決した target root が linked worktree を 1 つ以上持つ repo の primary 作業ツリーであるとき、何も登録・claim せず exit 1 で拒否する。linked worktree を持たない primary 作業ツリーと linked worktree は従来どおり登録できる。判定不能は exit 2 とする。 ``
- 受入基準:
  1. `` `.git` がディレクトリで `.git/worktrees/` に 1 件以上のエントリがある repo を target に `fde begin --spec S <TARGET>` を実行すると exit 1 になり、stdout/stderr に root のパスが逐語で含まれ、linked worktree を target にするよう促す文言が含まれる。state dir に registration.json と owner.json は作られない。 `` (SPEC-fe8ca1e57486-R1-A1)
  2. ``同じ primary 作業ツリーを cwd にして TARGET を省略した `fde begin --spec S` を実行しても、同じく exit 1 で、同じ内容のメッセージになり、何も登録されない。`` (SPEC-fe8ca1e57486-R1-A2)
  3. ``同じ primary 作業ツリーを target にした `fde intake --task ID --spec S <TARGET>` も exit 1 になる。`backlog next --claim` は呼ばれず（backlog の claim ledger に lease が増えない）、何も登録されない。target を省略した場合も同じ結果になる。`` (SPEC-fe8ca1e57486-R1-A3)
  4. `` `.git` がディレクトリで `.git/worktrees` が無い、または空の一時 repo を target にした `fde begin --spec S` は、従来どおり exit 0 で登録できる。 `` (SPEC-fe8ca1e57486-R1-A4)
  5. ``linked worktree（`.git` が `gitdir:` ファイル）を target にした `fde begin` は従来どおり exit 0 で登録できる。`` (SPEC-fe8ca1e57486-R1-A5)
  6. `` `.git/worktrees` が存在するが読めない状態（権限 000 など）で `fde begin` と `fde intake` を実行すると exit 2 になり、何も登録・claim されない。 `` (SPEC-fe8ca1e57486-R1-A6)
  7. `` `.git/worktrees` の直下にディレクトリ以外のエントリ（通常ファイル・壊れた symlink）がある場合も exit 2 で何も登録・claim されない。prune 前の古いエントリ（指す worktree が消えたディレクトリ）は 1 件と数えて拒否（exit 1）する。 `` (SPEC-fe8ca1e57486-R1-A7)
  8. ``判定は intake では backlog の claim より前に行う（`fde intake` の拒否時に claim ledger が変化しないことで検査する）。begin では登録より前に行う。`` (SPEC-fe8ca1e57486-R1-A8)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t17_r1_primary_tree_refused` (失敗確認 EV-1 / 合格確認 EV-4)

### R2

- 要件文 (SPEC-fe8ca1e57486-R2): ``intake 済みで未批准かつ証跡ゼロの target への `fde begin --spec NEW` は、spec を NEW に差し替えて exit 0 で終える。批准済み、または証跡が 1 件以上ある intake 済み target への begin は従来どおり exit 1 で何も変えない。証跡の有無が判定できないときは exit 2。``
- 受入基準:
  1. `` `fde intake --task ID --spec OLD` で登録した未批准・証跡ゼロの target に `fde begin --spec NEW` を実行すると exit 0 になり、registration.json の spec が NEW の正規パスになる。 `` (SPEC-fe8ca1e57486-R2-A1)
  2. ``上の差し替え後も intake.json が残っており（task・hashkey・session が実行前と同一）、`fde intake done` が従来どおり実行できる。`` (SPEC-fe8ca1e57486-R2-A2)
  3. ``上の差し替え後の `fde status` は NEW の spec について未批准を示す。`` (SPEC-fe8ca1e57486-R2-A3)
  4. ``批准済みの intake 済み target への `fde begin --spec NEW` は exit 1 で、registration.json・ratification.json・intake.json が実行前とバイト一致する。`` (SPEC-fe8ca1e57486-R2-A4)
  5. ``証跡が 1 件以上ある（evidence.json の records が 1 件以上）未批准の intake 済み target への `fde begin --spec NEW` は exit 1 で、state dir が実行前とバイト一致する。`` (SPEC-fe8ca1e57486-R2-A5)
  6. ``evidence.json が存在するがパースできない intake 済み target への `fde begin --spec NEW` は exit 2 で、何も変更されない。`` (SPEC-fe8ca1e57486-R2-A6)
  7. `intake.json の session と異なるセッション（CLAUDE_CODE_SESSION_ID が別）からの差し替え begin は exit 1 で、state dir が実行前とバイト一致する。同じセッションからの差し替えでは owner.json の session は変わらない。intake.json の session が読めないときは exit 2。` (SPEC-fe8ca1e57486-R2-A7)
  8. ``（回帰の確認であり、この要件の RED は上の項目で取る）未批准の target が登録されている状態で、fde gate は Bash 呼び出し `fde begin --spec <SPEC> <TARGET>` の単独呼び出しを allow する。`` (SPEC-fe8ca1e57486-R2-A8)
  9. ``既存の tests/stage3_p8_intake.rs:136-143（intake 直後の 2 回目の begin が非 0 であることを登録の証拠にする assert）は本要件と矛盾するので、意図的な仕様変更として「`fde status` が登録済み・未批准を示す」検査に置き換える。`` (SPEC-fe8ca1e57486-R2-A9)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t17_r2_begin_replaces_intake_spec --test stage3_p8_intake` (失敗確認 EV-2 / 合格確認 EV-6)

### R3

- 要件文 (SPEC-fe8ca1e57486-R3): ``backlog に `next --claim --id <ID>` を追加し、`fde intake --task ID` はこれを使って指定した候補だけを claim して登録する。キュー先頭に別のタスクがあっても、そのタスクは claim しない。``
- 受入基準:
  1. ``pending で他セッションの lease が無い ID を指定した `backlog next --claim --id X` は exit 0 で X の JSON だけを出し、claim ledger に増える lease は X の 1 件だけになる。キュー先頭が別タスクでも同じ結果になる。`` (SPEC-fe8ca1e57486-R3-A1)
  2. ``X が pending でない（done / failed / cancelled）、他セッションの lease 中、存在しない、スコープ外のいずれかの場合、`backlog next --claim --id X` は非 0 で終わり、理由を出力する。このとき claim ledger に lease は 1 件も増えない。`` (SPEC-fe8ca1e57486-R3-A2)
  3. `` `backlog next --id X` を --claim 無しで実行すると X を読むだけで、claim ledger も tasks.toml も変化しない。 `` (SPEC-fe8ca1e57486-R3-A3)
  4. ``キュー先頭が優先度の高い別タスク H で、指定 ID が X（pending）のとき、`fde intake --task X --spec S <TARGET>` は exit 0 になり、intake.json の task が X になる。H の lease は作られず H は pending のまま残る。`` (SPEC-fe8ca1e57486-R3-A4)
  5. ``指定 ID が claim できないとき、`fde intake --task X` は exit 1 で、何も登録されず、どのタスクも claim されない。`` (SPEC-fe8ca1e57486-R3-A5)
  6. ``intake.rs は `backlog next --claim`（--id なし）を呼ばず、`backlog next --claim --id <ID>` を呼ぶ。`` (SPEC-fe8ca1e57486-R3-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p backlog --test t17_next_claim_by_id && cargo test -p fde --test t17_r3_intake_claims_by_id` (失敗確認 EV-3 / 合格確認 EV-5)
