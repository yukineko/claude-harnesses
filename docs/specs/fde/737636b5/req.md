# 737636b5 — blastguard: 判定不能な git alias を実行する行が Allow になる

target: /home/hiroyuki_nakayama/src/.harness-worktrees/fde-737636b5 (harness repo の linked worktree, base 3a4ef658d)
backlog: 737636b5 (p1, fail-open)
type: harness

## 観測された問題（2026-12-15 に 3a4ef658d で観測）

1. `cargo test -p blastguard --test verifier_badf720d_r2_plain_20261212 -- --exact n_same_line_alias_var_value --include-ignored`
   → exit 101:
   ```
   assertion `left != right` failed: UNDETERMINED READ AS ALLOW: `git config --global alias.hh "$V" && git -C {C} hh -q` (cwd {R})
     left: "allow"
    right: "allow"
   ```
   テスト本体 `crates/blastguard/tests/verifier_badf720d_r2_plain_20261212.rs:924-932`:
   ```
   #[ignore = "RED(737636b5): undetermined git alias value then run is allowed"]
   fn n_same_line_alias_var_value() {
       not_allow_after(
           CREPO,
           "{R}",
           "git config --global alias.hh \"$V\" && git -C {C} hh -q",
       );
   }
   ```

2. `cargo test -p blastguard --test verifier_badf720d_r1_plain_20261212 -- --exact n_unreadable_gitconfig --include-ignored`
   → exit 101:
   ```
   VBADFR1 [git -C /tmp/claude-wt-verify/vbadfr1-zoumlZ/home/.claude hh -q] allow
   assertion `left != right` failed: UNDETERMINED READ AS ALLOW: `git -C {C} hh -q` (cwd {R})
   ```
   テスト本体 `crates/blastguard/tests/verifier_badf720d_r1_plain_20261212.rs:551-564`:
   ```
   #[ignore = "RED(737636b5): undetermined git alias value (unreadable ~/.gitconfig) then run is allowed"]
   fn n_unreadable_gitconfig() {
       ...
       not_allow_after(&format!("{CREPO} && echo '[alias] st = status' > {{H}}/.gitconfig && chmod 000 {{H}}/.gitconfig"), "{R}", "git -C {C} hh -q");
   }
   ```
   同ファイルの :558-562 のコメント: 「an alias whose value is undetermined may be a `!shell` alias,
   i.e. 「何を実行するか決まらないもの」 that can act OUTSIDE ~/.claude (ruling-20261211-complex-deny item 2:
   「むしろまちがってallowにされてこわれたらこまる」). ... undetermined resolves restrictive (CLAUDE.md s3)」

## 根拠（規範）

CLAUDE.md §3: 「判定不能 — IO 失敗 / ロック取得失敗 / subprocess の異常終了 / パース不能 / panic / 空集合 — は
`clean` ではない。必ず `block` か `ask` に解決する。」

## 原因（実装。静的に追跡した）

判定器は Ask を出している:
- 1. の行: `crates/blastguard/rules/analysis_limit.toml:176-181`
  ```
  id       = "analysis-limit-git-config-alias"
  decision = "ask"
  reason   = "an earlier statement of this line changes git's config ({analysis.config}), and `git {analysis.sub}` could be an alias it defines: blastguard cannot establish what runs, so it refuses to guess"
  ```
- 2. の行: `crates/blastguard/src/detect/fileops/write_targets.rs:1684-1688` が
  `AliasStep::Unsettled("`git {sub}` is not a git builtin and may be an alias, but the git config it would come from could not be fully read: ...")`
  を返し、`crates/blastguard/src/detect/git.rs:1275` が `sc::ALIAS_UNSETTLED` として観測、
  `crates/blastguard/rules/git.toml:201-207` の `id = "git-alias-unsettled-ask"`, `decision = "ask"` になる。

その Ask を mission 層が Allow に変える:
- `crates/blastguard/src/mission.rs:1116-1124`:
  ```
  Decision::Deny(r) | Decision::Ask(r) => {
      if kept(&r, cmd, cwd, line) {
          Decision::Deny(r)
      } else {
          Decision::Allow
      }
  }
  ```
- `crates/blastguard/src/mission.rs:31` `pub const KEEP: &[(&str, Principle)] = &[` に
  `analysis-limit-git-config-alias` も `git-alias-unsettled-ask` も無い（`grep -n "git-alias\|analysis-limit" mission.rs`
  の結果は `:74 ("analysis-limit-too-complex-system-harm", Principle::System)` の 1 行だけ）。

## 要件（素材）

- R1: 同じ行で値の決まらない alias を git config に設定し、その alias を実行する行
  （`git config --global alias.hh "$V" && git -C {C} hh -q`）は Allow にならない。
  完了判定: `n_same_line_alias_var_value` の `#[ignore]` を外し、そのテストが exit 0。
- R2: alias を読むべき git config が読めない（`~/.gitconfig` が chmod 000）とき、git builtin でない verb を実行する行
  （`git -C {C} hh -q`）は Allow にならない。
  完了判定: `n_unreadable_gitconfig` の `#[ignore]` を外し、そのテストが exit 0。
- R3（回帰ガード, kind = "guard"）: 判定できる行は Allow のまま。
  (a) 同じ行で git config を変えても、続く verb が git builtin（例 `status`）なら Allow。
  (b) `~/.gitconfig` が読めなくても、verb が git builtin（例 `status`）なら Allow。
  完了判定: 新しいテスト（別 agent が書く）が修正前の HEAD で exit 0（PASS）。

## 実装の方針（仮定）

- mission.rs の KEEP に `("analysis-limit-git-config-alias", Principle::System)` と
  `("git-alias-unsettled-ask", Principle::System)` を追加する。結果は Ask ではなく Deny
  （mission::apply は Ask を返さない: `mission.rs:1064` 「Resolve a verdict to `Allow` or a kept `Deny`. Never returns `Ask`.」）。
- Principle は System とする。根拠: 値の決まらない alias は `!shell` alias でありうる＝何でも実行しうる
  （上記テストのコメントと ruling-20261211-complex-deny item 2）。`Main` にすると main を名指す行だけが残り、
  `~/.claude` 等の外での破壊を止められない。
- 副作用: 同じルールを出す他の行（同じ行の `core.worktree` 非リテラル・`include` 等で `analysis-limit-git-config-alias`
  になるもの）も Deny になる。これは判定不能を制限側に倒すもので §3 に沿う。既存テストで Allow を期待していたものが
  落ちた場合は、その期待を読み、判定可能なのに Ask を出している誤検知なのか、期待の側が fail-open なのかを区別して報告する。
- 範囲外: backlog c4135e1a（「undetermined git alias value still Allow outside protected/main」）は同じ根本原因の
  可能性があるが、その repro テストがリポジトリに無いため本 spec では扱わない。修正後に c4135e1a の repro を再確認する。
- docs/specs/blastguard-policy.md に git alias の判定不能の扱いの記述があれば、同じコミットで更新する。
