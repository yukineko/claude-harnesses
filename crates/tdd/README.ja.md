# tdd

Claude Code 向けの test-first ワークフロー。Rust 製の決定論バイナリ（Stop hook は撤去済み）。

## 目的

tdd は、Claude Code の実装作業で「テストを先に書く（test-first）」を**検証可能**にする harness である。**Stop hook は無い**（`tdd gate` は 2026-12-08 のユーザー裁定で撤去。ブロックの大半が迂回か誤作動だったため）。残っているのは次の面だけ。

- **`tdd red` / `green` / `verify` / `oracle`（`/tdd` skill が駆動）**: test-first を証跡として記録する。`red` はテストがまず**失敗する**ことを要求して RED 証跡を残し、`green` は先行する RED 証跡を要求したうえでテストが**通る**ことを要求し、`verify` は RED→GREEN が実際に起きたことを確認する。`oracle` は F→P オラクル（`condukt state check-oracle` が読む）を JSON で返す。

判断（API 設計・テスト記述・実装）は LLM（=`/tdd` skill）が担い、決定論（RED だったか・RED→GREEN になったか）は `tdd` バイナリが担う。API キーは不要。

`tdd gate` / `tdd skip` / `tdd install` は存在しない。`tdd uninstall` は、旧 `tdd install` が `~/.claude/settings.json` に書いた Stop hook を取り除くためだけに残してある。Stop ゲート用の設定キー（`enabled` / `max_attempts` / `reset_after_secs` / `min_added_impl_lines` / `impl_globs` / `test_path_globs` / `test_markers` / `mode`）は古い `tdd.toml` を読み込めるよう parse は続けるが、何も参照しない。

## どうして必要か

エージェントはテストを後回しにしがちで、「テストを先に書いた」という主張は通常ただの自己申告にすぎない。後からテストを足しても、それが実装より先だったかは分からない。`tdd red` はテストが既に通る場合は証跡の記録を拒否し（それは test-first ではない）、`tdd green` は RED 証跡が無ければ拒否する。


## どう使うか

### 起動（`/tdd` skill）

```
/tdd <実装したい振る舞い> [--cmd "<テストコマンド>"]
  Phase 1  API 設計（スタブのみ: todo!() 等、実装しない）
  Phase 2  テスト記述（まだ実装しない／スタブなので必ず落ちるはず）
  Phase 3  tdd red   --task <id>   →  RED  (落ちること)   → .tdd/<id>.red.json
  Phase 4  実装（テストを GREEN にすることだけが目的）
  Phase 5  tdd green --task <id>   →  GREEN (通ること)    → .tdd/<id>.green.json
  Phase 6  tdd verify --task <id>  →  RED→GREEN を検証
```

タスク ID を 1 つ決め（例: スラッグ `parse-csv`）、以降 `--task <id>` に使う。テストコマンドは `--cmd` 引数を優先し、無ければ `tdd.toml` の `test_cmd`（既定 `cargo test`）。`tdd red` がテストの失敗を確認できなければ「振る舞いをまだ試せていない」ので失敗テストを書き直す。コマンドが終了コードを返さなかった場合（signal で kill された、または子プロセスの wait に失敗した）・タイムアウトした場合も assertion の失敗が観測されていないので判定不能として拒否し、RED 証跡は書かない（RED になるのは走り切って非 0 で終了した場合だけ）。`tdd green` は RED 証跡が無い場合と、テストがまだ失敗している場合（非 0 終了）に拒否する。後者は stderr に失敗テスト名と記録ファイル `<state_dir>/refused-green/<task>-<pid>-<nanos>.log`（実行出力・上限 4 MiB）のパスを出す。記録を書けない場合もその旨を stderr に出し、GREEN は拒否のまま。

`tdd oracle --task <id>` はタスクの証跡から RED→GREEN の遷移を分類し、JSON レポート
（`{"transition":"fail_to_pass","valid_fp_oracle":true,…}`）を出力する。有効な
Fail→Pass のときだけ exit 0。有効とみなすのは RED と GREEN が同じテストコマンド（`cmd`）で
記録された場合だけで、RED と異なるコマンドで GREEN を記録した場合（または `cmd` が記録されていない証跡）は
`transition:"command_mismatch"`・`valid_fp_oracle:false`（exit 1）を報告する。証跡が無い/壊れている場合は `transition:"unknown"`（exit 1）、
証跡が存在するのに読めない場合は `transition:"undetermined"`・`valid_fp_oracle:false`
（読み取りエラーを `"undetermined"` に記載、exit 2）を報告し、欠落や有効な証跡としては扱わない。`/tdd` skill 自体のフェーズには含まれず、`condukt` の
Fail→Pass ゲート（`condukt state check-oracle`）が `fix`/`feature` タスクの RED/GREEN 証跡を
決定論的に検証するために呼ぶ機械オラクルである。

#### 証跡の形（スキーマ）と cmd ごとの slot（ユーザー裁定 2026-11-17）

`red.json` / `green.json` は次のフィールドを持つ。

- `cmd` / `passed` / `exit_code` / `ts` / `author`。green は加えて `red_proof`（対になった RED 証跡のパス）。
- `tree_identity`: その実行が見た tree。`head`（HEAD の commit sha）、`diff_hash`（未 commit 差分の hash。untracked を含み、HEAD から作業ツリー内容への差分を `git hash-object` したもの）、
  `tree`（内容ベースの tree id。untracked を含む作業ツリーを使い捨て index に `git add -A` して `git write-tree` した値。`.gitignore` は守り、証跡ディレクトリ `.tdd/` は除外する。
  内容が同じなら commit の前後で同じ値になる。既知の限界: ignore されたファイルと submodule の中身は見ない）。
  git の失敗・unborn HEAD・gitlink の存在は空文字や既定値で埋めず、該当成分を `null` にして理由を `undetermined.<成分>` に書き、`determined:false` にする。
- `tests`: テスト名 → `"pass"` / `"fail"` / `"ignored"`（実行ログ全文の libtest 行から取る。同名が複数 binary に現れて結果が食い違うときは fail > ignored > pass の順で厳しい方を残す）。
- `counts`: `{"determined":true,"passed":N,"failed":N,"ignored":N,"result_lines":K}`（`test result:` 行の合計）。`test result:` 行を 1 本も parse できないときは
  `{"determined":false,"reason":…}` であり、`0 passed` とは別の値である。
- `output_tail`: red と green の両方に同じ名前で記録する。
- green のみ `red_failed_tests`: 対になった RED 証跡で `"fail"` だった名前の一覧（RED 証跡に読める `tests` が無い場合 = 旧 tdd の証跡などは空配列ではなく `null`）。

**slot**: 1 タスクが複数のテストコマンドを持てる。あるタスク・種別（red/green）で最初に記録された cmd は従来名 `<task>.<kind>.json`、2 本目以降は
`<task>.<cmd の fnv1a64 を 16 桁 hex>.<kind>.json` に保存する。slot の同一性はファイル名ではなくファイル内の `cmd` で決める。同じ cmd を再実行するとその slot を上書きするが、別 cmd は上書きしない。
`tdd green --cmd X` は **X と同じ cmd の RED slot** を要求し、無ければ拒否する（他 cmd の RED は X の RED ではない）。
`tdd verify` は RED と GREEN がそれぞれ 1 つ以上あれば成功。

**oracle の判定（複数 slot）**: RED と GREEN が各 1 つ以下ならこれまでの単一 slot の判定そのまま（`command_mismatch` を含む）。それ以外は cmd ごとに組にし、
**全 cmd が RED→GREEN で Fail→Pass のときだけ valid**（exit 0）。片側しか無い cmd、`cmd` が記録されていない証跡、同じ cmd の同種証跡が 2 つ以上ある場合は invalid（exit 1）。
cmd が一致しない RED/GREEN の組は valid にしない。レポートは `slots` に cmd ごとの結果を並べる。読めない証跡があれば `undetermined`（exit 2）。

**旧形式との互換**: 旧 tdd が書いた単一 slot の `<task>.red.json` / `<task>.green.json` はそのまま 1 つの slot として読む（`tree_identity` などの新フィールドが無いだけ）。
旧 tdd が cmd を記録しなかった証跡は `command_mismatch` になる（従来どおり）。
書き込み側では、旧名（`<task>.red.json`）にある cmd 無しの RED はどの cmd の slot としても扱う。
そのため `tdd green --cmd B` はそれを RED として受け付けて GREEN を書き、`tdd red --cmd A` はそれを上書きする。
ただし oracle は RED の cmd を `null` と読むので、その組は `command_mismatch`（`valid_fp_oracle:false`）のままで valid にはならない。
旧名以外の場所にある cmd 無しの証跡や、JSON として読めない証跡は、どの cmd の slot かを判定できないとして拒否する。

**oracle は tree を比較しない**（ユーザー裁定 2026-11-17）。GREEN の後に tree が変わったかの比較は `condukt merge`（backlog 7768aeaf）が担う。tdd は比較に必要な値を証跡に記録するだけである。
7768aeaf は `green.json` だけから次を読める: GREEN の passed 集合（`tests` で `"pass"` の名前）が RED の failed 集合（`red_failed_tests`。`null` は不明）を含むか、`counts.passed > 0` か（`counts.determined` が `true` のときだけ。
`false` は 0 ではなく判定不能）、GREEN 時の内容 tree id（`tree_identity.tree`）。`red.json` の `tests` / `counts` も同じ形で読める。

### サブコマンド

| サブコマンド | 目的 |
|---|---|
| `tdd red --task <id> [--cmd ...] [--author <id>]` | テストを実行し**失敗**を要求して RED 証跡を記録する。既に通っていれば拒否（test-first 不成立）。終了コード無し（signal kill・wait 失敗）・タイムアウトも拒否し RED を記録しない。`--author` は任意で、テスト作成者の identity を証跡に記録する（`strict_separation` で使う）。 |
| `tdd green --task <id> [--cmd ...] [--author <id>] [--strict-separation \| --no-strict-separation]` | 先行 RED 証跡を要求し、テストを実行して**成功**を要求し GREEN 証跡を記録する。strict separation が有効なとき、`--author` の identity が RED 証跡の author と同一なら拒否する（fail-closed）。`--strict-separation` / `--no-strict-separation`（排他）はその実行に限り設定より優先する。 |
| `tdd verify --task <id>` | RED と GREEN の両証跡が揃っていれば exit 0。 |
| `tdd oracle --task <id>` | RED→GREEN の遷移を分類し JSON 判定を出力する（上記参照）。有効な Fail→Pass のときだけ exit 0。 |
| `tdd status` | 解決された設定を表示する。 |
| `tdd uninstall` | 旧 `tdd install` が `~/.claude/settings.json` に書いた Stop hook を取り除く（Stop hook 自体は撤去済み）。 |
| `tdd init` | スターター `./tdd.toml` を書き出す。 |
| `tdd trust` | 現在のプロジェクトを信頼登録し、その `tdd.toml` の `test_cmd` を `tdd red`/`green` が honored する（`test_cmd` はそのまま実行されるため、既定では未信頼）。 |

### 設定（`tdd.toml`）

プロジェクト直下の `./tdd.toml`（無ければ `~/.tdd/config.toml`、それも無ければ言語を見た既定値）を読む。
読むべき設定ファイルが存在するのに読めない・parse できない（例: `mode = "strictt"`、閉じていない配列）場合は
既定値へ黙って倒さない。`tdd red`/`green`/`verify`/`oracle` はファイル名と error を示して exit 1 で拒否する
（ファイルを直すか、既定値を意図して使うなら削除する）。現在読まれるキー:

```toml
test_cmd = "cargo test"     # `tdd red` / `tdd green` の既定テストコマンド
proof_dir = ".tdd"          # RED/GREEN 証跡の書き出し先
# strict_separation = true  # テスト作成者≠実装者を強制（未設定時の既定は下記）
```

### strict モード: テスト生成者と実装者の分離

`condukt` の verifier-model ≠ worker-model 不変条件と同じ発想を `tdd` の RED→GREEN に持ち込む。
`tdd.toml` で `strict_separation = true` にすると、`tdd green --task <id> --author <impl-id>` は
先行する RED 証跡（`tdd red --task <id> --author <test-id>` で記録された author）と `--author` の
identity を比較し、**同一なら fail-closed で拒否**する（同じ agent が「間違った実装」と「それに
帳尻を合わせた間違ったテスト」の両方を書く reward hacking を防ぐ）。identity は大小文字・前後空白を
無視して比較する。片方でも `--author` が無い状態で strict モードを使うと（比較できないため）拒否
される。有効値の優先順は **明示指定（`tdd green` の CLI フラグ > 設定ファイル）> gate crate 文脈の既定 on >
全体の既定 off**。未指定のとき、パスが `crates/<gate-crate>/…`（`harness_core::fleet::GATE_CRATES`）の内側なら
**既定で有効**、それ以外では既定で無効（`--author` は任意で比較は行われない）。gate crate でも
`--no-strict-separation` または `strict_separation = false` で明示的に外せる。

### インストール

プラグインマーケットプレイス経由で `/tdd` skill と `tdd` バイナリを導入する（hook は登録されない）。`tdd init` でスターター `tdd.toml` を書き出す。`/tdd` 使用前に `tdd --version` が通るか確認するとよい（`${CLAUDE_PLUGIN_ROOT}/bin/tdd` が PATH に無ければフルパスで呼ぶ）。

## ライセンス

MIT
