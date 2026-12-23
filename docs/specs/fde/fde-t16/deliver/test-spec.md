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

- 対象リポジトリ: `fde-t16`
- 仕様 ID: `fde-t16`
- 仕様 fingerprint (sha256 の全 64 桁): `83aa5133e3f75ad82c00c7d2df43f7b5f23aa7668df03a5e55a0d6be3eed3078`
- 仕様の証跡 ID: SPEC-83aa5133e3f7

## 3. 試験項目

### R1

- 要件文 (SPEC-83aa5133e3f7-R1): ``fde gate は、`fde --version`・`fde -V`・`fde --help`・`fde -h`・`fde help` の単独呼び出しを、未批准 target があっても allow する。コマンドは引数がちょうどこの 1 語だけのもの（厳密一致）に限る。呼び出し名は PATH 解決の `fde`、または既存の `is_installed_fde_bin` が認める plugin bin の絶対パス。連結・リダイレクト・置換・引用符・環境変数の前置は従来どおり deny。``
- 受入基準:
  1. ``未批准 target が登録されている状態で、Bash `fde --version`・`fde -V`・`fde --help`・`fde -h`・`fde help` は allow（各 1 テスト）。plugin bin の絶対パスでの `<installed>/bin/fde --version` も allow。`` (SPEC-83aa5133e3f7-R1-A1)
  2. ``deny のまま（各 1 テスト）: `fde --version; rm -rf x`、`fde --version > f`、`fde --version $(id)`、`FOO=1 fde --version`、`fde help ratify`、`fde help ratify --by-ask`、`fde --help ratify`、`fde -V -V`、`fde --version --spec x`、`./fde --version`、`/tmp/x/fde --version`（plugin bin でない絶対パス）。`` (SPEC-83aa5133e3f7-R1-A2)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t16_r1_fde_readonly` (失敗確認 EV-1 / 合格確認 EV-8)

### R2

- 要件文 (SPEC-83aa5133e3f7-R2): ``fde gate は、Bash の cwd が未批准 target の中にあっても、`cd <絶対パス>` の単独呼び出し（引数はちょうど 1 つ、オプションなし、引用符なし、`..` と `.` の要素なし）で、そのパスが既に存在するディレクトリであり、canonicalize した結果が登録済みの各 target の外（target ごとに判定）で、state dir と push-grants の外であるものを allow する。それ以外は従来どおり deny。canonical_lenient は存在しないパスも Known で返すので、存在の確認は別に行う。``
- 受入基準:
  1. ``cwd が未批准 target の中で、Bash `cd /tmp`（存在し、target・state dir の外）は allow。`` (SPEC-83aa5133e3f7-R2-A1)
  2. ``cwd が未批准 target の中で deny（各 1 テスト）: target 内の別ディレクトリへの `cd`、state dir への `cd`、`cd ..`、`cd $HOME`、`cd ~other`、`cd /tm*`、`cd /tmp && ls`、`cd /tmp; rm x`、存在しないパス `cd /tmp/no-such-dir-t16`、target 内を指す symlink `/tmp/<link>` への `cd`、絶対パス中の `..` を含む `cd /tmp/../<target>`、`cd -P /tmp`、`cd /tmp /x`、`cd`（引数なし）、`cd -`、`cd "/tmp"`。`` (SPEC-83aa5133e3f7-R2-A2)
  3. ``target が 2 つ登録され、片方の中の cwd から他方の target 内へ `cd` するのは deny（target ごとの判定）。`` (SPEC-83aa5133e3f7-R2-A3)
  4. ``cwd が target の外のときの `cd` の扱いは従来どおり（既存テストが通り続ける）。`` (SPEC-83aa5133e3f7-R2-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t16_r2_cd_out` (失敗確認 EV-2 / 合格確認 EV-13)

### R3

- 要件文 (SPEC-83aa5133e3f7-R3): `` `fde deliver --out DIR` は、DIR が無く（symlink でもなく）、その親ディレクトリが存在するとき、DIR を 1 階層だけ作ってから書く。場所の検査（親を canonicalize した位置に名前を連結したものが target の外・state dir の外）は作る前に行い、違反なら何も作らない。DIR の作成は文書の生成が成功したあと、書き込みの直前に行う。作成で EEXIST になった（競合・dangling symlink）ら exit 1 で、その DIR は消さない。作成後に書き込みが失敗した・衝突した場合は、書いたファイルを消したうえで自分が作った DIR を（空なら）消す。親が無いときは exit 1 で何も作らず、stderr に `mkdir -p` と DIR のパスを出す。既存テスト deliver_placement.rs の missing_out_directory_is_refused_and_not_created は、親がある場合は作られる・親が無い場合は作られない、に意図的に分ける。 ``
- 受入基準:
  1. `親が存在し DIR が無いとき、deliver が exit 0 で DIR を作り、納品文書 3 点を書く。` (SPEC-83aa5133e3f7-R3-A1)
  2. ``親も無いとき、exit 1 で何も作らず、stderr に `mkdir -p` と DIR のパス。`` (SPEC-83aa5133e3f7-R3-A2)
  3. `DIR が target の中・state dir の中（親が target 内を指す symlink の場合を含む）のとき、exit 1 で DIR を作らない。` (SPEC-83aa5133e3f7-R3-A3)
  4. `DIR が dangling symlink のとき、exit 1 で何も作らず、stderr に DIR のパス。` (SPEC-83aa5133e3f7-R3-A4)
  5. ``DIR を作ったあと書き込みが失敗する状況で、exit 1 かつ自分が作った DIR が残らない。失敗は cargo feature `test-fault`（既定で無効。本番ビルドに入らない）の下でだけ効く失敗注入（環境変数 `FDE_TEST_FAIL_DELIVER_WRITE=1` で、DIR 作成後・最初の文書の書き込みで失敗させる）で決定論的に起こす。同じ注入で DIR が既存のときは DIR が残ることも確かめる（自分が作ったものだけ消す）。実装前にこのテストの RED を観測する。このテストは `cargo test -p fde --features test-fault` で実行し、feature なしのビルドでは `#[cfg_attr(not(feature = "test-fault"), ignore = "needs --features test-fault")]` で見える形で ignore される（欠落させない）。`` (SPEC-83aa5133e3f7-R3-A5)
  6. ``既定ビルド（feature なし）では、`FDE_TEST_FAIL_DELIVER_WRITE=1` を付けても deliver は成功する（注入口が本番に残らない）。`` (SPEC-83aa5133e3f7-R3-A6)
  7. `DIR が既にあるときは従来どおり。` (SPEC-83aa5133e3f7-R3-A7)
  8. `deliver_placement.rs の missing_out_directory_is_refused_and_not_created を、親あり（作られる）と親なし（作られない）の 2 つに分ける（意図的変更）。` (SPEC-83aa5133e3f7-R3-A8)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t16_r3_deliver_out --test deliver_placement` (失敗確認 EV-3 / 合格確認 EV-9)
  - `cargo test -p fde --features test-fault --test t16_r3_deliver_out` (失敗確認 EV-5 / 合格確認 EV-14)

### R4

- 要件文 (SPEC-83aa5133e3f7-R4): `` `fde evidence pass` と `fde evidence red` に `--tdd-task`（空文字を含む）を付けたら、CMD を実行する前に、何も記録せず exit 1 で拒否する。stderr に `--tdd-task` と `green` を含める。既存テスト stage3_p11_tdd_task.rs の red への --tdd-task を受け付ける主張は、拒否を期待する形に意図的に変える。 ``
- 受入基準:
  1. ``批准済み target で `fde evidence pass --req R1 --cmd '<ファイルを作る CMD>' --tdd-task T` が exit 1、台帳に記録が増えない、CMD が作るはずのファイルが無い（CMD が走っていない）、stderr に `--tdd-task` と `green`。`` (SPEC-83aa5133e3f7-R4-A1)
  2. `` `fde evidence red` も同様（exit 1、記録なし、CMD 未実行）。`--tdd-task ""` も pass・red とも拒否。 `` (SPEC-83aa5133e3f7-R4-A2)
  3. `` `fde evidence green ... --tdd-task T` は従来どおり（既存テストが通り続ける）。 `` (SPEC-83aa5133e3f7-R4-A3)
  4. `stage3_p11_tdd_task.rs の red に --tdd-task を付けて受け付ける主張を、拒否の期待に変える（意図的変更）。` (SPEC-83aa5133e3f7-R4-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t16_r4_tdd_task_green_only --test stage3_p11_tdd_task` (失敗確認 EV-4 / 合格確認 EV-10)

### R5

- 要件文 (SPEC-83aa5133e3f7-R5): ``fde が自分の扱える最大値より大きい schema の台帳・登録・批准・Ask 承認・env 状態・owner に出会ったとき、エラー文に「この fde（版 X）は記録より古い。rollout 後なら `/reload-plugins` を実行する」旨を含める。比較はファイル種別ごとの SCHEMA 定数で行い、旧い schema（最大値未満・0）・壊れた記録・空の owner には案内を付けない。判定不能（exit 2・deny）である点は変えない。``
- 受入基準:
  1. ``台帳（evidence.json）・registration.json・ratification.json のそれぞれで schema を最大値 + 1 にしたとき、`fde report` が exit 2、stderr に `/reload-plugins` と fde の版（Cargo の package version）。`` (SPEC-83aa5133e3f7-R5-A1)
  2. ``Ask 承認・env 状態・owner.json のそれぞれで schema を最大値 + 1 にしたとき、それを読むコマンドのエラーに `/reload-plugins` が含まれる。各ファイル種別について、そのファイルに確実に到達するコマンドをテストで選ぶ（他のファイルの読み取りが先に別のエラーで終わらないこと）。`` (SPEC-83aa5133e3f7-R5-A2)
  3. ``schema が 0（旧い）のとき、`/reload-plugins` を含めない。台帳が壊れている（未知のキー・型違い）とき含めない。owner が空のとき含めない。`` (SPEC-83aa5133e3f7-R5-A3)
  4. ``台帳の schema が最大値 + 1 のとき、`fde stop-gate` は初回の stop（stop_hook_active が偽）で block し、理由に `/reload-plugins`。再入時（stop_hook_active が真）の systemMessage にも `/reload-plugins` が含まれる。`` (SPEC-83aa5133e3f7-R5-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t16_r5_newer_schema_hint` (失敗確認 EV-6 / 合格確認 EV-11)

### R6

- 要件文 (SPEC-83aa5133e3f7-R6): ``文書: SKILL.md と README.ja.md に、R1〜R5 の挙動（読み取りの fde 呼び出し、未批准 target から `cd` で抜ける方法、deliver --out の作成、--tdd-task は green 専用、rollout 後の `/reload-plugins`）と、作業順序「deliver → forget → worktree の削除」（worktree を先に消すと forget に Ask が要る）と、EnterWorktree はセッション全体を隔離するので未批准 target から抜ける手段に使わないことを書く。``
- 受入基準:
  1. ``SKILL.md と README.ja.md の両方に `fde --version`、`/reload-plugins` がある。`--tdd-task` と `green` が同じ段落、`deliver` と `forget` と `worktree` が同じ段落、`EnterWorktree` と `cd` が同じ段落にある。`` (SPEC-83aa5133e3f7-R6-A1)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t16_r6_docs` (失敗確認 EV-7 / 合格確認 EV-12)
