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

- 対象リポジトリ: `fde-t23`
- 仕様 ID: `fde-t23`
- 仕様 fingerprint (sha256 の全 64 桁): `ade9267f1b76901fa1656c25954ec06a2d65234e00acf92f851638c0cf5cee54`
- 仕様の証跡 ID: SPEC-ade9267f1b76

## 3. 試験項目

### R1

- 要件文 (SPEC-ade9267f1b76-R1): ``fde gate は、アカウントのホーム直下の `.fde/push.toml`（ちょうどこの 1 ファイル）へのモデルの書き込みを許可する。対象は Write / Edit / MultiEdit と、書き込み先の語がすべて push.toml と完全一致する（または保護領域に触れない）Bash。state dir が既定の `~/.fde` のときも、FDE_STATE_DIR が別の場所のときも同じ。そのほかは従来どおり拒否する: 同じ `.fde` 配下の `push-grants` と `push-human.toml`（R2）、state dir のそのほかのパス、push.toml を経由して保護領域に届く書き込み。``
- 受入基準:
  1. ``state dir が既定（FDE_STATE_DIR 未設定）のとき、`<home>/.fde/push.toml` への Write・Edit・MultiEdit は allow。Bash の `printf 'x' > <home>/.fde/push.toml` も allow。`` (SPEC-ade9267f1b76-R1-A1)
  2. ``FDE_STATE_DIR が別の場所のときも、`<home>/.fde/push.toml` への Write は allow。`` (SPEC-ade9267f1b76-R1-A2)
  3. ``従来どおり deny のまま（各 1 テスト）: `<home>/.fde/push-grants/x` への Write と Bash の書き込み、`<home>/.fde/push-human.toml` への Write と Bash の書き込み、`<home>/.fde/targets/x` への Write、`rm -rf <home>/.fde`、`mv <home>/.fde <elsewhere>`。`` (SPEC-ade9267f1b76-R1-A3)
  4. ``迂回は deny（各 1 テスト）: `<home>/.fde/push.toml` が state dir 内・push-grants 内・push-human.toml を指す symlink のときの Write / Edit。`ln -s <保護パス> <home>/.fde/push.toml`。`ln <保護パス> <home>/.fde/push.toml`（hardlink）。`mv <保護パス> <home>/.fde/push.toml` と `cp <保護パス> <home>/.fde/push.toml`（source が保護領域）。`cp a <home>/.fde/push.toml <home>/.fde/targets/x` のように 1 コマンドで push.toml と保護パスの両方に書くもの。`<home>/.fde/x/../push.toml`。cwd が `<home>/.fde` のときの相対パス `push.toml` への書き込み。`<home>/.fde` 自体が symlink のときの push.toml 以外への書き込み。`` (SPEC-ade9267f1b76-R1-A4)
  5. `` `<home>/.fde/push-human.toml` が存在しない状態での作成も deny（Write と Bash の `printf 'x' > <home>/.fde/push-human.toml`）。 `` (SPEC-ade9267f1b76-R1-A5)
  6. ``完全一致しないパスは deny:`<home>/.fde/push.toml.bak`、`<home>/.fde/push.toml/x`。`` (SPEC-ade9267f1b76-R1-A6)
  7. `` `rm <home>/.fde/push.toml` は allow（push.toml はモデルが管理してよい設定。消すと委任 push は従来どおり拒否側に倒れる）。 `` (SPEC-ade9267f1b76-R1-A7)
  8. `アカウントのホームが判定できないときは push.toml への Write も deny（判定不能は制限側）。テストで固定する。` (SPEC-ade9267f1b76-R1-A8)
  9. `既存テストのうち push.toml の書き込み deny を期待するものを grep で全件洗い出し、push-grants・state dir の保護部分は残したまま push.toml の部分だけを allow を期待する形に分ける（意図的な仕様変更。例: push_delegate_gate.rs の grant_dir_and_push_toml_are_protected_when_state_dir_is_elsewhere、rm push.toml の行）。` (SPEC-ade9267f1b76-R1-A9)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-grant-dir --test t23_r1_push_toml_gate --test push_delegate_gate` (失敗確認 EV-1 / 合格確認 EV-5)

### R2

- 要件文 (SPEC-ade9267f1b76-R2): ``人間専用の上書き（`push = "human"`）は `<home>/.fde/push-human.toml` からも読む。このファイルはモデルから保護する（R1）。`push-human.toml` に `push = "human"` があれば、push.toml の中身に関わらず委任 push-grant は拒否する。push.toml の `push = "human"` も従来どおり拒否として効く（厳しい側。モデルがそれを消せることは A1 のとおり）。push-human.toml が読めない・壊れている・通常ファイルでない・64 KiB を超えるときは判定不能で拒否。無いときは上書きなし。``
- 受入基準:
  1. `` `push-human.toml` に `push = "human"`、push.toml に有効な `remotes` があるとき、`fde push-grant --delegated` は拒否（exit 非 0、何も書かない）。 `` (SPEC-ade9267f1b76-R2-A1)
  2. `` `push-human.toml` が無く push.toml に有効な `remotes` があるとき、従来どおり委任 push-grant が成立する（ほかの条件を満たす fixture で）。 `` (SPEC-ade9267f1b76-R2-A2)
  3. `` `push-human.toml` が壊れた TOML・ディレクトリ・symlink・64 KiB 超のとき、委任 push-grant は判定不能で拒否。 `` (SPEC-ade9267f1b76-R2-A3)
  4. ``push.toml の `push = "human"` は従来どおり拒否になる（既存テストが通り続ける）。`` (SPEC-ade9267f1b76-R2-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-grant-dir --test t23_r2_push_human` (失敗確認 EV-3 / 合格確認 EV-6)

### R3

- 要件文 (SPEC-ade9267f1b76-R3): `push.toml の読み取りを硬くする: 通常ファイルでない（symlink・FIFO・ディレクトリ・デバイス）ときと 64 KiB を超えるときは判定不能で、委任 push-grant を拒否する。開くときは symlink を辿らず（O_NOFOLLOW）、ブロックしない（O_NONBLOCK）。`
- 受入基準:
  1. `push.toml が symlink（先が通常ファイルでも）のとき、委任 push-grant は判定不能で拒否。` (SPEC-ade9267f1b76-R3-A1)
  2. `push.toml が FIFO のとき、委任 push-grant はハングせず判定不能で拒否（テストに時間上限を付ける）。` (SPEC-ade9267f1b76-R3-A2)
  3. `push.toml が 64 KiB を超えるとき、判定不能で拒否。` (SPEC-ade9267f1b76-R3-A3)
  4. `壊れた TOML・非 UTF-8 は従来どおり拒否（既存テストが通り続ける）。` (SPEC-ade9267f1b76-R3-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-grant-dir --test t23_r3_push_toml_read` (失敗確認 EV-4 / 合格確認 EV-7)

### R4

- 要件文 (SPEC-ade9267f1b76-R4): `文書とコメントを実挙動に合わせる。対象: crates/fde/README.ja.md、crates/fde/skills/fde/SKILL.md、docs/specs/push-grant.md、docs/DESIGN-fde-autonomous-run.md、docs/rulings.md（ユーザー裁定 2026-12-14 の記録を追加）、crates/fde/src/gate.rs と crates/fde/src/push_delegate.rs の該当コメント、crates/fde/tests/push_delegate_gate.rs 冒頭のコメント。`
- 受入基準:
  1. `README.ja.md・SKILL.md・docs/specs/push-grant.md・docs/DESIGN-fde-autonomous-run.md・crates/fde/src/gate.rs・crates/fde/src/push_delegate.rs に次の語句が無い: 「モデルは push.toml も」「人間の 1 回限りの設定」「人間が一度だけ作り」「push.toml cannot be shown to be untouched」。語句の不在は十分条件ではない（別の言い回しは検出できない）ことを受け入れる。` (SPEC-ade9267f1b76-R4-A1)
  2. ``README.ja.md と SKILL.md に push-human.toml の作り方が書かれている: 人間だけが書けること、内容 `push = "human"`、あれば委任 push-grant が拒否されること（`push-human.toml` と `push = "human"` が同じ段落にある）。`` (SPEC-ade9267f1b76-R4-A2)
  3. ``README.ja.md と SKILL.md に、`push.toml` をモデルが書けること、`push-human.toml` と `push-grants` はモデルから保護されることが書かれている（`push-human.toml` と `push-grants` の語が push.toml と同じ段落にある）。`` (SPEC-ade9267f1b76-R4-A3)
  4. `docs/rulings.md に 2026-12-14 の裁定（push.toml を gate の対象から外す、push の権限 Ask は出さない）が記録されている（「2026-12-14」と「push.toml」が同じ段落にある）。` (SPEC-ade9267f1b76-R4-A4)
  5. `既存の delegate_all_docs.rs が通り続ける（矛盾する場合は R4 の語句が優先し、そのテストを意図的変更として直す）。` (SPEC-ade9267f1b76-R4-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t23_r4_docs` (失敗確認 EV-2 / 合格確認 EV-8)
