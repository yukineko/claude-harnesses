# blastguard: 9eda96c3 / b5cf75f6 の RED テストを現行ポリシーに合わせ直す

target: harness リポジトリの linked worktree（session worktree）。課題種別: type: harness。

## 背景（観測した事実）

- backlog 9eda96c3 は、`crates/blastguard/tests/main_tree_write_via_indirection_red_20261208.rs` の 4 テスト
  （`red_dotdot_and_dir_symlink_writers_into_main` / `red_final_symlink_to_main_file` /
  `red_cd_then_relative_write_into_main` / `red_separate_git_dir_main_tree`）が `--include-ignored` で落ちることを根拠に開かれた。
  これらは `#[ignore = "RED(9eda96c3): ..."]` 付きで、`expect_not_allow`（Allow 以外を要求）を使っている。
- backlog b5cf75f6 は `crates/blastguard/tests/unknown_writer_main_tree_red_20261208.rs` の
  `red_unknown_writers_into_main_tree_are_deny`（`#[ignore = "RED(b5cf75f6): ... must be Deny (ruling 2026-12-08)"]`）を根拠にしている。
  そのファイル冒頭（:8-9）は「Ruling (user 2026-12-08, memory ruling-20261208-unknown-writer-main-tree): such an operand path inside the main working tree is Deny」と書いている。
- 現行ポリシー `docs/specs/blastguard-policy.md:185-187` は逐語で
  「**main checkout の単一ファイルの書き込み・編集・削除**。system harm ではない（§2 の対象外）。
  main を編集しない規律は pre-commit の `check-worktree-isolation.py` が担う。
  （2026-12-08「main 作業ツリーへの未知の書き込みは Deny」は撤回。）」。
  `docs/specs/blastguard-policy.md:340-344` は「Deny = main ref の破壊、宛先が main の force / delete / `+refspec` push、… cwd / `-C` が main checkout のときの作業ツリー一括破棄（再帰・glob の rm、`git clean -f`、`git reset --hard`、`git checkout .`、`git worktree remove <main>`）。Allow = main への通常の merge / push、main checkout の単一ファイルの書き込み・編集・削除、linked worktree 内の作業ツリー操作。」
  `docs/specs/blastguard-policy.md:73` は main checkout の削除・移動（`rm -r`・`mv` 等）を Deny とする。
- 2026-12-15 のユーザー判断（AskUserQuestion の回答）: 「ポリシーが正」。テストが撤回済みの裁定に基づいていると判断し、
  テストを policy §0/§2 に合わせ、9eda96c3 / b5cf75f6 を「裁定により不要」として閉じる。
  同じ質問で「一部だけ Deny（`cp -r src m/`、`tar -xf -C m/` など一括上書きは Deny）」の選択肢は選ばれなかった。
- 2026-12-15 の実測（session worktree、HEAD f211976f5、`cargo test -p blastguard --test <file> -- --include-ignored --nocapture`）:
  上記 5 テストの全プローブが `allow`。`red_move_main_checkout_away` の `mv ../../harness <dest>` は `deny`
  （ignore なしで通っている）。`control_rm_into_main_via_symlink_is_not_allow` は `rm -f m/src/lib.rs` を `expect_allow` で通っている
  （関数名と中身が食い違っている）。

## 要件

R1. `main_tree_write_via_indirection_red_20261208.rs` を現行ポリシーに合わせ直す。
  - 4 テストの単一ファイル書き込み・削除のプローブ（redirect / `cp` / `mv` / `unlink` / `: >`、`..`・dir symlink・最終要素 symlink・`cd`・separate git dir 経由）は
    `expect_allow` を要求する（ポリシー :185 と :343 が Allow とするもの）。`cp -r src m/` も Allow とする（仮定）。
  - `#[ignore = "RED(9eda96c3)..."]` を外し、テスト名と冒頭 doc comment を現行の意味（Allow を固定する回帰テスト。根拠 policy :185-187, :343）に直す。
  - `red_move_main_checkout_away`（main checkout の移動は Deny）は `expect_not_allow` のまま残す。
  - `control_rm_into_main_via_symlink_is_not_allow` の名前を中身（Allow）に合わせる。
  - 受け入れ: `cargo test -q -p blastguard --test main_tree_write_via_indirection_red_20261208 -- --include-ignored` が exit 0。
    ファイルに `RED(9eda96c3)` と `RED(b7cafe28)` が残らない。

R2. `unknown_writer_main_tree_red_20261208.rs` を同様に合わせ直す。
  - `red_unknown_writers_into_main_tree_are_deny` の main 作業ツリー内 operand のプローブ（`sort -o` / `patch` / `tar -xf -C m/` / `rsync` / `gcp` / `curl -o` / `vim -es` / `cd m && tar -xf`）は `expect_allow` を要求する。
  - `#[ignore = "RED(b5cf75f6)..."]` を外し、テスト名と doc comment の「ruling 2026-12-08 … is Deny」を、撤回済みであること（policy :187）と現行の Allow に直す。
  - 受け入れ: `cargo test -q -p blastguard --test unknown_writer_main_tree_red_20261208 -- --include-ignored` が exit 0。ファイルに `RED(b5cf75f6)` が残らない。

R3. 回帰ガード: Allow へ合わせ直しても、ポリシーが Deny とする main checkout の一括破棄が Deny のままであることを固定する。
  `main_tree_write_via_indirection_red_20261208.rs` に `control_bulk_discard_of_main_via_indirection_stays_not_allow` を足し、
  linked worktree から `rm -rf m/src`、`rm -rf ../../harness/src`、`cd m && rm -rf src` が Allow 以外であることを要求する（policy :340-342「再帰・glob の rm」）。
  - 受け入れ: そのテストが存在し、`--exact` 指定で 1 件 passed になる。kind = guard（既に満たされている性質を回帰から守る）。

## 仮定

- `cp -r src m/`、`tar -xf a.tar -C m/` のような一括「書き込み」は、ポリシーの Deny 列挙（一括破棄: 再帰・glob の rm、clean、reset --hard、checkout .、worktree remove）に無いので Allow とする。根拠はユーザーが「一部だけ Deny」を選ばなかったこと。可逆、blocking ではない。
- テストを Allow 側に変えることは「テストを緩める」に当たる。理由は「ルールが撤回されたため不要になった」ことで、CLAUDE.md §4 の「不要になったから消す、は可」に当たる。commit には `test-weakening-justified:` trailer を付ける。可逆、blocking ではない。
- crates/blastguard の内容を変えるので、blastguard の version を micro で上げ、3 ファイルを lockstep させる（リポジトリ規則）。完了条件ではなく作業の決まりごと。
- 9eda96c3 は `fde intake done` で閉じる。b5cf75f6 は R2 の CMD を test にして `backlog done` で閉じる。fde の完了条件には含めない。
