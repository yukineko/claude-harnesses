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

- 対象リポジトリ: `fde-t10`
- 仕様 ID: `fde-t10`
- 仕様 fingerprint (sha256 の全 64 桁): `f80ab4af824f3945a6c8ec5e10d02324c05aea3926f3db227b6c66e4a6d1cf71`
- 仕様の証跡 ID: SPEC-f80ab4af824f

## 3. 試験項目

### R1

- 要件文 (SPEC-f80ab4af824f-R1): `` `fde evidence red|green|pass` の CMD の書き込み許可に、言語ごとのキャッシュを足す「プロファイル」を入れる。プロファイルと足す場所: node = `$npm_config_cache`（無ければ `$HOME/.npm`）、`$YARN_CACHE_FOLDER`（無ければ `$HOME/.cache/yarn`）、`$HOME/.cache/pnpm`、`$HOME/.local/share/pnpm/store`。python = `$PIP_CACHE_DIR`（無ければ `$HOME/.cache/pip`）、`$UV_CACHE_DIR`（無ければ `$HOME/.cache/uv`）、`$HOME/.cache/pypoetry`。java = `$HOME/.m2/repository`、`$GRADLE_USER_HOME`（無ければ `$HOME/.gradle`）の下の `caches` と `wrapper` だけ（`settings.xml`・`extensions.xml`・`init.d`・`gradle.properties` など、後で閉じ込めの外で読まれる設定には書けない）。どのプロファイルを使うかは、**批准時に記録した sha（ratification の HEAD。現在の HEAD ではない）のツリー**の root 直下のマーカーで決める（作業ツリーでも現在の HEAD でもない。CMD が自分でマーカーを作る・commit して次の実行の許可を広げられないように）。git は既存の crates/fde/src/git.rs の入口（harness_core::git_env::scrub で GIT_DIR 等を外す）を通して呼ぶ。git が答えられなければ判定不能: node = `package.json`、python = `pyproject.toml`・`requirements.txt`・`setup.py`・`setup.cfg`・`Pipfile` のどれか、java = `pom.xml`・`build.gradle`・`build.gradle.kts`・`settings.gradle`・`settings.gradle.kts` のどれか。マーカーが無いプロファイルは使わない（今までどおり）。プロファイルの場所の基準になる HOME は、環境変数 HOME ではなく OS のアカウント情報（getpwuid）のホームとする（呼び出し元の env で基準を差し替えられないように）。テストだけは cargo feature `test-home`（既定で無効）の下で環境変数 `FDE_TEST_HOME` に差し替えられる。既定ビルドでは `FDE_TEST_HOME` も env の HOME も基準に使わない。cargo・rustup の既存の許可はこの課題では変えない。プロファイルを使うときにアカウントのホームが取れない・正規化できない、マーカーの判定に git が答えない、は判定不能（exit 2、CMD を実行せず記録しない）。使ったプロファイルと理由（マーカー名）を CMD の実行前に stderr に 1 行出す（`fde: sandbox profiles: ...`）。 ``
- 受入基準:
  1. ``target root に package.json があり、HOME を一時ディレクトリにして `$HOME/.npm` を作っておく: `$HOME/.npm/probe` に書く CMD の `fde evidence pass` が記録される（exit 0）。`` (SPEC-f80ab4af824f-R1-A1)
  2. `同じで package.json が無い: 同じ CMD は書き込みを拒否され、pass は exit 1（記録されない）。` (SPEC-f80ab4af824f-R1-A2)
  3. ``package.json が作業ツリーにだけあり、批准した HEAD のコミットに無い: node プロファイルは使われない（`$HOME/.npm` に書く CMD は拒否される）。`` (SPEC-f80ab4af824f-R1-A3)
  4. `批准後に package.json を commit して HEAD を進めても（批准時の sha には無い）: node プロファイルは使われない。` (SPEC-f80ab4af824f-R1-A4)
  5. ``既定ビルド（feature なし。`#[cfg_attr(feature = "test-home", ignore = "default build only")]`）で `FDE_TEST_HOME` と env の HOME を一時ディレクトリにしても、プロファイルの許可はそこに向かない（一時 HOME の `.npm` に書く CMD は拒否される）。`` (SPEC-f80ab4af824f-R1-A5)
  6. ``一時 HOME を使う肯定側の受入はすべて `cargo test -p fde --features test-home` で実行する（`#[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]`）。evidence の RED/GREEN は feature 付きと feature なしの両方のコマンドで記録する。`` (SPEC-f80ab4af824f-R1-A6)
  7. ``python（pyproject.toml と `$HOME/.cache/pip`）、java（pom.xml と `$HOME/.m2/repository`、build.gradle と `$HOME/.gradle/caches`）で同じ確認（各 1 テスト）。java のとき `$HOME/.m2/settings.xml` と `$HOME/.gradle/init.d/x.gradle` には書けない（pass は exit 1）。`` (SPEC-f80ab4af824f-R1-A7)
  8. `` `PIP_CACHE_DIR` を `$HOME/.cache/pip/alt`（既存）にしたとき、そこへ書ける（`$HOME/.cache/pip` 直下の別の場所ではなく）。 `` (SPEC-f80ab4af824f-R1-A8)
  9. `` `npm_config_cache` が `$HOME/.npm2`（既存）、`PIP_CACHE_DIR` が `$HOME/.cache-x`（既存）、`$HOME/.cache/pre-commit`（既存）: それぞれ exit 2（コンポーネント単位の判定）。 `` (SPEC-f80ab4af824f-R1-A9)
  10. `` `$HOME/.cache` が `$HOME` の外を指す symlink で `$HOME/.cache/pip` が無い: exit 2 で、symlink の先に `pip` が作られていない（作成より先に検査する）。 `` (SPEC-f80ab4af824f-R1-A10)
  11. ``マーカーがあるとき stderr に `fde: sandbox profiles:` とプロファイル名とマーカー名を含む行がある。マーカーが無いとき、その行は出ない。`` (SPEC-f80ab4af824f-R1-A11)
  12. ``プロファイルの許可は、そのプロファイルの場所だけ: node のときも `$HOME/.ssh` や `$HOME` 直下には書けない（pass は exit 1）。`` (SPEC-f80ab4af824f-R1-A12)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-home --test t10_r1_profiles` (失敗確認 EV-1 / 合格確認 EV-5)

### R2

- 要件文 (SPEC-f80ab4af824f-R2): ``存在しないキャッシュの扱い: `$HOME` を基準にした既定の場所（env で指定されていないもの）がまだ無いときは、fde が CMD の前に（閉じ込めの外で）そのディレクトリを作ってから許可に入れる（初回の `npm install` などがキャッシュを作れずに失敗しないように）。env で指定された場所は fde は作らず、無ければ許可から外す。env で指定された場所、および既定の場所（symlink を含む）は、正規化した実パスが次の許可リストの中にあること（「中」は path のコンポーネント単位の判定で、文字列の接頭辞ではない。`$HOME/.npm2`・`$HOME/.npmrc`・`$HOME/.cache-x` は中ではない。列挙した場所以外は不可。他の場所は人間が `extra_write_paths` で足す）: `$HOME/.cache/pip`・`$HOME/.cache/uv`・`$HOME/.cache/yarn`・`$HOME/.cache/pnpm`・`$HOME/.cache/pypoetry` の下（env 指定のときはこれらと同名の兄弟ではなく、この 5 つのどれかの中）、`$HOME/.npm`、`$HOME/.local/share/pnpm/store`、`$HOME/.m2/repository`、`$HOME/.gradle/caches`、`$HOME/.gradle/wrapper`（`GRADLE_USER_HOME` は `$HOME/.gradle` のみ）。加えて、fde の state dir・push-grants・`$HOME/.fde` の中でも祖先でもないこと。検査（存在する最長の祖先を実パスに解決して判定）は作成より先に行い、検査に通らなければ何も作らない。これに反する、相対パス、正規化できない、既定の場所の作成に失敗した、は判定不能（exit 2、CMD を実行せず記録もしない）。マーカーの無いプロファイルの env は見ない。``
- 受入基準:
  1. ``package.json があり `$HOME/.npm` が無い: `fde evidence pass` の後に `$HOME/.npm` が存在し、そこへ書く CMD が記録される。`` (SPEC-f80ab4af824f-R2-A1)
  2. ``マーカーが無いとき、fde は `$HOME/.npm` などを作らない。`` (SPEC-f80ab4af824f-R2-A2)
  3. `` `npm_config_cache` を存在しないパスにしたとき: fde はそれを作らず、そこへ書く CMD は拒否される（pass は exit 1）。 `` (SPEC-f80ab4af824f-R2-A3)
  4. `` `PIP_CACHE_DIR` が相対パス、FDE_STATE_DIR の中、`$HOME` そのもの、`$HOME/.ssh`、`$HOME/.aws`、`/`: それぞれ exit 2、CMD は実行されない（CMD が作るはずのファイルが無い）、記録も無い（各 1 テスト）。 `` (SPEC-f80ab4af824f-R2-A4)
  5. `` `$HOME/.npm` が `$HOME` の外を指す symlink: exit 2。 `` (SPEC-f80ab4af824f-R2-A5)
  6. `` `$HOME/.cache` が読み取り専用で `$HOME/.cache/pip` を作れない: exit 2。 `` (SPEC-f80ab4af824f-R2-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-home --test t10_r2_profile_dirs` (失敗確認 EV-2 / 合格確認 EV-6)

### R3

- 要件文 (SPEC-f80ab4af824f-R3): ``人間の上書き: target.toml の `[sandbox] profiles = ["node", ...]` があれば、マーカー検出の代わりにそのリストを使う（`[]` で無効にできる）。値は `node`・`python`・`java` だけ。未知の名前・文字列でない・配列でない は既存の `[sandbox]` の読み取り失敗と同じく判定不能（exit 2）。モデルは target.toml を書けない（従来どおり）。``
- 受入基準:
  1. ``package.json があり `profiles = []`: node のキャッシュに書く CMD は拒否される。`` (SPEC-f80ab4af824f-R3-A1)
  2. ``マーカーが無く `profiles = ["python"]`: `$HOME/.cache/pip` に書ける。`` (SPEC-f80ab4af824f-R3-A2)
  3. `` `profiles = ["ruby"]`、`profiles = "node"`: exit 2（各 1 テスト）。 `` (SPEC-f80ab4af824f-R3-A3)
  4. `` `profiles` を持つ target.toml でも `extra_write_paths` など既存のキーは従来どおり効く。 `` (SPEC-f80ab4af824f-R3-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-home --test t10_r3_profiles_override` (失敗確認 EV-3 / 合格確認 EV-7)

### R4

- 要件文 (SPEC-f80ab4af824f-R4): ``文書: crates/fde/README.ja.md と skills/fde/SKILL.md の閉じ込めの説明に、プロファイル（node / python / java の場所、マーカー、`[sandbox] profiles` の上書き、既定の場所を fde が作ること、基準はアカウントのホームなので sudo やコンテナで env の HOME が違うとツールがそちらに書いて拒否されうること、そのときは `extra_write_paths` で足すこと）を書く。docs/DESIGN-client-delivery.md の A5 の状態を済にする（状態の書き方はその文書に合わせる）。``
- 受入基準:
  1. ``README.ja.md と SKILL.md に `profiles` と `package.json` と `.m2` がある。`` (SPEC-f80ab4af824f-R4-A1)
  2. `docs/ANALYSIS-goal-gap-20261214.md の「一部 | A5」の行が「済」になる、または DESIGN-client-delivery.md の A5 に済の記載がある。` (SPEC-f80ab4af824f-R4-A2)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t10_r4_docs` (失敗確認 EV-4 / 合格確認 EV-8)
