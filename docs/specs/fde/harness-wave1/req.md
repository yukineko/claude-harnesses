# harness 波 1（client-delivery）— 共通部品の最小版

出典: docs/DESIGN-client-delivery.md 波 1（:67-69）と裁定 R1〜R4（:28-31）。
範囲: harness-core に共通部品を作り、C1 は blastguard 1 か所に配線するまで。各 plugin の置き場の移行・
プロファイルの blastguard への配線は波 2 以降（範囲外）。

## R1 — F1 スコープ解決 `(user, repo)`

根拠:
- docs/DESIGN-client-delivery.md:67「各 hook 呼び出しで `(user, repo)` を決定論的に解決する共通部品（harness-core）。state・evidence・ログ・ポリシーの置き場をこれで分ける。」
- docs/DESIGN-client-delivery.md:45「スコープの解決不能（user が決まらない・repo root が決まらない・プロファイルが読めない／パース不能）は **Deny 側**」
- 現状: crates/harness-core/src/projkey.rs:51 `repo_root` は「falls back to `cwd` if none.」で解決不能を表現できない。
  crates/harness-core/src/projkey.rs:103 `main_worktree_root(cwd) -> Determination<PathBuf>` は解決不能を Undetermined で返す。
- user を識別するコードは harness-core に無い（調査 subagent の grep 結果。推測ではなく観測）。

要件:
- harness-core に `scope` モジュールを新設し、`resolve(cwd) -> Determination<Scope>` を提供する。
  `Scope` は `user: UserId` と `repo: RepoKey` を持つ。
- repo は `main_worktree_root` を基準にする（同じ repo の linked worktree から呼んでも同じ RepoKey）。
- git work tree の外・main worktree が解決できない・user が解決できない場合は `Undetermined`（空や既定値に潰さない）。
- `Scope` から置き場を作る `scoped_dir(base: &Path, scope: &Scope) -> PathBuf`（`<base>/<user>/<repo-key>`）を提供する。
  異なる user または異なる repo は異なるディレクトリになる。
- テストで user を差し替えられるよう、user を引数で受ける `resolve_with(user_source, cwd)` を公開する。

仮定:
- user の識別は **OS の実ユーザ ID（uid）** とする（`/proc/self/status` の `Uid:` 行の実 uid。Linux のみ。読めない・パース不能は Undetermined）。
  根拠: docs/DESIGN-client-delivery.md:47「user の識別方法（OS ユーザ / 明示設定ファイル / Claude アカウント）は F1 の設計時に決める（要ユーザー判断）」。可逆（関数 1 つの差し替え）。blocking=false。
- macOS 対応は本 spec の範囲外（ruling 2026-12-11: macOS 特有のものは Mac で扱う）。macOS では Undetermined を返す。可逆。blocking=false。

受け入れ基準:
- 同じ repo の main worktree と linked worktree から `resolve` すると同じ `RepoKey`。
- git work tree の外の一時ディレクトリでは `Undetermined`。
- user source が失敗を返すと `Undetermined`。
- `scoped_dir` は user が違えば違うパス、repo が違えば違うパスを返す。

## R2 — C1 usage ログに verdict を記録

根拠:
- docs/DESIGN-client-delivery.md:68「usage ログに verdict（allow / deny / block / ask、gate 名、rule id）を記録（R2）。harness-core の共通入口で入れる。」
- crates/harness-core/src/usage_log.rs:89-106 `Outcome` は `Allow, Block, Panic, NotApplicable, Invoked` のみ（deny / ask が無い）。
- crates/harness-core/src/usage_log.rs:232-241 `Event` は `kind, name, sub, outcome, session` のみ（rule id が無い）。
- blastguard は usage_log を通らない（crates/blastguard/src に usage_log の参照なし。判定は crates/blastguard/src/main.rs:132 `run_verdict_guarded`、rule id は crates/blastguard/src/rule_id.rs:41 `rule_id(reason)`）。

要件:
- `Outcome` に `Deny` と `Ask` を追加する（JSON では `"deny"` / `"ask"`）。
- `Event` に任意の `rule: Option<Token>` を追加し、`record_verdict(kind, name, outcome, rule: Option<&str>)` を公開する。
  rule が Token の形に合わない場合はその行を書かずに Err を返す（黙って rule を落とさない）。
- blastguard が Deny / Ask を出す経路で、gate 名 `blastguard`・outcome・rule id を `record_verdict` で記録する。
  Allow は記録しない（blocklog と同じ。量の都合）。

仮定:
- 「共通入口で入れる」は、入口のシグネチャ変更（全 gate の body を verdict 返却に変える）ではなく、gate 側から呼ぶ API の追加とし、
  本 spec では blastguard だけに配線する。根拠: crates/harness-core/src/gate/run.rs のコメント「The verdict is printed by the body itself and is not observed here」。可逆。blocking=false。

受け入れ基準:
- `record_verdict(.., Outcome::Deny, Some("rm.root"))` で `HARNESS_USAGE_DIR` の当日 JSONL に `"outcome":"deny"` と `"rule":"rm.root"` を含む 1 行が書かれる。
- 不正な rule（空白を含む等）では Err が返り、行は書かれない。
- blastguard の PreToolUse に Deny になるコマンド（例: `rm -rf /`）を与えると、usage JSONL に `"name":"blastguard"`・`"outcome":"deny"`・空でない `rule` を含む行が増える。

## R3 — B1 プロファイル層（合成の枠組みのみ）

根拠:
- docs/DESIGN-client-delivery.md:69「baseline → user → repo の 3 層を重ねる追加 Deny カテゴリの枠組み。締める方向のみ合成可能。読み込み不能・パース不能は Deny（§3）。」
- docs/DESIGN-client-delivery.md:44「下の層は**締める方向にしか**上の層を変えられない（repo プロファイルで user の Deny を外せない）。」
- R1:28 の Deny カテゴリ「秘密情報・通信先・本番破壊・依存導入」。
- 現状の追加 Deny（crates/blastguard/src/project_policy.rs）は「Missing, unreadable or malformed: ignored (user ruling 2026-12-08).」。

要件:
- harness-core に `profile` モジュールを新設する。カテゴリは `Secrets` / `Egress` / `ProdDestructive` / `DependencyInstall`。
- 1 層は TOML（`deny = ["secrets", "egress", ...]`）。`compose(baseline, user, repo) -> Determination<Profile>` は 3 層の Deny の和集合を返す。
  下の層が上の層の Deny を外す手段（`allow` キー等）は持たない。未知のキー・未知のカテゴリはパース不能扱い。
- 層ファイルの読み込み `load_layer(path) -> LayerRead`: ファイルが無い = `Absent`（空の層として合成）、読めない・パース不能 = `Undetermined`。
  どれか 1 層でも Undetermined なら `compose` は Undetermined（呼び出し側は Deny に倒す）。
- blastguard への配線と、既存の `.claude/settings.json` 追加 Deny（project_policy.rs）の挙動は変えない。

仮定:
- 新しい層ファイルは既存の settings.json とは別の場所（user 層 = `~/.harness/profile.toml`、repo 層 = `<repo>/.harness/profile.toml`）に置く。
  したがって 2026-12-08 の「settings.json が読めなければ無視」の裁定とは衝突しない。可逆。blocking=false。
- baseline 層は空（現使命のまま。R1「自分の環境は現使命のまま」）。可逆。blocking=false。

受け入れ基準:
- user 層 `deny=["secrets"]`、repo 層 `deny=["egress"]` の合成は {Secrets, Egress}。
- repo 層に `allow = ["secrets"]` があるとパース不能 → compose は Undetermined。
- 層ファイルが無いときは空の層として合成され、Undetermined にならない。
- 読めない（権限 000）・不正 TOML の層は Undetermined。
